use composer_orchestration::{
    RelationalModel, draft_postgres_aggregate_candidate, draft_postgres_relational_application,
    draft_relational_application,
};
use std::{
    error::Error,
    fs,
    io::{self, Read},
};
fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("usage: composer-relational <model.json>")?;
    let extra = std::env::args_os().nth(2);
    let candidate =
        extra.as_deref() == Some(std::ffi::OsStr::new("--postgres-aggregate-experimental"));
    let postgres = candidate || extra.as_deref() == Some(std::ffi::OsStr::new("--postgres"));
    if std::env::args_os().count() != if postgres { 3 } else { 2 } {
        return Err("expected one model file".into());
    }
    let meta = fs::symlink_metadata(&path)?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err("expected regular file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(1048577)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 1048576 {
        return Err("model exceeds 1 MiB".into());
    }
    let model: RelationalModel = serde_json::from_slice(&bytes)?;
    let draft = if candidate {
        draft_postgres_aggregate_candidate(&model)
    } else if postgres {
        draft_postgres_relational_application(&model)
    } else {
        draft_relational_application(&model)
    }
    .map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&draft)?);
    Ok(())
}
