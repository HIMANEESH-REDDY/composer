use std::{
    fs,
    io::{self, Read},
    path::Path,
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 3 {
        return Err("usage: composer-tune-relational <contract.json> <absolute-new-destination> <pairs:3-7>".into());
    }
    let meta = fs::symlink_metadata(&args[0])?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 1024 * 1024 {
        return Err("invalid contract file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(&args[0])?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 1024 * 1024 {
        return Err("contract exceeds bound".into());
    }
    let contract = serde_json::from_slice(&bytes)?;
    let result = composer_orchestration::tune_verified_relational(
        &contract,
        Path::new(&args[1]),
        args[2].parse()?,
    )
    .map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
