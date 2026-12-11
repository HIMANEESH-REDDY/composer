use std::{
    fs,
    io::{self, Read},
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a = std::env::args().skip(1).collect::<Vec<_>>();
    if !matches!(a.len(), 3 | 4) {
        return Err("usage: composer-pg-pool <model.json> <replicas:1-4> <loopback-port:0 for automatic> [max-replicas:1-4]".into());
    }
    let m = fs::symlink_metadata(&a[0])?;
    if !m.is_file() || m.file_type().is_symlink() || m.len() > 1048576 {
        return Err("invalid model file".into());
    }
    let mut data = Vec::new();
    fs::File::open(&a[0])?
        .take(1048577)
        .read_to_end(&mut data)?;
    if data.len() > 1048576 {
        return Err("model exceeds bound".into());
    }
    let initial: usize = a[1].parse()?;
    let maximum = if a.len() == 4 { a[3].parse()? } else { initial };
    composer_orchestration::run_postgres_pool_bounded(
        &serde_json::from_slice(&data)?,
        initial,
        a[2].parse()?,
        maximum,
    )
    .map_err(io::Error::other)?;
    Ok(())
}
