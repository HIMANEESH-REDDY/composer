//! Source-only acquisition for imported Core blueprints. The existing native
//! inspection engine remains the sole implementation of Git acquisition.
use crate::{
    BindingCandidate, DecisionBinding, EngineEvidence, EngineKind, MAX_BINDING_RULES,
    executor::execute_binding, import_core_plan,
};
use composer_repository::GitHubRepository;
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Debug, Serialize)]
pub struct CoreSourceAttempt {
    pub capability_id: String,
    pub repository_url: String,
    pub requested_revision: String,
    pub evidence: Option<EngineEvidence>,
    pub failure: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CoreSourceReport {
    pub source_sha256: String,
    pub attempts: Vec<CoreSourceAttempt>,
    pub acquired_capabilities: Vec<String>,
    pub unresolved_capabilities: Vec<String>,
    pub unresolved_native_bindings: usize,
    pub application_verified: bool,
    pub license_reviewed: bool,
}

fn candidate(
    repo: &Value,
    licenses: &BTreeSet<&str>,
    allow_head: bool,
) -> Result<(String, String, Option<String>), String> {
    let url = repo["url"].as_str().ok_or("missing repository URL")?;
    let parsed = GitHubRepository::parse(url).map_err(|e| e.to_string())?;
    let license = repo["license_spdx"]
        .as_str()
        .ok_or("missing claimed license")?;
    if !licenses.contains(license) || repo["archived"].as_bool() == Some(true) {
        return Err("candidate is archived or its claimed license is not allowed".into());
    }
    let revision = repo["pinned_revision"].as_str().ok_or("missing revision")?;
    let exact = revision.len() == 40 && revision.bytes().all(|b| b.is_ascii_hexdigit());
    let pin = if exact {
        Some(revision.to_ascii_lowercase())
    } else if allow_head && revision == "latest-release" {
        None
    } else {
        return Err(
            "non-immutable revision; default HEAD resolution requires explicit opt-in".into(),
        );
    };
    Ok((parsed.clone_url, revision.to_owned(), pin))
}

/// Explicit source-only command. Does not infer architecture bindings, execute
/// upstream code, assert license review, or publish applications.
pub fn acquire_core_sources(
    bytes: &[u8],
    workspace: &Path,
    max_attempts: usize,
    allow_head: bool,
) -> Result<CoreSourceReport, String> {
    if !(1..=16).contains(&max_attempts) {
        return Err("source attempt budget must be 1-16".into());
    }
    let imported = import_core_plan(bytes)?;
    let spec = &imported.source_blueprint["spec"];
    let licenses: BTreeSet<_> = spec["constraints"]["allowed_licenses"]
        .as_array()
        .ok_or("missing license list")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let per_cap = spec["constraints"]["max_repos_per_capability"]
        .as_u64()
        .ok_or("missing repository budget")?
        .min(16) as usize;
    let known: BTreeSet<_> = imported
        .intent
        .capabilities
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    let mut recs = BTreeMap::new();
    for rec in imported.source_blueprint["recommendations"]
        .as_array()
        .ok_or("missing recommendations")?
    {
        let id = rec["capability_id"]
            .as_str()
            .ok_or("missing capability ID")?
            .replace('_', "-");
        if !known.contains(id.as_str()) || recs.insert(id, rec).is_some() {
            return Err("unknown or duplicate recommendation capability".into());
        }
        if rec.get("alternatives").is_some_and(|v| !v.is_array()) {
            return Err("invalid alternatives array".into());
        }
    }
    // Fresh, caller-selected workspace; never overwrite prior source results.
    std::fs::create_dir(workspace).map_err(|e| format!("create new source workspace: {e}"))?;
    let workspace = workspace.to_path_buf();
    let mut report = CoreSourceReport {
        source_sha256: imported.source_sha256,
        attempts: vec![],
        acquired_capabilities: vec![],
        unresolved_capabilities: vec![],
        unresolved_native_bindings: imported.unresolved_bindings.len(),
        application_verified: false,
        license_reviewed: false,
    };
    // Reuse acquired evidence for identical repository/revision requests.
    let mut cache = BTreeMap::<(String, Option<String>), EngineEvidence>::new();
    for id in imported.capability_waves.into_iter().flatten() {
        let Some(rec) = recs.get(&id) else {
            report.unresolved_capabilities.push(id);
            continue;
        };
        let mut seen = BTreeSet::new();
        let mut acquired = false;
        let choices = std::iter::once(&rec["selected_repo"])
            .chain(rec["alternatives"].as_array().into_iter().flatten())
            .take(per_cap);
        for repo in choices {
            if report.attempts.len() >= max_attempts {
                break;
            }
            let (url, revision, pin) = match candidate(repo, &licenses, allow_head) {
                Ok(v) => v,
                Err(error) => {
                    report.attempts.push(CoreSourceAttempt {
                        capability_id: id.clone(),
                        repository_url: String::new(),
                        requested_revision: String::new(),
                        evidence: None,
                        failure: Some(error),
                    });
                    continue;
                }
            };
            let key = (url.clone(), pin.clone());
            if !seen.insert(key.clone()) {
                continue;
            }
            let result = if let Some(e) = cache.get(&key) {
                Ok(e.clone())
            } else {
                execute_binding(
                    &DecisionBinding::InspectRepository {
                        repository_url: url.clone(),
                        workspace: workspace.clone(),
                        revision: pin,
                    },
                    &[],
                )
                .map_err(|e| e.message)
            };
            let (evidence, failure) = match result {
                Ok(e) => {
                    cache.insert(key, e.clone());
                    acquired = true;
                    (Some(e), None)
                }
                Err(e) => (None, Some(e)),
            };
            report.attempts.push(CoreSourceAttempt {
                capability_id: id.clone(),
                repository_url: url,
                requested_revision: revision,
                evidence,
                failure,
            });
            if acquired {
                break;
            }
        }
        if acquired {
            report.acquired_capabilities.push(id);
        } else {
            report.unresolved_capabilities.push(id);
        }
    }
    Ok(report)
}

/// Generate source-only candidates for eligible native decisions. No model or
/// network call; repository paths are never taken from the blueprint. Exact
/// pins only, and candidate availability is not semantic or license proof.
pub fn derive_core_source_candidates(
    bytes: &[u8],
    workspace: &Path,
) -> Result<Vec<BindingCandidate>, String> {
    let imported = import_core_plan(bytes)?;
    let spec = &imported.source_blueprint["spec"];
    let licenses: BTreeSet<_> = spec["constraints"]["allowed_licenses"]
        .as_array()
        .ok_or("missing license list")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let max_per_cap = spec["constraints"]["max_repos_per_capability"]
        .as_u64()
        .ok_or("missing source budget")?
        .min(16) as usize;
    let mut seen_caps = BTreeSet::new();
    let mut sources = Vec::new();
    for rec in imported.source_blueprint["recommendations"]
        .as_array()
        .ok_or("missing recommendations")?
    {
        let id = rec["capability_id"]
            .as_str()
            .ok_or("missing capability ID")?
            .replace('_', "-");
        let cap = imported
            .intent
            .capabilities
            .iter()
            .find(|c| c.id == id)
            .ok_or("unknown recommendation capability")?;
        if !seen_caps.insert(id.clone()) {
            return Err("duplicate recommendation capability".into());
        }
        if rec.get("alternatives").is_some_and(|v| !v.is_array()) {
            return Err("invalid alternatives".into());
        }
        let mut seen = BTreeSet::new();
        for repo in std::iter::once(&rec["selected_repo"])
            .chain(rec["alternatives"].as_array().into_iter().flatten())
            .take(max_per_cap)
        {
            let Ok((url, _, Some(pin))) = candidate(repo, &licenses, false) else {
                continue;
            };
            if seen.insert((url.clone(), pin.clone())) {
                sources.push((id.clone(), cap.description.clone(), url, pin));
            }
        }
    }
    let mut result = Vec::new();
    for request in &imported.unresolved_bindings {
        if !request
            .available_engines
            .contains(&EngineKind::InspectRepository)
        {
            continue;
        }
        for (id, description, url, pin) in &sources {
            if result.len() == MAX_BINDING_RULES {
                return Err("derived source candidate limit exceeded".into());
            }
            result.push(BindingCandidate {
                id: format!("core-source-{}", result.len() + 1),
                decision_id: request.decision_id.clone(),
                description: format!(
                    "Inspect pinned public source {} for imported capability {}: {}",
                    url, id, description
                )
                .chars()
                .take(480)
                .collect(),
                binding: DecisionBinding::InspectRepository {
                    repository_url: url.clone(),
                    workspace: workspace.to_path_buf(),
                    revision: Some(pin.clone()),
                },
            });
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn derives_only_pinned_source_candidates_without_acquiring() {
        let mut blueprint = json!({"spec":{
            "name":"local-task","summary":"Store tasks","original_prompt":"build a local task app",
            "archetype":"cli_tool","capabilities":[
              {"id":"storage","name":"Storage","description":"store tasks","priority":"must_have",
               "search_queries":["database"],"preferred_strategy":"package_reuse","depends_on":[]}
            ],"constraints":{"target_runtime":"rust","allowed_licenses":["MIT"],"prefer_existing_repos":true,
            "max_repos_per_capability":3,"require_pinned_revisions":true}},
            "recommendations":[{"capability_id":"storage","selected_repo":{"url":"https://github.com/serde-rs/serde","license_spdx":"MIT","pinned_revision":"latest-release"},
             "alternatives":[{"url":"https://evil.example/a/b","license_spdx":"MIT","pinned_revision":"abcdef0123456789abcdef0123456789abcdef01"},
             {"url":"https://github.com/serde-rs/serde","license_spdx":"MIT","pinned_revision":"abcdef0123456789abcdef0123456789abcdef01"}]}]});
        let path = std::env::temp_dir().join("composer-no-acquisition-in-candidate-test");
        let candidates =
            derive_core_source_candidates(&serde_json::to_vec(&blueprint).unwrap(), &path).unwrap();
        assert!(!candidates.is_empty());
        assert!(candidates.iter().all(|c| matches!(&c.binding, DecisionBinding::InspectRepository {
            repository_url, workspace, revision: Some(pin)
        } if repository_url == "https://github.com/serde-rs/serde.git" && workspace == &path && pin == "abcdef0123456789abcdef0123456789abcdef01")));
        assert!(!path.exists());
        blueprint["recommendations"][0]["alternatives"] = json!([]);
        assert!(
            derive_core_source_candidates(&serde_json::to_vec(&blueprint).unwrap(), &path)
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    #[ignore = "requires actual pinned imported blueprint path"]
    fn actual_pinned_blueprint_derives_source_bindings() {
        let bytes = std::fs::read(std::env::var_os("COMPOSER_PINNED_BLUEPRINT").unwrap()).unwrap();
        let path = std::env::temp_dir().join("composer-source-catalog-no-clone");
        let candidates = derive_core_source_candidates(
            bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes),
            &path,
        )
        .unwrap();
        assert!(!candidates.is_empty());
        let repos: BTreeSet<_> = candidates
            .iter()
            .filter_map(|c| match &c.binding {
                DecisionBinding::InspectRepository {
                    repository_url,
                    revision: Some(_),
                    ..
                } => Some(repository_url.as_str()),
                _ => None,
            })
            .collect();
        assert!(repos.contains("https://github.com/fastapi/fastapi.git"));
        assert!(repos.contains("https://github.com/fastapi/sqlmodel.git"));
        println!(
            "actual pinned blueprint generated {} source candidates across {} repositories",
            candidates.len(),
            repos.len()
        );
        assert!(!path.exists());
    }
    #[test]
    fn rejects_non_github_archived_disallowed_and_floating_candidates() {
        let licenses = BTreeSet::from(["MIT"]);
        let valid = json!({"url":"https://github.com/serde-rs/serde","license_spdx":"MIT","pinned_revision":"latest-release","archived":false});
        assert!(candidate(&valid, &licenses, false).is_err());
        assert_eq!(candidate(&valid, &licenses, true).unwrap().2, None);
        let mut v = valid.clone();
        v["url"] = json!("https://evil.example/a/b");
        assert!(candidate(&v, &licenses, true).is_err());
        v = valid.clone();
        v["license_spdx"] = json!("GPL-3.0");
        assert!(candidate(&v, &licenses, true).is_err());
        v = valid.clone();
        v["archived"] = json!(true);
        assert!(candidate(&v, &licenses, true).is_err());
        v = valid;
        v["pinned_revision"] = json!("ABCDEF0123456789ABCDEF0123456789ABCDEF01");
        assert_eq!(
            candidate(&v, &licenses, false).unwrap().2.unwrap(),
            "abcdef0123456789abcdef0123456789abcdef01"
        );
    }
}
