//! Infer discovery queries for reviewed independent application contracts.
use crate::{CompositionModel, infer_reviewed_component_query};
use composer_integration::{
    ContractBatchOptions, ExternalDiscoveryOptions, ExternalDiscoveryResult, VerifiedRustError,
    compose_contract_batch_linked, discover_external_rust, reviewed_scalar_discovery_hints,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InferredBatchSlot {
    pub requirement: String,
    pub target_alias: String,
    pub target_signature: String,
    pub contract_test: PathBuf,
    pub api_kind: String,
    #[serde(default)]
    pub disable_default_features: bool,
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Anchor only an explicitly named operation, not an incidental input
// format such as UTF-8 or a platform/version mentioned in the prose.
fn explicit_identifier(requirement: &str) -> Option<String> {
    let lower = requirement.to_ascii_lowercase();
    let tokens = lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    let mut identifiers = BTreeSet::new();
    let mut operation_anchors = BTreeSet::new();
    for (index, token) in tokens.iter().enumerate() {
        let Some((head, tail)) = token.split_once('-') else {
            continue;
        };
        if (2..=24).contains(&head.len())
            && head.bytes().all(|b| b.is_ascii_alphabetic())
            && (1..=6).contains(&tail.len())
            && tail.bytes().all(|b| b.is_ascii_digit())
        {
            let id = format!("{head}{tail}");
            identifiers.insert(id.clone());
            if tokens.get(index + 1).is_some_and(|word| {
                matches!(
                    *word,
                    "algorithm"
                        | "checksum"
                        | "digest"
                        | "hash"
                        | "compression"
                        | "cipher"
                        | "protocol"
                )
            }) {
                operation_anchors.insert(id);
            }
        }
    }
    // Multiple technical identifiers are not safe to disambiguate here.
    if operation_anchors.len() == 1 && identifiers.len() == 1 {
        operation_anchors.into_iter().next()
    } else {
        None
    }
}

fn preserve_identifier(requirement: &str, inferred: &str) -> (String, bool) {
    let Some(anchor) = explicit_identifier(requirement) else {
        return (inferred.into(), false);
    };
    // Retain the model's query if it already carries the exact identifier.
    if inferred
        .split_whitespace()
        .any(|word| word.replace("-", "").eq_ignore_ascii_case(&anchor))
    {
        return (inferred.into(), false);
    }
    (anchor, true)
}

pub fn infer_batch_plan(
    model: &dyn CompositionModel,
    slots: &[InferredBatchSlot],
) -> Result<Value, String> {
    if !(2..=5).contains(&slots.len()) {
        return Err("expected two to five reviewed application slots".into());
    }
    let mut aliases = BTreeSet::new();
    let mut tests = BTreeSet::new();
    for s in slots {
        if s.requirement.trim().is_empty()
            || s.requirement.len() > 2048
            || s.target_alias.is_empty()
            || s.target_alias.len() > 64
            || !s
                .target_alias
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || !aliases.insert(s.target_alias.to_ascii_lowercase())
            || !tests.insert(s.contract_test.to_string_lossy().to_ascii_lowercase())
            || s.target_signature.is_empty()
            || s.target_signature.len() > 256
            || !matches!(s.api_kind.as_str(), "scalar" | "trait" | "generic")
        {
            return Err("invalid or duplicate reviewed slot".into());
        }
    }
    let mut records = Vec::new();
    let mut plan = Vec::new();
    for s in slots {
        // Only requirement prose reaches the model. Tests, pins, signatures
        // and execution authority remain outside the prompt.
        let inferred = infer_reviewed_component_query(model, &s.requirement)?;
        let (query, identifier_guard_applied) =
            preserve_identifier(&s.requirement, &inferred.query);
        plan.push(json!({"query":query,"target_alias":s.target_alias,
            "target_signature":s.target_signature,"contract_test":s.contract_test,
            "api_kind":s.api_kind,"disable_default_features":s.disable_default_features}));
        records.push(json!({"alias":s.target_alias,"capability":inferred.capability,"query":query,"model_query":inferred.query,"identifier_guard_applied":identifier_guard_applied}));
    }
    Ok(json!({"plan":plan,"inference":records,"independently_verified":false}))
}

// Query recovery is bounded and advisory. Try the exact query first,
// then remove leading language noise and shorten the remaining prefix.
// Every accepted query still needs fresh discovery and reviewed contracts.
fn discovery_queries(query: &str, identifier_guard: bool) -> Vec<String> {
    let mut out = vec![query.to_owned()];
    if identifier_guard {
        return out;
    }
    let words = query.split_whitespace().collect::<Vec<_>>();
    let words = words
        .iter()
        .skip_while(|w| {
            w.eq_ignore_ascii_case("rust")
                || w.eq_ignore_ascii_case("crate")
                || w.eq_ignore_ascii_case("library")
        })
        .copied()
        .collect::<Vec<_>>();
    for n in [words.len(), words.len().min(2), 1] {
        if n == 0 || n > words.len() {
            continue;
        }
        let candidate = words[..n].join(" ");
        if (2..=64).contains(&candidate.len())
            && !out.iter().any(|x| x.eq_ignore_ascii_case(&candidate))
        {
            out.push(candidate);
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SearchAttempt {
    query: String,
    function: Option<String>,
}
fn add_search(queue: &mut Vec<SearchAttempt>, query: &str, function: Option<String>) {
    let query = query.trim().replace('-', " ");
    if !(2..=64).contains(&query.len())
        || !query
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b' ' || b == b'_')
    {
        return;
    }
    if queue
        .iter()
        .any(|q| q.query.eq_ignore_ascii_case(&query) && q.function == function)
    {
        return;
    }
    queue.push(SearchAttempt { query, function });
}
fn search_attempts(requirement: &str, record: &Value) -> Vec<SearchAttempt> {
    let mut queue = Vec::new();
    add_search(&mut queue, record["query"].as_str().unwrap_or(""), None);
    if let Some(anchor) = explicit_identifier(requirement) {
        let lower = requirement.to_ascii_lowercase();
        let tokens = lower
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        for pair in tokens.windows(2) {
            if pair[0].replace("-", "") == anchor {
                add_search(&mut queue, &format!("{anchor} {}", pair[1]), None);
            }
        }
    }
    if let Some(queries) = record["capability"]["search_queries"].as_array() {
        for q in queries.iter().filter_map(Value::as_str) {
            add_search(&mut queue, q, None);
            if queue.len() >= 4 {
                break;
            }
        }
    }
    queue.truncate(4);
    queue
}
/// Discover candidates for inferred interfaces, without a caller-provided
/// source catalog, component mapping, target, or executable contract.
/// The report is advisory: package HEAD is not a release provenance proof,
/// and no discovered candidate gains execution or review authority.
pub fn discover_requirement_components(
    model: &dyn CompositionModel,
    requirement: &str,
    registry_cache: &Path,
    excluded_owners: &[String],
) -> Result<Value, String> {
    discover_requirement_components_with(
        model,
        requirement,
        registry_cache,
        excluded_owners,
        |options| discover_external_rust(options).map_err(|e| e.to_string()),
    )
}

fn discover_requirement_components_with(
    model: &dyn CompositionModel,
    requirement: &str,
    registry_cache: &Path,
    excluded_owners: &[String],
    discover: impl Fn(&ExternalDiscoveryOptions) -> Result<ExternalDiscoveryResult, String>,
) -> Result<Value, String> {
    if excluded_owners.len() > 20
        || excluded_owners.iter().any(|owner| {
            owner.is_empty()
                || owner.len() > 39
                || !owner
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return Err("invalid discovery owner exclusions".into());
    }
    let interfaces = crate::infer_component_interfaces(model, requirement)?;
    let mut components = Vec::new();
    for (component, signature) in interfaces.components.iter().zip(&interfaces.signatures) {
        let query_requirement = format!(
            "Provide exactly one reusable Rust function {}. {}",
            component.name, component.purpose
        );
        let inferred = infer_reviewed_component_query(model, &query_requirement)?;
        let (query, _) = preserve_identifier(&query_requirement, &inferred.query);
        let anchor = explicit_identifier(&query_requirement);
        let record = json!({"query":query,"capability":inferred.capability});
        let mut queue = search_attempts(&query_requirement, &record);
        // Keep a compact registry query ahead of verbose alternatives.
        // Registry search and symbol ranking are distinct operations.
        if anchor.is_none() {
            let mut compact = Vec::new();
            let words = query
                .split_whitespace()
                .filter(|w| {
                    !matches!(
                        w.to_ascii_lowercase().as_str(),
                        "rust" | "crate" | "library" | "property" | "function"
                    )
                })
                .collect::<Vec<_>>();
            for n in [3, 2] {
                if words.len() >= n {
                    add_search(&mut compact, &words[..n].join(" "), None);
                }
            }
            let mut prioritized = Vec::new();
            add_search(&mut prioritized, &query, None);
            for attempt in compact.into_iter().chain(queue) {
                add_search(&mut prioritized, &attempt.query, attempt.function);
            }
            queue = prioritized;
        }
        // Recover from overly verbose search strings without weakening the
        // explicit algorithm anchor or allowing arbitrary command arguments.
        for q in discovery_queries(&query, anchor.is_some()) {
            add_search(&mut queue, &q, None);
        }
        if let Some(anchor) = anchor {
            queue.retain(|attempt| {
                attempt
                    .query
                    .split_whitespace()
                    .any(|word| word.replace('-', "").eq_ignore_ascii_case(&anchor))
            });
        }
        queue.truncate(4);
        let mut attempts = Vec::new();
        let mut candidate_count = 0;
        for attempt in queue {
            let report = discover(&ExternalDiscoveryOptions {
                query: attempt.query,
                function_name: attempt.function,
                api_kind: "scalar".into(),
                exclude_owners: excluded_owners.to_vec(),
                registry_cache: registry_cache.to_path_buf(),
                max_candidates: 5,
            })?;
            candidate_count = report.candidates.len();
            attempts.push(report);
            if candidate_count != 0 {
                break;
            }
        }
        components.push(json!({
            "interface":component,
            "signature":signature,
            "discovery_attempts":attempts,
            "candidate_count":candidate_count,
            "review_required":true,
            "execution_authorized":false,
        }));
    }
    let discovery_complete = components
        .iter()
        .all(|c| c["candidate_count"].as_u64().is_some_and(|n| n > 0));
    Ok(json!({
        "requirement_sha256":format!("{:x}", Sha256::digest(requirement.as_bytes())),
        "interfaces":interfaces,
        "components":components,
        "discovery_complete":discovery_complete,
        "review_required":true,
        "execution_authorized":false,
        "independently_verified":false,
        "scope":"requirements-driven scalar Rust candidate discovery; no source execution or release provenance proof",
    }))
}

/// Replay a requirements-derived discovery report through the existing strict
/// reviewed batch verifier. The report is untrusted advisory input, not proof
/// of freshness or authorization. The inventory and contracts remain separate.
pub fn compose_discovered_requirements_batch(
    requirement: &str,
    report: &Value,
    contracts: &BTreeMap<String, PathBuf>,
    options: &ContractBatchOptions,
) -> Result<Value, String> {
    if !options.license_reviewed
        || options.semantic_model.is_some()
        || options.semantic_reranker.is_some()
        || options.semantic_source_context
        || !options.reviewed_stage_candidates.is_empty()
    {
        return Err("reviewed inventory and linked discovery mode required".into());
    }
    let (mut plan, mut discoveries) = discovery_batch_plan(requirement, report, contracts)?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "composer-discovered-batch-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let scratch = Scratch(dir);
    let mut resolved = options.clone();
    resolved.plan = scratch.0.join("plan.json");
    let mut attempted = BTreeSet::new();
    let mut recovery = Vec::new();
    // Only typed candidate exhaustion permits another search. Integrity,
    // sandbox or compilation infrastructure errors must fail immediately.
    for retry in 0..=3 {
        fs::write(
            &resolved.plan,
            serde_json::to_vec(&plan).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        match compose_contract_batch_linked(&resolved, discoveries.clone()) {
            Ok(proof) => {
                if proof["completed"] != true
                    || proof["integrations_verified"] != json!(contracts.len())
                {
                    return Err("incomplete reviewed batch".into());
                }
                return Ok(json!({
                    "requirement_sha256":report["requirement_sha256"],
                    "discovery_report_sha256":format!("{:x}", Sha256::digest(serde_json::to_vec(report).map_err(|e| e.to_string())?)),
                    "discovery_freshness_verified":false,
                    "reviewed_recovery":recovery,
                    "batch_retries":retry,
                    "batch":proof,
                    "scope":"reviewed discovered stateless Rust components; not verified application transport or deployment",
                }));
            }
            Err(VerifiedRustError::ReviewedBatchExhausted { step, details })
                if retry < 3 && step > 0 && step <= plan.len() =>
            {
                let i = step - 1;
                let signature = plan[i]["target_signature"]
                    .as_str()
                    .ok_or("missing validated signature")?;
                let hints = reviewed_scalar_discovery_hints(
                    &resolved.inventory,
                    &resolved.registry_cache,
                    signature,
                    &resolved.excluded_owners,
                )
                .map_err(|e| e.to_string())?;
                let mut next = None;
                for (package, symbol) in hints {
                    if !attempted.insert((i, package.clone(), symbol.clone())) {
                        continue;
                    }
                    let found = discover_external_rust(&ExternalDiscoveryOptions {
                        query: package,
                        function_name: Some(symbol),
                        api_kind: "scalar".into(),
                        exclude_owners: resolved.excluded_owners.clone(),
                        registry_cache: resolved.registry_cache.clone(),
                        max_candidates: 5,
                    })
                    .map_err(|e| e.to_string())?;
                    recovery.push(json!({"step":step,"prior_failure":details,"discovery":found}));
                    if !found.candidates.is_empty() {
                        next = Some(found);
                        break;
                    }
                }
                let found = next.ok_or_else(|| format!("reviewed discovery exhausted at step {step}; nothing published; recovery: {}",json!(recovery)))?;
                plan[i]["query"] = json!(found.query);
                discoveries[i] = found;
            }
            Err(error) => {
                return Err(format!(
                    "reviewed batch failed: {error}; recovery: {}",
                    json!(recovery)
                ));
            }
        }
    }
    Err("reviewed batch recovery budget exhausted".into())
}

fn discovery_batch_plan(
    requirement: &str,
    report: &Value,
    contracts: &BTreeMap<String, PathBuf>,
) -> Result<(Vec<Value>, Vec<ExternalDiscoveryResult>), String> {
    if !crate::contract_draft::clean(requirement, 4096)
        || report["requirement_sha256"] != format!("{:x}", Sha256::digest(requirement.as_bytes()))
        || report["discovery_complete"] != true
        || report["review_required"] != true
        || report["execution_authorized"] != false
        || report["independently_verified"] != false
        || !(2..=5).contains(&contracts.len())
    {
        return Err("invalid, incomplete or mismatched advisory discovery report".into());
    }
    let components = report["components"]
        .as_array()
        .ok_or("missing discovered components")?;
    if components.len() != contracts.len() {
        return Err("discovery must cover exactly the independent contract set".into());
    }
    let mut aliases = BTreeSet::new();
    let mut tests = BTreeSet::new();
    let mut plan = Vec::new();
    let mut discoveries = Vec::new();
    for c in components {
        let interface: crate::ComponentInterface = serde_json::from_value(c["interface"].clone())
            .map_err(|_| "invalid discovered interface")?;
        if !crate::contract_draft::identifier(&interface.name)
            || !crate::contract_draft::clean(&interface.purpose, 512)
            || !aliases.insert(interface.name.to_ascii_lowercase())
            || !(1..=4).contains(&interface.inputs.len())
            || interface
                .inputs
                .iter()
                .any(|t| !crate::inferred_interfaces::INPUT_TYPES.contains(&t.as_str()))
            || !crate::inferred_interfaces::OUTPUT_TYPES.contains(&interface.output.as_str())
            || c["review_required"] != true
            || c["execution_authorized"] != false
        {
            return Err("invalid or duplicate advisory interface".into());
        }
        let signature = format!(
            "{}({})->{}",
            interface.name,
            interface.inputs.join(","),
            interface.output
        );
        let contract = contracts
            .get(&interface.name)
            .ok_or("missing independent contract for discovered interface")?;
        if c["signature"] != signature
            || !tests.insert(contract.to_string_lossy().to_ascii_lowercase())
        {
            return Err("mismatched signature or duplicate contract".into());
        }
        let attempts = c["discovery_attempts"]
            .as_array()
            .ok_or("missing discovery attempts")?;
        if !(1..=4).contains(&attempts.len()) {
            return Err("invalid discovery attempt count".into());
        }
        let discovered: ExternalDiscoveryResult =
            serde_json::from_value(attempts.last().unwrap().clone())
                .map_err(|_| "invalid discovery result")?;
        if discovered.api_kind != "scalar"
            || discovered.inspected_packages == 0
            || !(1..=5).contains(&discovered.candidates.len())
            || c["candidate_count"] != json!(discovered.candidates.len())
            || !(2..=64).contains(&discovered.query.len())
            || !discovered
                .query
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'_' | b'-'))
        {
            return Err("invalid or empty linked discovery result".into());
        }
        plan.push(json!({"query":discovered.query,"target_alias":interface.name,
            "target_signature":signature,"contract_test":contract,"api_kind":"scalar","disable_default_features":false}));
        discoveries.push(discovered);
    }
    Ok((plan, discoveries))
}

fn discover_next(
    slot: &InferredBatchSlot,
    queue: &[SearchAttempt],
    cursor: &mut usize,
    options: &ContractBatchOptions,
    log: &mut Vec<Value>,
) -> Result<Option<ExternalDiscoveryResult>, String> {
    while let Some(attempt) = queue.get(*cursor) {
        *cursor += 1;
        let result = discover_external_rust(&ExternalDiscoveryOptions {
            query: attempt.query.clone(),
            function_name: attempt.function.clone(),
            api_kind: slot.api_kind.clone(),
            exclude_owners: options.excluded_owners.clone(),
            registry_cache: options.registry_cache.clone(),
            max_candidates: 5,
        })
        .map_err(|e| format!("discovery failed for {}: {e}", attempt.query))?;
        log.push(json!({"alias":slot.target_alias,"query":attempt.query,"exact_function_hint":attempt.function,
            "candidates":result.candidates,"inspected_packages":result.inspected_packages}));
        if !result.candidates.is_empty() {
            return Ok(Some(result));
        }
    }
    Ok(None)
}
pub fn compose_inferred_batch(
    model: &dyn CompositionModel,
    slots: &[InferredBatchSlot],
    options: &ContractBatchOptions,
) -> Result<Value, String> {
    if !options.license_reviewed || !options.reviewed_stage_candidates.is_empty() {
        return Err("reviewed inventory required; explicit stage pools unsupported".into());
    }
    if options.semantic_model.is_some()
        || options.semantic_reranker.is_some()
        || options.semantic_source_context
    {
        return Err(
            "inferred live batch requires linked discovery without independent semantic ranking"
                .into(),
        );
    }
    let mut inferred = infer_batch_plan(model, slots)?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "composer-inferred-batch-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let scratch = Scratch(dir);
    let mut resolved = options.clone();
    resolved.plan = scratch.0.join("plan.json");
    let mut queues = Vec::new();
    for (i, slot) in slots.iter().enumerate() {
        let mut queue = search_attempts(&slot.requirement, &inferred["inference"][i]);
        // Reviewed typed package/symbol hints are search inputs only. They
        // cannot enter a linked batch without actual live discovery.
        if slot.api_kind == "scalar" {
            let hints = reviewed_scalar_discovery_hints(
                &resolved.inventory,
                &resolved.registry_cache,
                &slot.target_signature,
                &resolved.excluded_owners,
            )
            .map_err(|e| e.to_string())?;
            // Keep one general alternative ahead of exact package hints,
            // then preserve the remaining model alternatives.
            let tail = queue.split_off(queue.len().min(2));
            for (package, symbol) in hints {
                add_search(&mut queue, &package, Some(symbol));
            }
            for item in tail {
                add_search(&mut queue, &item.query, item.function);
            }
        }
        queue.truncate(6);
        queues.push(queue);
    }
    let mut cursors = vec![0; slots.len()];
    let mut log = Vec::new();
    let mut discoveries = Vec::new();
    for (i, slot) in slots.iter().enumerate() {
        let found = discover_next(slot, &queues[i], &mut cursors[i], &resolved, &mut log)?
            .ok_or_else(|| {
                format!(
                    "no live discovery candidates for {}; nothing published; attempts: {}",
                    slot.target_alias,
                    json!(log)
                )
            })?;
        discoveries.push(found);
    }
    // At most three whole-batch retries. Retry ONLY the typed exhaustion
    // error; provenance, compilation infrastructure and filesystem errors
    // remain fatal. Each attempt reuses the original untouched target.
    for retry in 0..=3 {
        for (i, found) in discoveries.iter().enumerate() {
            inferred["plan"][i]["query"] = json!(found.query);
            inferred["inference"][i]["query"] = json!(found.query);
        }
        fs::write(
            &resolved.plan,
            serde_json::to_vec(&inferred["plan"]).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        match compose_contract_batch_linked(&resolved, discoveries.clone()) {
            Ok(result) => {
                return Ok(
                    json!({"inference":inferred["inference"],"discovery_attempts":log,"batch_retries":retry,"batch":result,"scope":"reviewed independent capability slots; not unrestricted application construction"}),
                );
            }
            Err(VerifiedRustError::ReviewedBatchExhausted { step, details })
                if retry < 3 && step > 0 && step <= slots.len() =>
            {
                let i = step - 1;
                log.push(json!({"alias":slots[i].target_alias,"exhausted":true,"details":details}));
                discoveries[i]=discover_next(&slots[i],&queues[i],&mut cursors[i],&resolved,&mut log)?
                    .ok_or_else(||format!("alternative live discovery exhausted at step {step}; nothing published; attempts: {}",json!(log)))?;
            }
            Err(e) => {
                return Err(format!(
                    "batch failed: {e}; inference: {}; discovery attempts: {}",
                    inferred["inference"],
                    json!(log)
                ));
            }
        }
    }
    Err("batch retry budget exhausted".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requirements_discovery_keeps_unreviewed_candidates_advisory_and_reports_missing() {
        struct Model;
        impl CompositionModel for Model {
            fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
                assert!(input["input"].get("inventory").is_none());
                assert!(input["input"].get("contract_test").is_none());
                if system == crate::inferred_interfaces::SYSTEM {
                    return Ok(json!({"components":[
                        {"name":"distance","purpose":"Compare labels","inputs":["&str","&str"],"output":"usize"},
                        {"name":"digest","purpose":"Calculate an Adler-32 checksum","inputs":["&[u8]"],"output":"u32"}
                    ],"uncertainties":[]}).to_string());
                }
                let req = input["input"]["requirement"].as_str().unwrap();
                let (id, queries) = if req.contains("Adler-32") {
                    ("checksum", vec!["text similarity", "unrelated"])
                } else {
                    ("comparison", vec!["text similarity"])
                };
                Ok(json!({"capabilities":[{"id":id,"description":"Reusable scalar function","search_queries":queries,"depends_on":[]}],"glue":"typed interface"}).to_string())
            }
        }
        let calls = std::cell::RefCell::new(Vec::new());
        let report = discover_requirement_components_with(
            &Model,
            "Build a label comparison and checksum tool",
            Path::new("unused"),
            &["excluded-owner".into()],
            |options| {
                calls.borrow_mut().push(options.query.clone());
                assert_eq!(options.exclude_owners, ["excluded-owner"]);
                assert_eq!(options.api_kind, "scalar");
                let candidates = if options.query == "text similarity" {
                    vec![composer_integration::UpstreamRecoveryCandidate {
                        package: "example".into(),
                        version_requirement: "1.0.0".into(),
                        public_symbol: "distance".into(),
                        upstream_repository: "https://github.com/example/example".into(),
                        upstream_commit: "a".repeat(40),
                    }]
                } else {
                    vec![]
                };
                Ok(ExternalDiscoveryResult {
                    query: options.query.clone(),
                    function_name: None,
                    api_kind: "scalar".into(),
                    selection_mode: "test fixture".into(),
                    candidates,
                    inspected_packages: 1,
                    rejected_packages: 0,
                    provenance_limit: "unverified".into(),
                })
            },
        )
        .unwrap();
        assert_eq!(report["components"][0]["candidate_count"], 1);
        assert_eq!(report["components"][1]["candidate_count"], 0);
        assert_eq!(report["discovery_complete"], false);
        assert_eq!(report["execution_authorized"], false);
        assert_eq!(report["independently_verified"], false);
        assert_eq!(report["review_required"], true);
        let contracts = BTreeMap::from([
            ("distance".into(), PathBuf::from("tests/distance.rs")),
            ("digest".into(), PathBuf::from("tests/digest.rs")),
        ]);
        let requirement = "Build a label comparison and checksum tool";
        assert!(discovery_batch_plan(requirement, &report, &contracts).is_err());
        let mut complete = report.clone();
        let candidate = complete["components"][0]["discovery_attempts"][0].clone();
        complete["components"][1]["discovery_attempts"] = json!([candidate]);
        complete["components"][1]["candidate_count"] = json!(1);
        complete["discovery_complete"] = json!(true);
        let (plan, linked) = discovery_batch_plan(requirement, &complete, &contracts).unwrap();
        assert_eq!(plan[0]["target_alias"], "distance");
        assert_eq!(plan[1]["target_signature"], "digest(&[u8])->u32");
        assert_eq!(linked.len(), 2);
        assert!(discovery_batch_plan("different requirements", &complete, &contracts).is_err());
        complete["components"][1]["signature"] = json!("digest(&[u8])->u64");
        assert!(discovery_batch_plan(requirement, &complete, &contracts).is_err());
        // This test validates the untrusted replay shape, not candidate semantics or review.

        assert_eq!(
            calls.borrow().as_slice(),
            ["text similarity", "adler32", "adler32 checksum"]
        );
    }

    #[test]
    fn empty_search_recovery_keeps_bounded_prefixes() {
        assert_eq!(
            discovery_queries("rust jaro similarity title", false),
            [
                "rust jaro similarity title",
                "jaro similarity title",
                "jaro similarity",
                "jaro"
            ]
        );
        assert_eq!(discovery_queries("adler32", true), ["adler32"]);
        assert_eq!(discovery_queries("rust", false), ["rust"]);
        assert_eq!(
            discovery_queries("jaro_similarity", false),
            ["jaro_similarity"]
        );
    }
    #[test]
    fn search_alternatives_are_bounded_and_distinct() {
        let slot = InferredBatchSlot {
            requirement: "Compute an Adler-32 checksum".into(),
            target_alias: "checksum".into(),
            target_signature: "checksum(&[u8])->u32".into(),
            contract_test: "tests/checksum.rs".into(),
            api_kind: "scalar".into(),
            disable_default_features: false,
        };
        let record = json!({"query":"adler32","capability":{"search_queries":["adler32","adler-32","checksum","bad; command","extra","more"]}});
        let queue = search_attempts(&slot.requirement, &record);
        assert_eq!(queue[0].query, "adler32");
        assert_eq!(queue[1].query, "adler32 checksum");
        assert_eq!(queue.len(), 4);
        assert!(queue.iter().all(|q| !q.query.contains(';')));
    }
    #[test]
    fn explicit_algorithm_identifier_preserved() {
        assert_eq!(
            preserve_identifier("Calculate a SHA-256 digest", "string comparison"),
            ("sha256".into(), true)
        );
        assert_eq!(
            preserve_identifier("Calculate CRC-32 checksum", "crc32 checksum"),
            ("crc32 checksum".into(), false)
        );
        assert_eq!(
            preserve_identifier("Compare two labels", "string similarity"),
            ("string similarity".into(), false)
        );
        assert_eq!(explicit_identifier("Choose SHA-256 or SHA-512"), None);
        assert_eq!(
            preserve_identifier("Compare two UTF-8 strings", "string similarity"),
            ("string similarity".into(), false)
        );
        assert_eq!(
            preserve_identifier(
                "Compute an Adler-32 checksum of a byte slice",
                "unrelated query"
            ),
            ("adler32".into(), true)
        );
        assert_eq!(
            preserve_identifier("Process ISO-8601 dates", "date parser"),
            ("date parser".into(), false)
        );
    }
}
