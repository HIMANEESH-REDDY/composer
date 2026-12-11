param([string]$FixtureRoot = "$HOME\Downloads\composer-architecture-heldout")
$ErrorActionPreference = 'Stop'
$repos = [ordered]@{
  tokio = @('tokio-rs/tokio', '0dfdc6ac20029a0c0271626379504318d4f1c7f2')
  tower = @('tower-rs/tower', 'df06d70dbea345facbffb5881fe8647f53bf424d')
  bevy = @('bevyengine/bevy', '5c485c424a0834de2a701c85af364ec72367bb22')
  rustls = @('rustls/rustls', 'bd95fd9bdfe9d6e42b62d38e9e6ef38ac0f10608')
  nushell = @('nushell/nushell', '2141b6b6e14a43954914d61f981a02c183b1e10a')
}
New-Item -ItemType Directory -Force $FixtureRoot | Out-Null
$FixtureRoot = (Resolve-Path $FixtureRoot).Path
foreach ($name in $repos.Keys) {
    $url, $sha = $repos[$name]
    $dir = Join-Path $FixtureRoot $name
    if (!(Test-Path $dir)) {
        git init $dir
        if ($LASTEXITCODE) { throw "git init failed: $name" }
        git -C $dir -c core.hooksPath=NUL fetch --depth 1 "https://github.com/$url.git" $sha
        if ($LASTEXITCODE) { throw "fetch failed: $name" }
        git -C $dir -c core.hooksPath=NUL checkout --detach FETCH_HEAD
        if ($LASTEXITCODE) { throw "checkout failed: $name" }
    }
    $actual = git -C $dir rev-parse HEAD
    if ($LASTEXITCODE -or $actual -ne $sha) { throw "Unexpected revision: $name" }
    if (git -C $dir status --porcelain) { throw "Dirty fixture: $name" }
    $metadata = cargo metadata --offline --no-deps --format-version 1 --manifest-path (Join-Path $dir 'Cargo.toml')
    if ($LASTEXITCODE) { throw "Cargo metadata failed: $name" }
    $metadata | Set-Content -Encoding UTF8 (Join-Path $FixtureRoot "$name.metadata.json")
}
$env:COMPOSER_ARCHITECTURE_HELDOUT = $FixtureRoot
Push-Location (Join-Path $PSScriptRoot '..')
try {
    for ($trial = 1; $trial -le 3; $trial++) {
        Write-Output "TOPOLOGY TRIAL $trial"
        cargo test -p composer-integration --lib --offline -j 1 public_workspace_topology_matches_cargo -- --ignored --nocapture
        if ($LASTEXITCODE) { throw "Topology trial $trial failed" }
    }
} finally { Pop-Location }
