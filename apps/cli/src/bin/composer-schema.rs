//! Render reviewed schema migration proposals without touching a database.
use composer_integration::{SchemaMigrationRequest, compile_schema_migration};
use std::{
    error::Error,
    fs,
    io::{self, Read},
};

fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("usage: composer-schema <request.json>")?;
    if std::env::args_os().count() != 2 {
        return Err("expected one request file".into());
    }
    let metadata = fs::symlink_metadata(&path)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("expected regular request file".into());
    }
    let mut input = Vec::new();
    fs::File::open(path)?
        .take(1_048_577)
        .read_to_end(&mut input)?;
    if input.len() > 1_048_576 {
        return Err("request exceeds 1 MiB".into());
    }
    let request: SchemaMigrationRequest = serde_json::from_slice(&input)?;
    let migration = compile_schema_migration(&request).map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&migration)?);
    Ok(())
}
