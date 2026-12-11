use clap::Parser;
use composer_orchestration::{
    HttpCompositionModel, ModelProvider, StructuredGraphRequest,
    construct_inferred_structured_graph,
};
use std::{error::Error, fs, io::Read, path::PathBuf};
#[derive(Parser)]
struct Cli {
    #[arg(long)]
    model: String,
    #[arg(long)]
    request: PathBuf,
}
fn main() -> Result<(), Box<dyn Error>> {
    let args = Cli::parse();
    let meta = fs::symlink_metadata(&args.request)?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 2 * 1024 * 1024 {
        return Err("invalid request file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(args.request)?
        .take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err("request exceeds bound".into());
    }
    let req: StructuredGraphRequest = serde_json::from_slice(&bytes)?;
    let model = HttpCompositionModel {
        provider: ModelProvider::Ollama,
        model: args.model,
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&construct_inferred_structured_graph(&model, &req)?)?
    );
    Ok(())
}
