use composer_orchestration::{
    HttpCompositionModel, ModelProvider, draft_typed_computed_relational,
};
use std::{error::Error, fs, io};
fn main() -> Result<(), Box<dyn Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 2 {
        return Err(
            "usage: composer-infer-relational-computed <ollama-model> <requirement-file>".into(),
        );
    }
    let meta = fs::symlink_metadata(&args[1])?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 8192 {
        return Err("invalid requirement file".into());
    }
    let source = fs::read_to_string(&args[1])?;
    let model = HttpCompositionModel {
        provider: ModelProvider::Ollama,
        model: args[0].clone(),
    };
    let result = draft_typed_computed_relational(&model, &source).map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
