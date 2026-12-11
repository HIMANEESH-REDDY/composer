//! Advisory discovery: natural-language requirements to unreviewed upstream candidates.
use composer_orchestration::{
    HttpCompositionModel, ModelProvider, discover_requirement_components,
};
use std::{
    error::Error,
    fs,
    io::{self, Read},
    path::Path,
};

fn main() -> Result<(), Box<dyn Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() == 2 || (args.len() == 3 && args[2] == "--api-aware") {
        let provider = HttpCompositionModel {
            provider: ModelProvider::Ollama,
            model: args[0].clone(),
        };
        let result = if args.len() == 3 {
            composer_orchestration::discover_requirement_sources_with_apis(&provider, &args[1])
        } else {
            composer_orchestration::discover_requirement_sources(&provider, &args[1])
        }
        .map_err(io::Error::other)?;
        println!("{}", serde_json::to_string_pretty(&result)?);
        return Ok(());
    }
    if !(3..=23).contains(&args.len()) {
        return Err("usage: composer-discover-requirements <ollama-model> <requirement.txt> <registry-cache> [excluded-owner ...]".into());
    }
    let metadata = fs::symlink_metadata(&args[1])?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 4096 {
        return Err("expected bounded regular requirement file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(&args[1])?
        .take(4097)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 4096 {
        return Err("requirement exceeds bound".into());
    }
    let requirement = String::from_utf8(bytes)?;
    let model = HttpCompositionModel {
        provider: ModelProvider::Ollama,
        model: args[0].clone(),
    };
    let report =
        discover_requirement_components(&model, &requirement, Path::new(&args[2]), &args[3..])
            .map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    if report["discovery_complete"] != true {
        return Err("some interfaces have no discovered candidates".into());
    }
    Ok(())
}
