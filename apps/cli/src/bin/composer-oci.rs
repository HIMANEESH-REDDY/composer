fn main() -> Result<(), Box<dyn std::error::Error>> {
    composer_orchestration::run_oci_deployment(&std::env::args().skip(1).collect::<Vec<_>>())
        .map_err(std::io::Error::other)?;
    Ok(())
}
