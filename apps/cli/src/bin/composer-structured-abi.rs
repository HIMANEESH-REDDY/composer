//! Reviewed ABI insertion through the shared orchestration engine.
use clap::Parser;
use composer_integration::PolyglotOptions;
use composer_orchestration::{StructuredNativeAbiStage, compose_structured_native_abi_polyglot};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
};

#[derive(Parser)]
#[command(about = "Verify a reviewed structured C++ ABI stage in Composer's polyglot pipeline")]
struct Cli {
    #[arg(long)]
    spec: PathBuf,
    #[arg(long)]
    stage: PathBuf,
}
fn read(path: &Path) -> Result<Vec<u8>, Box<dyn Error>> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 1024 * 1024 {
        return Err("expected regular JSON file of at most 1 MiB".into());
    }
    let bytes = fs::read(path)?;
    if bytes.len() > 1024 * 1024 {
        return Err("JSON file exceeds limit".into());
    }
    Ok(bytes)
}
fn run() -> Result<(), Box<dyn Error>> {
    let cli = Cli::parse();
    let options: PolyglotOptions = serde_json::from_slice(&read(&cli.spec)?)?;
    let stage: StructuredNativeAbiStage = serde_json::from_slice(&read(&cli.stage)?)?;
    let evidence = compose_structured_native_abi_polyglot(&options, &stage)?;
    println!("{}", serde_json::to_string_pretty(&evidence)?);
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("composer-structured-abi: {e}");
        std::process::exit(1);
    }
}
