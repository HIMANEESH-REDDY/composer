use composer_orchestration::{
    CallableDraftRequest, CapsulePreparationRequest, DiscoveredGraphRequest, HttpCompositionModel,
    ModelProvider, construct_discovered_polyglot_graph, discover_graph_component_candidates,
    dispatch_discovered_adapter, draft_prepared_callable, prepare_discovered_capsule,
};
use std::{
    error::Error,
    fs,
    io::{self, Read},
};
fn main() -> Result<(), Box<dyn Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.first().is_some_and(|a| a == "draft") {
        if args.len() != 2 {
            return Err(
                "usage: composer-discovered-graph draft <callable-draft-request.json>".into(),
            );
        }
        let request: CallableDraftRequest = serde_json::from_slice(&read_bounded(&args[1])?)?;
        let result = draft_prepared_callable(&request).map_err(io::Error::other)?;
        println!("{}", serde_json::to_string_pretty(&result)?);
        return Ok(());
    }
    if args.first().is_some_and(|a| a == "prepare") {
        if args.len() != 3 {
            return Err("usage: composer-discovered-graph prepare <discovery-report.json> <preparation-request.json>".into());
        }
        let request: CapsulePreparationRequest = serde_json::from_slice(&read_bounded(&args[2])?)?;
        let result = prepare_discovered_capsule(&read_bounded(&args[1])?, &request)
            .map_err(io::Error::other)?;
        println!("{}", serde_json::to_string_pretty(&result)?);
        return Ok(());
    }
    if args.first().is_some_and(|a| a == "dispatch") {
        if args.len() != 4 {
            return Err("usage: composer-discovered-graph dispatch <approved-packet-sha256> <packet.json> <discovery-report.json>".into());
        }
        let result = dispatch_discovered_adapter(
            &read_bounded(&args[2])?,
            &args[1],
            &read_bounded(&args[3])?,
        )
        .map_err(io::Error::other)?;
        println!("{}", serde_json::to_string_pretty(&result)?);
        return Ok(());
    }
    if args.len() != 3 || !matches!(args[0].as_str(), "discover" | "construct") {
        return Err(
            "usage: composer-discovered-graph <discover|construct> <ollama-model> <request.json>"
                .into(),
        );
    }
    let bytes = read_bounded(&args[2])?;
    let r: DiscoveredGraphRequest = serde_json::from_slice(&bytes)?;
    let model = HttpCompositionModel {
        provider: ModelProvider::Ollama,
        model: args[1].clone(),
    };
    let result = if args[0] == "discover" {
        discover_graph_component_candidates(&model, &r)
    } else {
        construct_discovered_polyglot_graph(&model, &r)
    }
    .map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}

fn read_bounded(path: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 2 * 1024 * 1024 {
        return Err("invalid request file".into());
    }
    let mut bytes = vec![];
    fs::File::open(path)?
        .take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err("request exceeds bound".into());
    }
    Ok(bytes)
}
