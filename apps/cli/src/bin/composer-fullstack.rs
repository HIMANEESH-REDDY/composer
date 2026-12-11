//! Draft a bounded HTTP/SQLite bundle from controlled application requirements.
use composer_orchestration::draft_fullstack_application;
use std::{
    error::Error,
    fs,
    io::{self, Read},
    path::Path,
};
fn read(path: &Path, max: u64) -> Result<Vec<u8>, Box<dyn Error>> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("expected regular input file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(max + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err("input exceeds limit".into());
    }
    Ok(bytes)
}
fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 2 {
        return Err("usage: composer-fullstack <requirement.txt> <initial.json>".into());
    }
    let req = String::from_utf8(read(Path::new(&args[0]), 8192)?)?;
    let initial = serde_json::from_slice(&read(Path::new(&args[1]), 65536)?)?;
    let draft = draft_fullstack_application(&req, &initial).map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&draft)?);
    Ok(())
}
