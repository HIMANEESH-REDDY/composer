use composer_orchestration::{ComputedRelationalModel, draft_computed_relational_application};
use std::{
    error::Error,
    fs,
    io::{self, Read},
};
fn main() -> Result<(), Box<dyn Error>> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.len() != 1 {
        return Err("usage: composer-relational-computed <model.json>".into());
    }
    let meta = fs::symlink_metadata(&args[0])?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err("expected regular file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(&args[0])?
        .take(1048577)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 1048576 {
        return Err("model exceeds 1 MiB".into());
    }
    let model: ComputedRelationalModel = serde_json::from_slice(&bytes)?;
    let draft = draft_computed_relational_application(&model).map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&draft)?);
    Ok(())
}
