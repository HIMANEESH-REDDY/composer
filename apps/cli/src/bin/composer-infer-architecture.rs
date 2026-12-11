use composer_orchestration::{HttpCompositionModel, ModelProvider, infer_architecture};
use std::{
    error::Error,
    fs,
    io::{self, Read},
};
fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        return Err("usage: composer-infer-architecture <ollama-model> <requirement.txt>".into());
    }
    let meta = fs::symlink_metadata(&args[1])?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err("expected regular requirement file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(&args[1])?
        .take(16001)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 16000 {
        return Err("requirement exceeds byte limit".into());
    }
    let requirement = String::from_utf8(bytes)?;
    let model = HttpCompositionModel {
        provider: ModelProvider::Ollama,
        model: args[0].clone(),
    };
    let plan = infer_architecture(&model, &requirement).map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&plan)?);
    Ok(())
}
