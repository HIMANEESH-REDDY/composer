use composer_orchestration::{
    HttpCompositionModel, ModelProvider, construct_verified_relational,
    construct_verified_tuned_relational,
};
use std::{
    error::Error,
    fs,
    io::{self, Read},
    path::Path,
};
fn read(path: &str, max: u64) -> Result<Vec<u8>, Box<dyn Error>> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > max {
        return Err("invalid input file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(max + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err("input exceeds bound".into());
    }
    Ok(bytes)
}
fn main() -> Result<(), Box<dyn Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if !matches!(args.len(), 4 | 5) {
        return Err("usage: composer-construct-relational <ollama-model> <requirement.txt> <independent-acceptance.json> <absolute-destination> [tuning-pairs:3-7]".into());
    }
    let req = String::from_utf8(read(&args[1], 8192)?)?;
    let acceptance = serde_json::from_slice(&read(&args[2], 1024 * 1024)?)?;
    let model = HttpCompositionModel {
        provider: ModelProvider::Ollama,
        model: args[0].clone(),
    };
    let proof = if args.len() == 5 {
        construct_verified_tuned_relational(
            &model,
            &req,
            &acceptance,
            Path::new(&args[3]),
            args[4].parse()?,
        )
    } else {
        construct_verified_relational(&model, &req, &acceptance, Path::new(&args[3]))
    }
    .map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&proof)?);
    Ok(())
}
