use composer_orchestration::{
    DiscoveredPolyglotRequest, HttpCompositionModel, ModelProvider, compose_discovered_polyglot,
    discover_polyglot_requirements,
};
use std::{
    error::Error,
    fs,
    io::{self, Read},
};

fn main() -> Result<(), Box<dyn Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() == 3 && args[0] == "--discover-only" {
        let meta = fs::symlink_metadata(&args[2])?;
        if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 4096 {
            return Err("expected bounded regular requirement file".into());
        }
        let mut bytes = Vec::new();
        fs::File::open(&args[2])?
            .take(4097)
            .read_to_end(&mut bytes)?;
        if bytes.len() > 4096 {
            return Err("requirement exceeds bound".into());
        }
        let model = HttpCompositionModel {
            provider: ModelProvider::Ollama,
            model: args[1].clone(),
        };
        let report = discover_polyglot_requirements(&model, &String::from_utf8(bytes)?)
            .map_err(io::Error::other)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    if args.len() != 2 {
        return Err(
            "usage: composer-construct-polyglot <ollama-model> <reviewed-request.json>".into(),
        );
    }
    let meta = fs::symlink_metadata(&args[1])?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 1_048_576 {
        return Err("expected a bounded regular request file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(&args[1])?
        .take(1_048_577)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 1_048_576 {
        return Err("request exceeds byte bound".into());
    }
    let request: DiscoveredPolyglotRequest = serde_json::from_slice(&bytes)?;
    let model = HttpCompositionModel {
        provider: ModelProvider::Ollama,
        model: args[0].clone(),
    };
    let evidence = compose_discovered_polyglot(&model, &request).map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&evidence)?);
    Ok(())
}
