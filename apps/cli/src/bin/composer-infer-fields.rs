use composer_orchestration::{
    DescribedField, HttpCompositionModel, ModelProvider, infer_semantic_fields,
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
    source: Vec<DescribedField>,
    target: Vec<DescribedField>,
}
fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() != 2 && !(args.len() == 3 && args[2] == "--emit-adapter") {
        return Err(
            "usage: composer-infer-fields <ollama-model> <request.json> [--emit-adapter]".into(),
        );
    }
    let metadata = fs::symlink_metadata(&args[1])?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("expected regular request file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(&args[1])?
        .take(65537)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 65536 {
        return Err("request exceeds 64 KiB".into());
    }
    let request: Request = serde_json::from_slice(&bytes)?;
    let model = HttpCompositionModel {
        provider: ModelProvider::Ollama,
        model: args[0].clone(),
    };
    let result = infer_semantic_fields(&model, &request.source, &request.target)
        .map_err(io::Error::other)?;
    if args.len() == 3 {
        let adapter =
            composer_integration::compile_json_adapter(&result.fields).map_err(io::Error::other)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "mapping":result,"source":adapter,"execution_authorized":false,"independently_verified":false
            }))?
        );
    } else {
        println!("{}", serde_json::to_string_pretty(&result)?);
    }
    Ok(())
}
