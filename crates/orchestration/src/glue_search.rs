//! Bounded type-directed synthesis. No model, source generation or test edits.
use composer_integration::{
    GlueContract, GlueExpr, GlueOptions, GlueType, VerifiedRustError, render_glue, verify_glue,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const TYPES: [GlueType; 5] = [
    GlueType::U64,
    GlueType::Usize,
    GlueType::Bool,
    GlueType::F64,
    GlueType::Str,
];
const POOL_LIMIT: usize = 48;
const COMBINATIONS: usize = 48;
const ROUNDS: usize = 3;
pub const MAX_GLUE_ATTEMPTS: usize = 16;

#[derive(Clone)]
struct Term {
    expr: GlueExpr,
    nodes: usize,
    inputs: u16,
    apis: u32,
}
fn slot(t: GlueType) -> usize {
    TYPES.iter().position(|x| *x == t).unwrap()
}
fn key(t: &Term) -> String {
    serde_json::to_string(&t.expr).expect("serializable glue")
}
fn rank(
    t: &Term,
) -> (
    std::cmp::Reverse<u32>,
    usize,
    std::cmp::Reverse<u32>,
    String,
) {
    (
        std::cmp::Reverse(t.inputs.count_ones()),
        t.nodes,
        std::cmp::Reverse(t.apis.count_ones()),
        key(t),
    )
}
fn normalize(pool: &mut Vec<Term>) {
    pool.sort_by_cached_key(rank);
    let mut seen = BTreeSet::new();
    pool.retain(|t| seen.insert(key(t)));
    pool.truncate(POOL_LIMIT);
}
fn combinations(args: &[GlueType], pools: &[Vec<Term>; 5]) -> Vec<Vec<Term>> {
    let mut rows = vec![Vec::new()];
    for ty in args {
        let mut next = Vec::new();
        // Bound intermediate Cartesian products, then prefer coverage and small terms.
        for row in &rows {
            for term in &pools[slot(*ty)] {
                let mut r = row.clone();
                r.push(term.clone());
                next.push(r);
            }
        }
        next.sort_by_cached_key(|r| {
            let mask = r.iter().fold(0u16, |m, t| m | t.inputs);
            let nodes = r.iter().map(|t| t.nodes).sum::<usize>();
            (
                std::cmp::Reverse(mask.count_ones()),
                nodes,
                r.iter().map(key).collect::<Vec<_>>(),
            )
        });
        next.truncate(COMBINATIONS);
        rows = next;
    }
    rows
}
pub fn synthesize_glue(contract: &GlueContract) -> Result<Vec<GlueExpr>, String> {
    if contract.args.len() > 8
        || contract.apis.is_empty()
        || contract.apis.len() > 32
        || contract.apis.iter().any(|a| a.args.len() > 8)
        || contract.returns == GlueType::Str
    {
        return Err("invalid synthesis contract bounds".into());
    }
    let mut pools: [Vec<Term>; 5] = std::array::from_fn(|_| Vec::new());
    for (i, ty) in contract.args.iter().enumerate() {
        pools[slot(*ty)].push(Term {
            expr: GlueExpr::Input { index: i },
            nodes: 1,
            inputs: 1 << i,
            apis: 0,
        });
    }
    let mut candidates = Vec::new();
    for _ in 0..ROUNDS {
        let mut next = pools.clone();
        for (i, api) in contract.apis.iter().enumerate() {
            for row in combinations(&api.args, &pools) {
                let t = Term {
                    nodes: 1 + row.iter().map(|t| t.nodes).sum::<usize>(),
                    inputs: row.iter().fold(0, |m, t| m | t.inputs),
                    apis: row.iter().fold(1u32 << i, |m, t| m | t.apis),
                    expr: GlueExpr::Call {
                        api: api.name.clone(),
                        args: row.into_iter().map(|t| t.expr).collect(),
                    },
                };
                if t.nodes <= 64 {
                    next[slot(api.returns)].push(t);
                }
            }
        }
        for ty in [GlueType::U64, GlueType::Usize, GlueType::F64] {
            let terms = &pools[slot(ty)];
            for left in terms {
                for right in terms {
                    if left.nodes + right.nodes + 1 > 64 || (left.apis | right.apis) == 0 {
                        continue;
                    }
                    next[slot(ty)].push(Term {
                        expr: GlueExpr::Add {
                            left: Box::new(left.expr.clone()),
                            right: Box::new(right.expr.clone()),
                        },
                        nodes: left.nodes + right.nodes + 1,
                        inputs: left.inputs | right.inputs,
                        apis: left.apis | right.apis,
                    });
                }
            }
        }
        candidates.extend(
            next[slot(contract.returns)]
                .iter()
                .filter(|t| t.apis != 0)
                .cloned(),
        );
        for pool in &mut next {
            normalize(pool);
        }
        pools = next;
    }
    candidates.sort_by_cached_key(rank);
    let mut seen = BTreeSet::new();
    let output: Vec<_> = candidates
        .into_iter()
        .filter_map(|t| {
            let rendered = render_glue(contract, &t.expr).ok()?;
            seen.insert(rendered).then_some(t.expr)
        })
        .take(128)
        .collect();
    if output.is_empty() {
        return Err("no type-compatible expression in bounded search".into());
    }
    Ok(output)
}

pub(crate) fn search_with_history(
    options: &GlueOptions,
    max_attempts: usize,
    previous: &mut BTreeSet<String>,
    mut history: Vec<Value>,
) -> Result<Value, String> {
    if !(1..=MAX_GLUE_ATTEMPTS).contains(&max_attempts) || !options.license_reviewed {
        return Err("invalid search budget or missing license review".into());
    }
    let candidates = synthesize_glue(&options.contract)?;
    let mut attempts = 0;
    for expr in candidates {
        let code = render_glue(&options.contract, &expr).map_err(|e| e.to_string())?;
        if attempts >= max_attempts {
            break;
        }
        if !previous.insert(code) {
            continue;
        }
        attempts += 1;
        match verify_glue(options, &expr) {
            Ok(proof) => {
                return Ok(
                    json!({"completed":true,"strategy":"deterministic_type_search","attempts":attempts,"rejected_proposals":history,"verification":proof}),
                );
            }
            Err(VerifiedRustError::Docker(message)) if candidate_failure(&message) => {
                history.push(json!({"expression":expr,"status":"isolated_verification_failed"}));
            }
            Err(e) => return Err(format!("glue search verification refused: {e}")),
        }
    }
    Err(format!(
        "no verified glue within {attempts} deterministic attempts; no output published"
    ))
}

// Infrastructure failures are not evidence of a bad candidate. Only the
// verifier's actual nonzero Cargo/test exit permits trying another expression.
pub(crate) fn candidate_failure(message: &str) -> bool {
    message
        .starts_with("Docker execution failed: isolated Cargo resolution/build/tests exited with ")
        || message.starts_with("isolated Cargo resolution/build/tests exited with ")
}

pub fn compose_glue_search(options: &GlueOptions, max_attempts: usize) -> Result<Value, String> {
    search_with_history(options, max_attempts, &mut BTreeSet::new(), Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use composer_integration::GlueApi;
    fn api(name: &str, args: Vec<GlueType>, returns: GlueType) -> GlueApi {
        GlueApi {
            name: name.into(),
            args,
            returns,
        }
    }
    #[test]
    fn bounded_search_includes_two_api_composition() {
        let c = GlueContract {
            function: "combined".into(),
            args: vec![GlueType::Str, GlueType::Str],
            returns: GlueType::Usize,
            apis: vec![
                api("distance", vec![GlueType::Str; 2], GlueType::Usize),
                api(
                    "transposition_distance",
                    vec![GlueType::Str; 2],
                    GlueType::Usize,
                ),
            ],
        };
        let a = synthesize_glue(&c).unwrap();
        assert!(a.len() <= 128);
        let codes: Vec<_> = a.iter().map(|e| render_glue(&c, e).unwrap()).collect();
        assert_eq!(
            codes,
            synthesize_glue(&c)
                .unwrap()
                .iter()
                .map(|e| render_glue(&c, e).unwrap())
                .collect::<Vec<_>>()
        );
        assert!(codes.iter().take(MAX_GLUE_ATTEMPTS).any(|s| {
            s.contains("distance(arg0, arg1) + crate::transposition_distance(arg0, arg1)")
        }));
    }
    #[test]
    fn nested_cross_type_calls_and_impossible_type() {
        let mut c = GlueContract {
            function: "combined".into(),
            args: vec![GlueType::Str],
            returns: GlueType::Bool,
            apis: vec![
                api("length", vec![GlueType::Str], GlueType::Usize),
                api("check", vec![GlueType::Usize], GlueType::Bool),
            ],
        };
        let codes: Vec<_> = synthesize_glue(&c)
            .unwrap()
            .iter()
            .map(|e| render_glue(&c, e).unwrap())
            .collect();
        assert!(codes[0].contains("crate::check(crate::length(arg0))"));
        c.returns = GlueType::F64;
        assert!(synthesize_glue(&c).is_err());
    }
    #[test]
    fn infra_error_not_candidate_failure() {
        assert!(!candidate_failure("rust image missing"));
        assert!(candidate_failure(
            "isolated Cargo resolution/build/tests exited with 101\nContainer output:\nerror"
        ));
    }
}
