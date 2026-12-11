//! Replay advisory discovery through reviewed dependency resolution and independent tests.
use composer_integration::ContractBatchOptions;
use composer_orchestration::compose_discovered_requirements_batch;
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    error::Error,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    requirement: String,
    discovery_report: PathBuf,
    contracts: BTreeMap<String, PathBuf>,
    target: PathBuf,
    output: PathBuf,
    inventory: PathBuf,
    registry_cache: PathBuf,
    license_reviewed: bool,
    #[serde(default)]
    excluded_owners: Vec<String>,
}
fn read(path: &Path, limit: u64) -> Result<Vec<u8>, Box<dyn Error>> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > limit {
        return Err("expected bounded regular input file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err("input exceeds bound".into());
    }
    Ok(bytes)
}
fn main() -> Result<(), Box<dyn Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 1 {
        return Err("usage: composer-assemble-discovery <request.json>".into());
    }
    let r: Request = serde_json::from_slice(&read(Path::new(&args[0]), 65536)?)?;
    if !r.license_reviewed {
        return Err("independent source/license review required".into());
    }
    let report: Value = serde_json::from_slice(&read(&r.discovery_report, 1024 * 1024)?)?;
    let options = ContractBatchOptions {
        target: r.target,
        output: r.output,
        inventory: r.inventory,
        registry_cache: r.registry_cache,
        license_reviewed: r.license_reviewed,
        excluded_owners: r.excluded_owners,
        plan: PathBuf::new(),
        target_member: None,
        git_cache: None,
        semantic_model: None,
        semantic_reranker: None,
        semantic_source_context: false,
        reviewed_stage_candidates: Default::default(),
    };
    let result =
        compose_discovered_requirements_batch(&r.requirement, &report, &r.contracts, &options)
            .map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
