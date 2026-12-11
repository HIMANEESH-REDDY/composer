use composer_orchestration::{
    DiscoveredPipelineRequest, HttpCompositionModel, ModelProvider, construct_discovered_pipeline,
    construct_discovered_pipeline_with_model,
};
use std::{
    fs,
    io::{self, Read},
    path::Path,
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if !(1..=2).contains(&args.len()) {
        return Err(
            "usage: composer-construct-discovered <independently-reviewed-request.json> [ollama-model]".into(),
        );
    }
    let path = Path::new(&args[0]);
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 2 * 1024 * 1024 {
        return Err("invalid reviewed request file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err("review request too large".into());
    }
    let request: DiscoveredPipelineRequest = serde_json::from_slice(&bytes)?;
    let proof = if let Some(model) = args.get(1) {
        construct_discovered_pipeline_with_model(
            &HttpCompositionModel {
                provider: ModelProvider::Ollama,
                model: model.clone(),
            },
            &request,
        )
    } else {
        construct_discovered_pipeline(&request)
    }
    .map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&proof)?);
    Ok(())
}
