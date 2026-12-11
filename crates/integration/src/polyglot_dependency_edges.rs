//! Normalized references within one independently resolved component.
use super::*;
use serde_json::{Value, json};

fn canonical_python(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if matches!(c, '-' | '_' | '.') {
            if !out.ends_with('-') {
                out.push('-');
            }
        } else {
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

pub(super) fn normalize(
    i: usize,
    report: &Value,
    edges: &mut Vec<Value>,
    pending: &mut Vec<Value>,
    inactive: &mut Vec<Value>,
) -> Result<(), PolyglotError> {
    let ecosystem = field(report, "ecosystem")?;
    let packages = rows(report)?;
    let mut identities: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (j, row) in packages.iter().enumerate() {
        let name = field(row, if ecosystem == "npm" { "path" } else { "name" })?;
        let key = if ecosystem == "python" {
            canonical_python(name)
        } else {
            name.to_owned()
        };
        identities.entry(key).or_default().push(j);
    }
    let mut record = |from: usize, candidates: Vec<usize>, constraint: &str, kind: &str| {
        if candidates.len() == 1 {
            edges.push(json!({"from":format!("package:{i}:{from}"),"to":format!("package:{i}:{}",candidates[0]),"kind":kind,"native_reference":constraint}));
        } else {
            pending.push(json!({"component_index":i,"from":format!("package:{i}:{from}"),"ecosystem":ecosystem,"native_reference":constraint,"reason":if candidates.is_empty() {"unselected_or_unsupported"} else {"ambiguous"}}));
        }
    };
    let lookup = |name: &str| identities.get(name).cloned().unwrap_or_default();
    for (j, row) in packages.iter().enumerate() {
        match ecosystem {
            "cargo" => {
                for d in row["dependencies"].as_array().into_iter().flatten() {
                    let raw = d.as_str().ok_or_else(|| invalid("invalid Cargo edge"))?;
                    let mut parts = raw.split_whitespace();
                    let name = parts.next().ok_or_else(|| invalid("empty Cargo edge"))?;
                    let version = parts.next();
                    let source = parts.next();
                    let candidates = lookup(name)
                        .into_iter()
                        .filter(|&k| {
                            version.is_none_or(|v| packages[k]["version"] == v)
                                && source.is_none_or(|v| {
                                    packages[k]["source"]
                                        .as_str()
                                        .is_some_and(|s| v == format!("({s})"))
                                })
                        })
                        .collect();
                    record(j, candidates, raw, "cargo_locked_dependency");
                }
            }
            "python" => {
                for d in row["requires"].as_array().into_iter().flatten() {
                    let raw = d.as_str().ok_or_else(|| invalid("invalid Python edge"))?;
                    let name = raw
                        .trim_start()
                        .split(|c: char| !(c.is_ascii_alphanumeric() || "._-".contains(c)))
                        .next()
                        .unwrap_or("");
                    let evaluation = &report["target_python_markers"]["references"]
                        [canonical_python(field(row, "name")?)];
                    if let Some(items) = evaluation.as_array() {
                        let matches = items
                            .iter()
                            .filter(|v| v["reference"] == raw)
                            .collect::<Vec<_>>();
                        if matches.len() != 1 {
                            return Err(invalid(
                                "missing or duplicate target Python marker evidence",
                            ));
                        }
                        let evaluated = matches[0];
                        let target = field(evaluated, "target")?;
                        if target != canonical_python(name) {
                            return Err(invalid("Python marker target mismatch"));
                        }
                        match evaluated["active"].as_bool() {
                            Some(true)=> {
                                let candidates=lookup(target);
                                if candidates.len()!=1 { return Err(invalid("active Python target missing or ambiguous")); }
                                record(j,candidates,raw,"python_selected_requirement");
                            },
                            Some(false)=>inactive.push(json!({"component_index":i,"from":format!("package:{i}:{j}"),"ecosystem":"python","native_reference":raw,"reason":"inactive_in_reviewed_runtime"})),
                            None=>return Err(invalid("invalid target Python marker evidence")),
                        }
                    } else {
                        let candidates = if raw.contains([';', '[']) {
                            vec![]
                        } else {
                            lookup(&canonical_python(name))
                        };
                        record(j, candidates, raw, "python_selected_requirement");
                    }
                }
            }
            "npm" => {
                let path = field(row, "path")?;
                let lock = &report["evidence"]["lock"]["packages"][path];
                for key in ["dependencies", "peerDependencies", "optionalDependencies"] {
                    let Some(req) = lock[key].as_object().or_else(|| {
                        if key == "dependencies" {
                            row["requires"].as_object()
                        } else {
                            None
                        }
                    }) else {
                        continue;
                    };
                    for (name, constraint) in req {
                        let raw = format!(
                            "{name} {}",
                            constraint
                                .as_str()
                                .ok_or_else(|| invalid("invalid npm constraint"))?
                        );
                        // Resolve by Node's nearest ancestor node_modules search;
                        // a peer is searched from the containing package scope.
                        let mut scope = if key == "peerDependencies" {
                            path.rsplit_once("/node_modules/")
                                .map(|(p, _)| p)
                                .unwrap_or("")
                        } else {
                            path
                        };
                        let candidates = loop {
                            let candidate = if scope.is_empty() {
                                format!("node_modules/{name}")
                            } else {
                                format!("{scope}/node_modules/{name}")
                            };
                            let hits = lookup(&candidate);
                            if !hits.is_empty() || scope.is_empty() {
                                break hits;
                            }
                            scope = scope
                                .rsplit_once("/node_modules/")
                                .map(|(p, _)| p)
                                .unwrap_or("");
                        };
                        record(
                            j,
                            candidates,
                            &raw,
                            match key {
                                "peerDependencies" => "npm_peer_dependency",
                                "optionalDependencies" => "npm_optional_dependency",
                                _ => "npm_locked_dependency",
                            },
                        );
                    }
                }
            }
            "cpp" => {
                for key in ["requires", "requires_private"] {
                    for d in row[key].as_array().into_iter().flatten() {
                        let raw = d
                            .as_str()
                            .ok_or_else(|| invalid("invalid pkg-config edge"))?;
                        let name = raw.split_whitespace().next().unwrap_or("");
                        record(
                            j,
                            lookup(name),
                            raw,
                            if key == "requires_private" {
                                "pkg_config_private"
                            } else {
                                "pkg_config_public"
                            },
                        );
                    }
                }
            }
            "go" => {
                let identity = format!("{}@{}", field(row, "name")?, field(row, "version")?);
                for d in report["evidence"]["graph"].as_array().into_iter().flatten() {
                    let raw = d.as_str().ok_or_else(|| invalid("invalid Go graph edge"))?;
                    let mut parts = raw.split_whitespace();
                    if parts.next() != Some(identity.as_str()) {
                        continue;
                    }
                    let target = parts
                        .next()
                        .ok_or_else(|| invalid("missing Go graph target"))?;
                    if target.starts_with("go@") || target.starts_with("toolchain@") {
                        continue;
                    }
                    let name = target.rsplit_once('@').map(|(n, _)| n).unwrap_or(target);
                    // MVS chooses one version per module path. Preserve requested version in reference.
                    record(j, lookup(name), target, "go_mvs_selected_dependency");
                }
            }
            _ => return Err(invalid("unsupported normalized ecosystem")),
        }
    }
    Ok(())
}
