use composer_orchestration::{
    HttpCompositionModel, ModelProvider, ReviewedConstruction, construct_verified_upstream,
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    error::Error,
    fs,
    io::{self, Read},
    path::PathBuf,
};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    construction: ReviewedConstruction,
    acceptance: Value,
    destination: PathBuf,
}
fn main() -> Result<(), Box<dyn Error>> {
    let a = std::env::args().skip(1).collect::<Vec<_>>();
    if a.len() != 2 {
        return Err("usage: composer-construct-upstream <ollama-model> <request.json>".into());
    }
    let m = fs::symlink_metadata(&a[1])?;
    if !m.is_file() || m.file_type().is_symlink() || m.len() > 1024 * 1024 {
        return Err("invalid request file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(&a[1])?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 1024 * 1024 {
        return Err("request exceeds bound".into());
    }
    let r: Request = serde_json::from_slice(&bytes)?;
    let model = HttpCompositionModel {
        provider: ModelProvider::Ollama,
        model: a[0].clone(),
    };
    let result =
        construct_verified_upstream(&model, &r.construction, &r.acceptance, &r.destination)
            .map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
