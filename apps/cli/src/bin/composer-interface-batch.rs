use composer_integration::ContractBatchOptions;
use composer_orchestration::{HttpCompositionModel, ModelProvider, compose_interface_batch};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    error::Error,
    fs,
    io::{self, Read},
    path::PathBuf,
};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    requirement: String,
    contracts: BTreeMap<String, PathBuf>,
    target: PathBuf,
    output: PathBuf,
    inventory: PathBuf,
    registry_cache: PathBuf,
    license_reviewed: bool,
}
fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        return Err("usage: composer-interface-batch <ollama-model> <request.json>".into());
    }
    let m = fs::symlink_metadata(&args[1])?;
    if !m.is_file() || m.file_type().is_symlink() {
        return Err("expected regular input file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(&args[1])?
        .take(65537)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 65536 {
        return Err("request exceeds 64 KiB".into());
    }
    let r: Request = serde_json::from_slice(&bytes)?;
    let model = HttpCompositionModel {
        provider: ModelProvider::Ollama,
        model: args[0].clone(),
    };
    let options = ContractBatchOptions {
        target: r.target,
        output: r.output,
        inventory: r.inventory,
        registry_cache: r.registry_cache,
        license_reviewed: r.license_reviewed,
        plan: PathBuf::new(),
        excluded_owners: vec![],
        target_member: None,
        git_cache: None,
        semantic_model: None,
        semantic_reranker: None,
        semantic_source_context: false,
        reviewed_stage_candidates: Default::default(),
    };
    let result = compose_interface_batch(&model, &r.requirement, &r.contracts, &options)
        .map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
