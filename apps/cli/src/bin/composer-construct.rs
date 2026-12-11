use composer_orchestration::{
    HttpCompositionModel, ModelProvider, construct_verified_fullstack,
    construct_verified_relational,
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
    let a = std::env::args().skip(1).collect::<Vec<_>>();
    if !matches!(
        a.first().map(String::as_str),
        Some("relational") | Some("scalar")
    ) || !(a.len() == 5 && a[0] == "relational" || a.len() == 6 && a[0] == "scalar")
    {
        return Err("usage: composer-construct <relational|scalar> <ollama-model> <requirement.txt> <acceptance.json> <absolute-destination> [initial.json for scalar]".into());
    }
    let req = String::from_utf8(read(&a[2], 8192)?)?;
    let acceptance = serde_json::from_slice(&read(&a[3], 1024 * 1024)?)?;
    let model = HttpCompositionModel {
        provider: ModelProvider::Ollama,
        model: a[1].clone(),
    };
    let proof = if a[0] == "scalar" {
        let initial = serde_json::from_slice(&read(&a[5], 65536)?)?;
        construct_verified_fullstack(&model, &req, &initial, &acceptance, Path::new(&a[4]))
    } else {
        construct_verified_relational(&model, &req, &acceptance, Path::new(&a[4]))
    }
    .map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&proof)?);
    Ok(())
}
