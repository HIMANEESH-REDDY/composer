use std::{error::Error, fs, path::PathBuf};

use clap::Parser;
use composer_integration::{
    PolyglotDependencyRequest, PolyglotGraphNode, PolyglotOptions, compose_verified_polyglot_graph,
    compose_verified_polyglot_with_dependencies,
};

const MAX_SPEC_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Parser)]
#[command(
    name = "composer-polyglot",
    about = "Compose reviewed cross-language Feature Capsules through verified offline process contracts"
)]
struct Cli {
    /// JSON file containing PolyglotOptions.
    #[arg(long)]
    spec: PathBuf,
    /// Optional operator-reviewed JSON array of native dependency requests.
    #[arg(long)]
    dependency_spec: Option<PathBuf>,
    /// Optional reviewed graph JSON; nodes refer to zero-based component indices.
    #[arg(long)]
    graph: Option<PathBuf>,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("composer-polyglot: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let cli = Cli::parse();
    let metadata = fs::symlink_metadata(&cli.spec)?;
    if !metadata.file_type().is_file() || metadata.file_type().is_symlink() {
        return Err("spec must be a regular, non-symlink JSON file".into());
    }
    if metadata.len() > MAX_SPEC_BYTES {
        return Err("spec exceeds the 1 MiB limit".into());
    }

    let options: PolyglotOptions = serde_json::from_slice(&fs::read(&cli.spec)?)?;
    let requests: Vec<PolyglotDependencyRequest> = if let Some(path) = cli.dependency_spec {
        let meta = fs::symlink_metadata(&path)?;
        if !meta.file_type().is_file() || meta.len() > MAX_SPEC_BYTES {
            return Err("dependency spec must be a bounded regular file".into());
        }
        serde_json::from_slice(&fs::read(path)?)?
    } else {
        Vec::new()
    };
    let result = if let Some(path) = cli.graph {
        if !requests.is_empty() {
            return Err("graph and dependency_spec must not be combined until the dependency-aware graph CLI is verified".into());
        }
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > MAX_SPEC_BYTES {
            return Err("invalid graph file".into());
        }
        let graph: Vec<PolyglotGraphNode> = serde_json::from_slice(&fs::read(path)?)?;
        compose_verified_polyglot_graph(&options, &graph)?
    } else {
        compose_verified_polyglot_with_dependencies(&options, &requests)?
    };
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
