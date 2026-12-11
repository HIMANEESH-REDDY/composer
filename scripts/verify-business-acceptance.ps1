# Windows-only fail-closed business inference acceptance runner.
[CmdletBinding()]
param(
    [switch]$RestoreBuildTools,
    [switch]$StartDocker,
    [switch]$PreflightOnly,
    [string]$Model = 'qwen3.5:0.8b',
    [string]$PostgresImageId = $env:COMPOSER_POSTGRES_IMAGE_ID
)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Set-Location $repo
function Invoke-Checked([string]$Command, [string[]]$Arguments) {
    & $Command @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Command failed (exit $LASTEXITCODE)" }
}
function Free-GiB {
    return [double](Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1MB
}
function Require-Capacity {
    if ((Free-GiB) -lt 3) { throw 'At least 3 GiB of available memory is required before starting a heavy gate.' }
    if (Get-Process cargo,rustc -ErrorAction SilentlyContinue) {
        throw 'An unrelated Cargo/Rust process is active; do not interrupt it.'
    }
}
function Find-VcVars {
    $vswhere = Join-Path ([Environment]::GetEnvironmentVariable('ProgramFiles(x86)')) 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (!(Test-Path $vswhere)) { return $null }
    $root = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (!$root) { return $null }
    $path = Join-Path $root 'VC\Auxiliary\Build\vcvars64.bat'
    if (Test-Path $path) { return $path }
    return $null
}
function Enter-VcVars([string]$Path) {
    $lines = & cmd.exe /d /s /c ('""' + $Path + '" >nul && set"')
    if ($LASTEXITCODE -ne 0) { throw 'MSVC environment setup failed.' }
    foreach ($line in $lines) {
        $i = $line.IndexOf('=')
        if ($i -gt 0) {
            [Environment]::SetEnvironmentVariable($line.Substring(0,$i),$line.Substring($i+1),'Process')
        }
    }
    if (!(Get-Command link.exe -ErrorAction SilentlyContinue)) { throw 'MSVC linker still unavailable.' }
}
function Docker-Ready {
    & cmd.exe /d /c 'docker version --format "{{.Server.Version}}" >nul 2>nul'
    return $LASTEXITCODE -eq 0
}
$vcvars = Find-VcVars
$dockerReady = Docker-Ready
$elevated = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
[pscustomobject]@{
    FreeGiB = [Math]::Round((Free-GiB),2)
    MsvcInstalled = [bool]$vcvars
    DockerReady = $dockerReady
    Elevated = $elevated
    ActiveRustProcesses = @(Get-Process cargo,rustc -ErrorAction SilentlyContinue).Count
} | Format-List
if ($PreflightOnly) { return }

if (!$vcvars -and $RestoreBuildTools) {
    Require-Capacity
    if (!$elevated) { throw 'MSVC installation requires an elevated PowerShell.' }
    Invoke-Checked 'winget' @('install','--id','Microsoft.VisualStudio.2022.BuildTools','--exact','--source','winget','--override','--wait --passive --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended','--accept-source-agreements','--accept-package-agreements')
    $vcvars = Find-VcVars
}
if (!$vcvars) { throw 'MSVC C++ Build Tools/Windows SDK are missing.' }
Enter-VcVars $vcvars
if ($PostgresImageId -notmatch '^sha256:[0-9a-f]{64}$') {
    throw 'Supply a locally present, pinned PostgreSQL image ID via -PostgresImageId.'
}
Require-Capacity
if (!$dockerReady -and $StartDocker) {
    $desktop = Join-Path $env:ProgramFiles 'Docker\Docker\Docker Desktop.exe'
    if (!(Test-Path $desktop)) { throw 'Docker Desktop is missing.' }
    if (!(Get-Process 'Docker Desktop' -ErrorAction SilentlyContinue)) { Start-Process $desktop }
    for ($attempt=0; $attempt -lt 30; $attempt++) {
        if (Docker-Ready) { $dockerReady=$true; break }
        Start-Sleep -Seconds 2
    }
}
if (!$dockerReady) { throw 'Docker is not ready.' }
$resolved = & docker image inspect $PostgresImageId --format '{{.Id}}'
if ($LASTEXITCODE -ne 0 -or $resolved -ne $PostgresImageId) { throw 'Pinned PostgreSQL image is not present.' }
$env:COMPOSER_POSTGRES_IMAGE_ID = $PostgresImageId

# Dedicated target directory keeps other checkout artifacts untouched.
$env:CARGO_TARGET_DIR = Join-Path $repo 'target'
$env:CARGO_BUILD_JOBS = '1'
Require-Capacity
Invoke-Checked 'cargo' @('test','-p','composer-orchestration','--lib','relational','--','--nocapture')
Invoke-Checked 'cargo' @('build','-p','composer-cli','--bin','composer-relational','--bin','composer-infer-relational','--bin','composer-infer-workflow')
$compiler = Join-Path $env:CARGO_TARGET_DIR 'debug\composer-relational.exe'
$infer = Join-Path $env:CARGO_TARGET_DIR 'debug\composer-infer-relational.exe'
$workflow = Join-Path $env:CARGO_TARGET_DIR 'debug\composer-infer-workflow.exe'
Invoke-Checked 'python' @('tests/test_pg_aggregate_catalog.py')
Invoke-Checked 'python' @('tests/test_semantic_business_repair.py')
Invoke-Checked 'python' @('tests/test_live_typed_business_rules.py',$compiler)
Invoke-Checked 'python' @('tests/test_live_aggregate_business_rules.py',$compiler)
Invoke-Checked 'python' @('tests/test_live_inferred_business_rules.py',$infer,$compiler,$Model,'--compiler-control')
Require-Capacity
Invoke-Checked 'python' @('tests/test_live_inferred_business_rules.py',$infer,$compiler,$Model)
Require-Capacity
Invoke-Checked 'python' @('tests/test_live_typed_business_rules.py',$compiler,'--live',$infer,$Model)
Require-Capacity
Invoke-Checked 'python' @('tests/test_live_inferred_workflow.py',$workflow,$compiler,$Model)
Require-Capacity
Invoke-Checked 'python' @('tests/test_live_postgres_aggregate_concurrency.py',$compiler)
Write-Output 'All listed business acceptance gates passed. Review and merge separately; no Git push was performed.'
