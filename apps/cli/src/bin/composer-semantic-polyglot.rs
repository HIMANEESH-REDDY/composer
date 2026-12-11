use composer_integration::PolyglotOptions;
use composer_orchestration::{
    HttpCompositionModel, InferredSemanticAdapterEdge, ModelProvider, SemanticAdapterEdge,
    compose_inferred_semantic_polyglot, compose_semantic_polyglot,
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
    options: PolyglotOptions,
    edges: Vec<SemanticAdapterEdge>,
    python_image: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InferredRequest {
    options: PolyglotOptions,
    edges: Vec<InferredSemanticAdapterEdge>,
    python_image: String,
}
fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if !(1..=2).contains(&args.len()) {
        return Err("usage: composer-semantic-polyglot <request.json> [ollama-model]".into());
    }
    let metadata = fs::symlink_metadata(&args[0])?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("expected a regular request file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(&args[0])?
        .take(8_388_609)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 8_388_608 {
        return Err("request exceeds 8 MiB".into());
    }
    let evidence = if let Some(model) = args.get(1) {
        let request: InferredRequest = serde_json::from_slice(&bytes)?;
        let model = model.to_str().ok_or("invalid model name")?.to_owned();
        compose_inferred_semantic_polyglot(
            &HttpCompositionModel {
                provider: ModelProvider::Ollama,
                model,
            },
            &request.options,
            &request.edges,
            &request.python_image,
        )
    } else {
        let request: Request = serde_json::from_slice(&bytes)?;
        compose_semantic_polyglot(&request.options, &request.edges, &request.python_image)
    }
    .map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&evidence)?);
    Ok(())
}
