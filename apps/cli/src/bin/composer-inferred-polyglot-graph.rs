use composer_integration::PolyglotOptions;
use composer_orchestration::{
    HttpCompositionModel, ModelProvider, ReviewedProcessInterface,
    construct_inferred_polyglot_graph,
};
use serde::Deserialize;
use std::{
    error::Error,
    fs,
    io::{self, Read},
};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    requirement: String,
    options: PolyglotOptions,
    interfaces: Vec<ReviewedProcessInterface>,
}
fn main() -> Result<(), Box<dyn Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 2 {
        return Err("usage: composer-inferred-polyglot-graph <ollama-model> <request.json>".into());
    }
    let m = fs::symlink_metadata(&args[1])?;
    if !m.is_file() || m.file_type().is_symlink() || m.len() > 2 * 1024 * 1024 {
        return Err("invalid request file".into());
    }
    let mut bytes = vec![];
    fs::File::open(&args[1])?
        .take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err("request exceeds bound".into());
    }
    let req: Request = serde_json::from_slice(&bytes)?;
    let provider = HttpCompositionModel {
        provider: ModelProvider::Ollama,
        model: args[0].clone(),
    };
    let proof = construct_inferred_polyglot_graph(
        &provider,
        &req.requirement,
        &req.options,
        &req.interfaces,
    )
    .map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&proof)?);
    Ok(())
}
