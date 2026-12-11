//! Generate a typed browser client and matching OpenAPI contract.
use composer_integration::{ApiEndpoint, compile_api_bindings};
use std::{
    error::Error,
    fs,
    io::{self, Read},
};
fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("usage: composer-api-bindings <endpoints.json>")?;
    if std::env::args_os().count() != 2 {
        return Err("expected one request file".into());
    }
    let metadata = fs::symlink_metadata(&path)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("expected regular request file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(1_048_577)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 1_048_576 {
        return Err("request exceeds 1 MiB".into());
    }
    let endpoints: Vec<ApiEndpoint> = serde_json::from_slice(&bytes)?;
    let bindings = compile_api_bindings(&endpoints).map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&bindings)?);
    Ok(())
}
