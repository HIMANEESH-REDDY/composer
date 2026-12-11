//! One entry point for existing verified construction engines. Independent
//! acceptance and exact source approvals remain outside model control.
use clap::{Parser, ValueEnum};
use composer_orchestration::{
    CompositionModel, DiscoveredGraphRequest, HttpCompositionModel, ModelProvider, StageCandidate,
    UnifiedStage, construct_discovered_polyglot_graph, construct_verified_auto,
    construct_verified_expand, construct_verified_http, construct_verified_record_application,
    construct_verified_repair, construct_verified_restructure, construct_verified_unified,
    deploy_verified_bundle, discover_graph_component_candidates, infer_architecture,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    error::Error,
    fs,
    io::{self, Read},
    path::PathBuf,
};

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Provider {
    Ollama,
    Openai,
    Anthropic,
    Gemini,
}
impl From<Provider> for ModelProvider {
    fn from(p: Provider) -> Self {
        match p {
            Provider::Ollama => Self::Ollama,
            Provider::Openai => Self::OpenAi,
            Provider::Anthropic => Self::Anthropic,
            Provider::Gemini => Self::Gemini,
        }
    }
}
#[derive(Parser)]
struct Cli {
    #[arg(long, value_enum, default_value = "ollama")]
    provider: Provider,
    #[arg(long)]
    model: String,
    #[arg(long, requires = "fallback_model")]
    fallback_provider: Option<Provider>,
    #[arg(long, requires = "fallback_provider")]
    fallback_model: Option<String>,
    #[arg(long, default_value_t = 128)]
    max_model_calls: usize,
    #[arg(long)]
    request: PathBuf,
}
struct RoutedModel<'a> {
    primary: &'a dyn CompositionModel,
    fallback: Option<&'a dyn CompositionModel>,
    remaining: Cell<usize>,
    scope: RefCell<String>,
    trace: RefCell<Vec<Value>>,
}
impl<'a> RoutedModel<'a> {
    fn new(
        primary: &'a dyn CompositionModel,
        fallback: Option<&'a dyn CompositionModel>,
        budget: usize,
    ) -> Self {
        Self {
            primary,
            fallback,
            remaining: Cell::new(budget),
            scope: RefCell::new("construction".into()),
            trace: RefCell::new(vec![]),
        }
    }
    fn attempt(
        &self,
        backend: &dyn CompositionModel,
        route: &str,
        system: &str,
        input: &Value,
    ) -> Result<String, String> {
        let left = self.remaining.get();
        if left == 0 {
            return Err("model call budget exhausted".into());
        }
        self.remaining.set(left - 1);
        let scope = self.scope.borrow().clone();
        backend.construction_scope(&scope);
        let result = backend.complete(system, input);
        // No prompts, model responses, credentials or provider errors in audit.
        self.trace
            .borrow_mut()
            .push(json!({"scope":scope,"route":route,"transport_ok":result.is_ok()}));
        result
    }
}
impl CompositionModel for RoutedModel<'_> {
    fn construction_scope(&self, scope: &str) {
        *self.scope.borrow_mut() = scope.into();
    }
    fn complete(&self, system: &str, input: &Value) -> Result<String, String> {
        match self.attempt(self.primary, "primary", system, input) {
            Ok(reply) => Ok(reply),
            Err(_) if self.remaining.get() == 0 => {
                Err("primary model failed; call budget exhausted".into())
            }
            Err(_) => match self.fallback {
                Some(model) => self
                    .attempt(model, "fallback", system, input)
                    .map_err(|_| "fallback model failed".into()),
                None => Err("primary model failed; no fallback configured".into()),
            },
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Plan {
        requirement: String,
    },
    Discover {
        request: DiscoveredGraphRequest,
    },
    Graph {
        request: DiscoveredGraphRequest,
    },
    Unified {
        requirement: String,
        stages: Vec<UnifiedStage>,
        destination: PathBuf,
    },
    Select {
        requirement: String,
        catalog: Vec<StageCandidate>,
        destination: PathBuf,
    },
    Record {
        requirement: String,
        catalog: Vec<StageCandidate>,
        acceptance: Value,
        destination: PathBuf,
    },
    Http {
        requirement: String,
        catalog: Vec<StageCandidate>,
        acceptance: Value,
        destination: PathBuf,
        #[serde(default)]
        repair_attempts: usize,
        #[serde(default)]
        restructure: bool,
        #[serde(default)]
        expand: bool,
        deployment_root: Option<PathBuf>,
    },
}
fn run(model: &dyn CompositionModel, request: Request) -> Result<Value, String> {
    match request {
        Request::Plan { requirement } => {
            model.construction_scope("architecture");
            let plan = infer_architecture(model, &requirement)?;
            Ok(json!({"architecture":plan,"application_verified":false,"planning_only":true}))
        }
        Request::Discover { request } => discover_graph_component_candidates(model, &request),
        Request::Graph { request } => construct_discovered_polyglot_graph(model, &request),
        Request::Unified {
            requirement,
            stages,
            destination,
        } => construct_verified_unified(model, &requirement, &stages, &destination),
        Request::Select {
            requirement,
            catalog,
            destination,
        } => construct_verified_auto(model, &requirement, &catalog, &destination),
        Request::Record {
            requirement,
            catalog,
            acceptance,
            destination,
        } => construct_verified_record_application(
            model,
            &requirement,
            &catalog,
            &acceptance,
            &destination,
        ),
        Request::Http {
            requirement,
            catalog,
            acceptance,
            destination,
            repair_attempts,
            restructure,
            expand,
            deployment_root,
        } => {
            if expand && !restructure {
                return Err("expansion requires restructuring".into());
            }
            if deployment_root.as_ref().is_some_and(|p| !p.is_absolute()) {
                return Err("absolute deployment root required".into());
            }
            let mut proof = if expand {
                construct_verified_expand(
                    model,
                    &requirement,
                    &catalog,
                    &acceptance,
                    &destination,
                    repair_attempts,
                )
            } else if restructure {
                construct_verified_restructure(
                    model,
                    &requirement,
                    &catalog,
                    &acceptance,
                    &destination,
                    repair_attempts,
                )
            } else if repair_attempts > 0 {
                construct_verified_repair(
                    model,
                    &requirement,
                    &catalog,
                    &acceptance,
                    &destination,
                    repair_attempts,
                )
            } else {
                construct_verified_http(model, &requirement, &catalog, &acceptance, &destination)
            }?;
            if let Some(root) = deployment_root {
                match deploy_verified_bundle(&destination, &root, &acceptance) {
                    Ok(deployed) => proof["deployment"] = deployed,
                    Err(_) => {
                        proof["deployment"] = json!({"deployment_verified":false,"construction_bundle_preserved":true});
                        return Ok(json!({"construction":proof,"pipeline_failed":true}));
                    }
                }
            }
            Ok(proof)
        }
    }
}
fn main() -> Result<(), Box<dyn Error>> {
    let args = Cli::parse();
    if !(1..=512).contains(&args.max_model_calls) {
        return Err("model call budget must be 1-512".into());
    }
    let metadata = fs::symlink_metadata(&args.request)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 2 * 1024 * 1024
    {
        return Err("invalid request file".into());
    }
    let mut bytes = vec![];
    fs::File::open(&args.request)?
        .take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err("request exceeds bound".into());
    }
    let request: Request = serde_json::from_slice(&bytes)?;
    let primary = HttpCompositionModel {
        provider: args.provider.into(),
        model: args.model,
    };
    let fallback = args
        .fallback_provider
        .zip(args.fallback_model)
        .map(|(p, m)| HttpCompositionModel {
            provider: p.into(),
            model: m,
        });
    let routed = RoutedModel::new(
        &primary,
        fallback.as_ref().map(|m| m as &dyn CompositionModel),
        args.max_model_calls,
    );
    let result = run(&routed, request);
    let audit = json!({"model_attempts":routed.trace.into_inner(),"remaining_model_calls":routed.remaining.get(),
        "fallback_explicitly_configured":fallback.is_some()});
    match result {
        Ok(proof) => {
            let failed = proof["pipeline_failed"] == true;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({"result":proof,"model_audit":audit}))?
            );
            if failed {
                return Err("construction succeeded; deployment failed".into());
            }
            Ok(())
        }
        Err(error) => {
            eprintln!("{}", serde_json::to_string(&audit)?);
            Err(io::Error::other(error).into())
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    struct Backend(bool);
    impl CompositionModel for Backend {
        fn complete(&self, _: &str, _: &Value) -> Result<String, String> {
            if self.0 {
                Ok("{}".into())
            } else {
                Err("private provider failure".into())
            }
        }
    }
    #[test]
    fn fallback_is_explicit_and_budgeted() {
        let bad = Backend(false);
        let good = Backend(true);
        let model = RoutedModel::new(&bad, Some(&good), 2);
        model.construction_scope("test");
        assert_eq!(model.complete("secret", &json!({})).unwrap(), "{}");
        assert!(model.complete("secret", &json!({})).is_err());
        let trace = model.trace.borrow();
        assert_eq!(trace.len(), 2);
        assert_eq!(trace[1]["route"], "fallback");
        assert_eq!(trace[0]["scope"], "test");
        assert!(!trace[0].to_string().contains("private"));
    }
    #[test]
    fn local_failure_never_implies_cloud_fallback() {
        let bad = Backend(false);
        let model = RoutedModel::new(&bad, None, 3);
        assert!(model.complete("", &json!({})).is_err());
        assert_eq!(model.trace.borrow().len(), 1);
    }
    #[test]
    fn success_does_not_call_fallback() {
        let good = Backend(true);
        let model = RoutedModel::new(&good, Some(&good), 2);
        assert!(model.complete("", &json!({})).is_ok());
        assert_eq!(model.trace.borrow().len(), 1);
    }
    #[test]
    fn unknown_request_fields_rejected() {
        assert!(
            serde_json::from_value::<Request>(
                json!({"mode":"plan","requirement":"test","skip_verification":true})
            )
            .is_err()
        );
    }
}
