use composer_orchestration::{RelationalEvolution, compile_relational_evolution};
use std::{
    error::Error,
    fs,
    io::{self, Read},
};
fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("usage: composer-evolve-relational <request.json>")?;
    if std::env::args_os().count() != 2 {
        return Err("expected one request file".into());
    }
    let m = fs::symlink_metadata(&path)?;
    if !m.is_file() || m.file_type().is_symlink() {
        return Err("expected regular file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(1048577)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 1048576 {
        return Err("input exceeds limit".into());
    }
    let request: RelationalEvolution = serde_json::from_slice(&bytes)?;
    let plan = compile_relational_evolution(&request).map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&plan)?);
    Ok(())
}
