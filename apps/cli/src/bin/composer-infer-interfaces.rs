use composer_orchestration::{HttpCompositionModel, ModelProvider, infer_component_interfaces};
use std::{
    error::Error,
    fs,
    io::{self, Read},
};
fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        return Err("usage: composer-infer-interfaces <ollama-model> <requirement.txt>".into());
    }
    let m = fs::symlink_metadata(&args[1])?;
    if !m.is_file() || m.file_type().is_symlink() {
        return Err("expected regular requirement file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(&args[1])?
        .take(4097)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 4096 {
        return Err("requirement exceeds 4 KiB".into());
    }
    let requirement = String::from_utf8(bytes)?;
    let model = HttpCompositionModel {
        provider: ModelProvider::Ollama,
        model: args[0].clone(),
    };
    let draft = infer_component_interfaces(&model, &requirement).map_err(io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&draft)?);
    Ok(())
}
