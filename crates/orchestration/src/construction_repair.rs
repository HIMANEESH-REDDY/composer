//! Bounded repair of unified construction proposals. No acceptance values or
//! verifier output enter the repair prompts. Every attempt is built afresh.
use crate::CompositionModel;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

#[derive(Clone)]
struct Decision {
    key: String,
    scope: String,
    proposal: Value,
    alternatives: usize,
}
#[derive(Default)]
struct State {
    scope: String,
    trace: Vec<Decision>,
    previous: BTreeMap<String, Decision>,
    blocked: BTreeMap<String, BTreeSet<String>>,
    focus: String,
    reason: &'static str,
    attempt: usize,
}
pub(crate) struct RepairModel<'a> {
    inner: &'a dyn CompositionModel,
    state: RefCell<State>,
}
impl<'a> RepairModel<'a> {
    pub(crate) fn new(inner: &'a dyn CompositionModel) -> Self {
        Self {
            inner,
            state: RefCell::new(State::default()),
        }
    }
    fn key(scope: &str, system: &str, input: &Value) -> String {
        format!(
            "{:x}",
            Sha256::digest(
                serde_json::to_vec(&json!([scope, system, input["input"]])).unwrap_or_default()
            )
        )
    }
    fn classify(error: &str) -> Option<&'static str> {
        if error.contains("source changed")
            || error.contains("license")
            || error.contains("reparse")
            || error.contains("invalid independent")
            || error.contains("exceeds bound")
            || error.contains("destination")
        {
            return None;
        }
        if error.contains("independent end-to-end HTTP acceptance mismatch") {
            Some("integration_contract_rejected")
        } else if error.contains("independent scalar application acceptance failed")
            || error.contains("independent relational runtime acceptance failed")
        {
            Some("stage_contract_rejected")
        } else if error.contains("no compatible POST endpoint")
            || error.contains("no complete type-and-unit-compatible mapping")
            || error.contains("model declined semantic mapping")
            || error.contains("model declined HTTP route selection")
            || error.contains("inferred mapping omits")
            || error.contains("automatic mapping does not cover")
        {
            Some("interface_rejected")
        } else if error.contains("model found no suitable reviewed stage")
            || error.contains("no eligible reviewed stage")
        {
            Some("stage_selection_rejected")
        } else if error.contains("model proposal rejected after three attempts") {
            Some("proposal_rejected")
        } else if error.contains("HTTP integration runtime failed")
            && (error.contains("HTTP object shape mismatch")
                || error.contains("HTTP scalar type mismatch")
                || error.contains("HTTP status rejected"))
        {
            Some("integration_contract_rejected")
        } else {
            None
        }
    }
    fn prepare_repair(&self, error: &str) -> Option<Value> {
        let reason = Self::classify(error)?;
        let mut s = self.state.borrow_mut();
        let scope = s.scope.clone();
        let trace = std::mem::take(&mut s.trace);
        // Prefer a decision near the failing boundary. A final oracle failure
        // cannot identify the culprit: try one alternative at a time, starting
        // with field mappings, then routes, then reviewed stage assignments.
        let can_change = |d: &&Decision| {
            d.alternatives > 1
                && d.proposal["candidate_id"].is_string()
                && s.blocked.get(&d.key).map_or(0, BTreeSet::len) + 1 < d.alternatives
        };
        let pick = if reason == "integration_contract_rejected" {
            ["mapping:", "route:", "selection:"]
                .iter()
                .find_map(|prefix| {
                    trace
                        .iter()
                        .rev()
                        .filter(|d| d.scope.starts_with(prefix))
                        .find(can_change)
                })
        } else if reason == "interface_rejected" {
            trace
                .iter()
                .rev()
                .filter(|d| {
                    d.scope == scope
                        || d.scope.starts_with("route:")
                        || d.scope.starts_with("selection:")
                })
                .find(can_change)
        } else if reason == "stage_selection_rejected" {
            trace
                .iter()
                .rev()
                .filter(|d| d.scope.starts_with("selection:"))
                .find(can_change)
        } else {
            None
        };
        let selected = pick.cloned();
        let focus = selected
            .as_ref()
            .map(|d| d.scope.clone())
            .unwrap_or(scope.clone());
        let excluded = selected
            .as_ref()
            .and_then(|d| d.proposal["candidate_id"].as_str().map(str::to_owned));
        if let (Some(d), Some(id)) = (&selected, &excluded) {
            s.blocked
                .entry(d.key.clone())
                .or_default()
                .insert(id.clone());
        }
        s.previous = trace.into_iter().map(|d| (d.key.clone(), d)).collect();
        s.focus = focus.clone();
        s.reason = reason;
        s.attempt += 1;
        Some(
            json!({"failed_scope":scope,"failure_class":reason,"repair_scope":focus,
            "excluded_candidate":excluded,"attempt":s.attempt,"all_stages_rebuilt":true}),
        )
    }
}
impl CompositionModel for RepairModel<'_> {
    fn construction_scope(&self, scope: &str) {
        self.state.borrow_mut().scope = scope.into();
    }
    fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
        let (key, scope, request, alternatives, replay) = {
            let s = self.state.borrow();
            let key = Self::key(&s.scope, system, input);
            let mut request = input.clone();
            let alternatives = input["input"]["candidates"].as_array().map_or(0, Vec::len);
            if s.attempt > 0 && s.focus == s.scope {
                let mut guidance = json!({"failure_class":s.reason,
                    "instruction":"Revise the previous proposal against the original requirement. Do not change tests or permissions. Abstain if unsupported."});
                if let Some(old) = s.previous.get(&key) {
                    guidance["previous_proposal"] = old.proposal.clone();
                }
                request["construction_repair"] = guidance;
            }
            if let Some(blocked) = s.blocked.get(&key)
                && let Some(candidates) = request["input"]["candidates"].as_array_mut()
            {
                candidates.retain(|c| {
                    c["candidate_id"]
                        .as_str()
                        .is_none_or(|id| !blocked.contains(id))
                });
                if candidates.is_empty() {
                    return Err("repair exhausted eligible reviewed candidates".into());
                }
            }
            // Reuse proposals outside the repair focus only for identical
            // semantic inputs, with empty validator feedback. They still
            // pass the same validators and full independent runtime gates.
            let replay =
                if s.attempt > 0 && s.focus != s.scope && input["validation_feedback"] == "" {
                    s.previous
                        .get(&key)
                        .filter(|d| {
                            alternatives == 0
                                || d.proposal["candidate_id"].as_str().is_some_and(|id| {
                                    request["input"]["candidates"]
                                        .as_array()
                                        .is_some_and(|a| a.iter().any(|c| c["candidate_id"] == id))
                                })
                        })
                        .map(|d| d.proposal.to_string())
                } else {
                    None
                };
            (key, s.scope.clone(), request, alternatives, replay)
        };
        // Keep original validation feedback and schema; only remove candidates
        // or attach sanitized repair context. Never add executable authority.
        self.inner.construction_scope(&scope);
        let reply = match replay {
            Some(reply) => reply,
            None => self.inner.complete(system, &request)?,
        };
        if reply.len() <= 65536
            && let Ok(proposal) = serde_json::from_str::<Value>(&reply)
        {
            if alternatives > 0
                && proposal["candidate_id"].as_str().is_some_and(|id| {
                    !request["input"]["candidates"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|c| c["candidate_id"] == id))
                })
            {
                // The original caller's validator saw a larger catalog.
                // Return an invalid response instead of allowing a blocked ID.
                return Ok("null".into());
            }
            let mut s = self.state.borrow_mut();
            s.trace.retain(|d| d.key != key);
            s.trace.push(Decision {
                key,
                scope,
                proposal,
                alternatives,
            });
        }
        Ok(reply)
    }
}
pub(crate) fn run_repair(
    provider: &dyn CompositionModel,
    root: &Path,
    limit: usize,
    build: impl FnMut(&dyn CompositionModel, &Path) -> Result<(Value, Value), String>,
) -> Result<(Value, Value), String> {
    run_repair_with_hook(provider, root, limit, build, |_| Ok(None))
}
pub(crate) fn run_repair_with_hook(
    provider: &dyn CompositionModel,
    root: &Path,
    limit: usize,
    mut build: impl FnMut(&dyn CompositionModel, &Path) -> Result<(Value, Value), String>,
    mut on_failure: impl FnMut(&Value) -> Result<Option<Value>, String>,
) -> Result<(Value, Value), String> {
    if !(1..=3).contains(&limit) {
        return Err("repair limit must be 1-3".into());
    }
    let repair = RepairModel::new(provider);
    let mut history = Vec::new();
    for attempt in 0..=limit {
        let dir = root.join(format!("repair-attempt-{attempt}"));
        fs::create_dir(&dir).map_err(|e| e.to_string())?;
        repair.construction_scope("selection");
        match build(&repair, &dir) {
            Ok((model, mut proof)) => {
                // Only the verified attempt reaches the original publication
                // transaction. Failed attempts never enter the final bundle.
                for item in fs::read_dir(&dir).map_err(|e| e.to_string())? {
                    let item = item.map_err(|e| e.to_string())?;
                    fs::rename(item.path(), root.join(item.file_name()))
                        .map_err(|e| e.to_string())?;
                }
                fs::remove_dir(&dir).map_err(|e| e.to_string())?;
                proof["autonomous_repair"] = json!({"attempts":attempt+1,"history":history,
                    "scope":"bounded regeneration of reviewed construction proposals; complete reverification",
                    "original_contracts_preserved":true});
                return Ok((model, proof));
            }
            Err(error) => {
                fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
                if attempt == limit {
                    return Err(format!("construction repair budget exhausted: {error}"));
                }
                let Some(mut event) = repair.prepare_repair(&error) else {
                    return Err(error);
                };
                if let Some(revision) = on_failure(&event)? {
                    event["graph_restructure"] = revision;
                    // New topology invalidates all cached choices and evidence.
                    *repair.state.borrow_mut() = State::default();
                }
                event["attempt"] = json!(attempt + 1);
                history.push(event);
            }
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reselects_reviewed_component_and_discards_failed_attempt() {
        struct Model;
        impl CompositionModel for Model {
            fn complete(&self, _: &str, input: &Value) -> Result<String, String> {
                let candidates = input["input"]["candidates"].as_array().unwrap();
                assert!(!input.to_string().contains("private oracle value"));
                if input.get("construction_repair").is_some() {
                    assert_eq!(candidates.len(), 1);
                    assert_eq!(candidates[0]["candidate_id"], "good");
                }
                Ok(json!({"candidate_id":candidates[0]["candidate_id"]}).to_string())
            }
        }
        let root =
            std::env::temp_dir().join(format!("composer-repair-unit-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let result = run_repair(&Model, &root, 1, |model, dir| {
            model.construction_scope("selection:inferred-root");
            let choice: Value = serde_json::from_str(&model.complete(
                "select",
                &json!({"input":{"candidates":[
                {"candidate_id":"bad"},{"candidate_id":"good"}]},"validation_feedback":""}),
            )?)
            .unwrap();
            if choice["candidate_id"] == "bad" {
                fs::write(dir.join("failed.txt"), "private oracle value").unwrap();
                model.construction_scope("selection:inferred-next");
                return Err("no eligible reviewed stage for inferred-next".into());
            }
            fs::write(dir.join("verified.txt"), "pass").unwrap();
            Ok((json!({}), json!({})))
        })
        .unwrap();
        assert_eq!(result.1["autonomous_repair"]["attempts"], 2);
        assert_eq!(
            result.1["autonomous_repair"]["history"][0]["excluded_candidate"],
            "bad"
        );
        assert!(root.join("verified.txt").is_file());
        assert!(!root.join("failed.txt").exists());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn source_integrity_and_license_failures_are_not_repairable() {
        for error in [
            "verified source changed before or during HTTP integration",
            "unreviewed upstream candidate license",
            "invalid independent HTTP pipeline acceptance",
            "destination already exists",
            "adapter input exceeds bound",
        ] {
            assert!(RepairModel::classify(error).is_none());
        }
    }
}
