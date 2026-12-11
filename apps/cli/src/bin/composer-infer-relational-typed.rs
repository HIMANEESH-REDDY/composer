use composer_orchestration::{HttpCompositionModel, ModelProvider, draft_typed_relational};
use std::{error::Error, fs, io};
fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        return Err(
            "usage: composer-infer-relational-typed <ollama-model> <requirement-file>".into(),
        );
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
    let result = draft_typed_relational(&model, &req).map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
