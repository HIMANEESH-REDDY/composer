$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest
$root = Split-Path $PSScriptRoot -Parent
$measure = Join-Path $root "scripts/measure-windows-release.ps1"
$dir = Join-Path ([IO.Path]::GetTempPath()) ("composer-perf-timeout-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $dir | Out-Null
try {
    $good = Join-Path $dir "success.json"
    & $measure -ExePath $env:ComSpec -ProbeArguments '/d /c echo owned-fixture' -Iterations 5 -Warmup 0 -ProbeTimeoutSeconds 10 -MaxMedianMs 10000 -MaxP95Ms 10000 -MaxPeakWorkingSetMiB 512 -OutputPath $good
    $result = Get-Content $good -Raw | ConvertFrom-Json
    if (-not $result.passed -or $result.samples.Count -ne 5 -or $result.probe_timeout_seconds -ne 10) {
        throw "Normal probe regression"
    }
    $marker = Join-Path $dir "pid.txt"
    $bad = Join-Path $dir "timeout.json"
    $child = "Set-Content -LiteralPath '" + $marker.Replace("'", "''") + "' -Value `$PID; Start-Sleep -Seconds 30"
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($child))
    $ps = Join-Path $env:SystemRoot "System32/WindowsPowerShell/v1.0/powershell.exe"
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $caught = $false
    try {
        & $measure -ExePath $ps -ProbeArguments "-NoProfile -NonInteractive -EncodedCommand $encoded" -Iterations 5 -Warmup 0 -ProbeTimeoutSeconds 5 -OutputPath $bad
    } catch {
        if ($_.Exception.Message -notmatch "Composer probe timed out after 5 seconds") { throw }
        $caught = $true
    }
    $watch.Stop()
    if (-not $caught -or $watch.Elapsed.TotalSeconds -gt 12 -or (Test-Path $bad)) {
        throw "Timeout did not fail closed within the expected bound"
    }
    if (-not (Test-Path $marker)) { throw "Stalled fixture did not start" }
    $childPid = [int](Get-Content $marker)
    if (Get-Process -Id $childPid -ErrorAction SilentlyContinue) {
        throw "Stalled probe process survived timeout"
    }
    Write-Output "PASS normal probe, timeout rejection, no false success evidence, and child cleanup"
    Write-Output ("Timeout observed in {0:F3} seconds" -f $watch.Elapsed.TotalSeconds)
    # The fixture spawns a child that inherits the redirected output handles.
    # Test both a hung root and a root that exits before the child.
    $python = (Get-Command python -ErrorAction Stop).Source
    $fixture = Join-Path $dir "tree.py"
    @"
import os, pathlib, subprocess, sys, time
marker, mode = sys.argv[1:]
child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(25)"])
pathlib.Path(marker).write_text(str(os.getpid()) + "\n" + str(child.pid), encoding="ascii")
if mode == "root-stalls":
    time.sleep(25)
else:
    print("owned root exited", flush=True)
"@ | Set-Content -LiteralPath $fixture -Encoding ASCII
    foreach ($mode in @("root-stalls", "root-exits")) {
        $marker = Join-Path $dir "$mode-pids.txt"
        $output = Join-Path $dir "$mode.json"
        $watch = [Diagnostics.Stopwatch]::StartNew()
        $caught = $false
        try {
            & $measure -ExePath $python -ProbeArguments ('"' + $fixture + '" "' + $marker + '" ' + $mode) -Iterations 5 -Warmup 0 -ProbeTimeoutSeconds 5 -OutputPath $output
        } catch {
            $expected = if ($mode -eq "root-exits") { "Composer probe output timed out after 5 seconds" } else { "Composer probe timed out after 5 seconds" }
            if ($_.Exception.Message -notlike "*$expected*") { throw }
            $caught = $true
        }
        $watch.Stop()
        if (-not $caught -or $watch.Elapsed.TotalSeconds -gt 12 -or (Test-Path $output)) {
            throw "Tree timeout did not fail closed: $mode"
        }
        if (-not (Test-Path $marker)) { throw "Tree fixture did not start: $mode" }
        $ids = @(Get-Content $marker | ForEach-Object { [int]$_ })
        if ($ids.Count -ne 2) { throw "Tree fixture did not record two processes" }
        # Job termination is asynchronous; allow a small bounded drain.
        $drain = [Diagnostics.Stopwatch]::StartNew()
        do {
            $remaining = @(Get-Process -Id $ids -ErrorAction SilentlyContinue)
            if ($remaining.Count -eq 0) { break }
            Start-Sleep -Milliseconds 50
        } while ($drain.ElapsedMilliseconds -lt 2000)
        if ($remaining.Count) { throw "Probe descendant survived: $mode" }
        Write-Output ("PASS {0}: root and descendant gone; elapsed {1:F3} seconds" -f $mode, $watch.Elapsed.TotalSeconds)
    }
} finally {
    Remove-Item -LiteralPath $dir -Recurse -Force
}
