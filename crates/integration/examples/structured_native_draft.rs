//! Emit generated native ABI sources without executing them.
use composer_integration::{StructuredNativeAbiSpec, compile_structured_native_abi};
use std::io::{self, Read};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    io::stdin().take(1024 * 1024 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > 1024 * 1024 {
        return Err("spec too large".into());
    }
    let spec: StructuredNativeAbiSpec = serde_json::from_slice(&bytes)?;
    let draft = compile_structured_native_abi(&spec)?;
    println!("{}", serde_json::to_string(&draft)?);
    Ok(())
}
