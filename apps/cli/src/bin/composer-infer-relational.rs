use composer_orchestration::{
    HttpCompositionModel, ModelProvider, draft_inferred_relational_with_feedback,
};
use std::{error::Error, fs, io};
fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if !(2..=3).contains(&args.len()) {
        return Err("usage: composer-infer-relational <ollama-model> <requirement-file> [previous-model-file]".into());
    }
    let meta = fs::symlink_metadata(&args[1])?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 8192 {
        return Err("invalid requirement file".into());
    }
    let req = fs::read_to_string(&args[1])?;
    let model = HttpCompositionModel {
        provider: ModelProvider::Ollama,
        model: args[0].clone(),
    };
    let previous = if let Some(path) = args.get(2) {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 65536 {
            return Err("invalid previous model file".into());
        }
        Some(serde_json::from_str(&fs::read_to_string(path)?)?)
    } else {
        None
    };
    let result = draft_inferred_relational_with_feedback(&model, &req, previous)
        .map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
