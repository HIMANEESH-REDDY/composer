fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    composer_orchestration::run_local_deployment(&args).map_err(std::io::Error::other)?;
    Ok(())
}
