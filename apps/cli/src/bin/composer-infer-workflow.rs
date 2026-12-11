use composer_orchestration::{HttpCompositionModel, ModelProvider, infer_workflow};
use std::{error::Error, fs, io, path::Path};
fn bounded(path: &str, limit: usize) -> Result<String, Box<dyn Error>> {
    let path = Path::new(path);
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > limit as u64 {
        return Err("invalid input file".into());
    }
    let content = fs::read_to_string(path)?;
    if content.len() > limit {
        return Err("input too large".into());
    }
    Ok(content)
}
fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() != 5 {
        return Err("usage: composer-infer-workflow <ollama-model> <model.json> <requirement.txt> <parameter-types.json> <inputs.json>".into());
    }
    let provider = HttpCompositionModel {
        provider: ModelProvider::Ollama,
        model: args[0].clone(),
    };
    let model = serde_json::from_str(&bounded(&args[1], 1048576)?)?;
    let requirement = bounded(&args[2], 8192)?;
    let types = serde_json::from_str(&bounded(&args[3], 65536)?)?;
    let inputs = serde_json::from_str(&bounded(&args[4], 65536)?)?;
    let draft = infer_workflow(&provider, &model, &requirement, &types, &inputs)
        .map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&draft)?);
    Ok(())
}
