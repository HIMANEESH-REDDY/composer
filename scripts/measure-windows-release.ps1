param(
    [Parameter(Mandatory = $true)]
    [string]$ExePath,
    [int]$Iterations = 25,
    [int]$Warmup = 3,
    [double]$MaxMedianMs = 250,
    [double]$MaxP95Ms = 750,
    [double]$MaxPeakWorkingSetMiB = 256,
    [double]$MaxExeMiB = 32,
    [string]$ProbeArguments = "--version",
    [ValidateRange(1, 120)][int]$ProbeTimeoutSeconds = 30,
    [string]$OutputPath = "composer-windows-performance.json"
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

if ($Iterations -lt 5) { throw "Iterations must be at least 5" }
if ($Warmup -lt 0) { throw "Warmup cannot be negative" }

$exe = (Resolve-Path $ExePath).Path
$exeInfo = Get-Item $exe
$exeMiB = [math]::Round($exeInfo.Length / 1MB, 3)
$exeSha256 = (Get-FileHash $exe -Algorithm SHA256).Hash.ToLowerInvariant()

# A private, non-inheritable job handle owns the probe and its descendants.
# Attach immediately after Process.Start; this is cleanup for trusted probes,
# not a sandbox for hostile code (pre-assignment process creation is possible).
if (-not ("Composer.Performance.ProbeJob" -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace Composer.Performance {
    public sealed class ProbeJob : IDisposable {
        [StructLayout(LayoutKind.Sequential)]
        private struct BasicLimits {
            public long PerProcessUserTimeLimit, PerJobUserTimeLimit;
            public uint LimitFlags;
            public UIntPtr MinimumWorkingSetSize, MaximumWorkingSetSize;
            public uint ActiveProcessLimit;
            public UIntPtr Affinity;
            public uint PriorityClass, SchedulingClass;
        }
        [StructLayout(LayoutKind.Sequential)]
        private struct IoCounters {
            public ulong ReadOperationCount, WriteOperationCount, OtherOperationCount;
            public ulong ReadTransferCount, WriteTransferCount, OtherTransferCount;
        }
        [StructLayout(LayoutKind.Sequential)]
        private struct ExtendedLimits {
            public BasicLimits BasicLimitInformation;
            public IoCounters IoInfo;
            public UIntPtr ProcessMemoryLimit, JobMemoryLimit, PeakProcessMemoryUsed, PeakJobMemoryUsed;
        }
        [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
        private static extern SafeFileHandle CreateJobObject(IntPtr attributes, string name);
        [DllImport("kernel32.dll", SetLastError=true)]
        private static extern bool SetInformationJobObject(SafeFileHandle job, int infoClass, ref ExtendedLimits limits, uint length);
        [DllImport("kernel32.dll", SetLastError=true)]
        private static extern bool AssignProcessToJobObject(SafeFileHandle job, IntPtr process);
        private SafeFileHandle handle;
        public ProbeJob() {
            handle = CreateJobObject(IntPtr.Zero, null);
            if (handle.IsInvalid) {
                int error = Marshal.GetLastWin32Error();
                handle.Dispose();
                throw new Win32Exception(error);
            }
            var limits = new ExtendedLimits();
            limits.BasicLimitInformation.LimitFlags = 0x2000; // KILL_ON_JOB_CLOSE
            if (!SetInformationJobObject(handle, 9, ref limits, (uint)Marshal.SizeOf(typeof(ExtendedLimits)))) {
                int error = Marshal.GetLastWin32Error();
                handle.Dispose();
                throw new Win32Exception(error);
            }
        }
        public void Attach(Process process) {
            if (!AssignProcessToJobObject(handle, process.Handle))
                throw new Win32Exception(Marshal.GetLastWin32Error());
        }
        public void Dispose() { handle.Dispose(); }
    }
}
"@
}

function Invoke-ComposerProbe {
    param([string]$Binary)

    $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $startInfo.FileName = $Binary
    $startInfo.Arguments = $ProbeArguments
    $startInfo.WorkingDirectory = (Get-Location).Path
    $startInfo.UseShellExecute = $false
    $startInfo.RedirectStandardOutput = $true
    $startInfo.RedirectStandardError = $true
    $startInfo.CreateNoWindow = $true

    $job = [Composer.Performance.ProbeJob]::new()
    $process = $null
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    try {
        $process = [System.Diagnostics.Process]::Start($startInfo)
        $job.Attach($process)
        $stdoutTask = $process.StandardOutput.ReadToEndAsync()
        $stderrTask = $process.StandardError.ReadToEndAsync()
        $peakBytes = 0L
        $deadlineMs = $ProbeTimeoutSeconds * 1000
        while (-not $process.HasExited) {
            if ($watch.ElapsedMilliseconds -ge $deadlineMs) {
                throw "Composer probe timed out after $ProbeTimeoutSeconds seconds"
            }
            try {
                $process.Refresh()
                $workingSet = $process.WorkingSet64
                if ($workingSet -gt $peakBytes) { $peakBytes = $workingSet }
            } catch [System.InvalidOperationException] {
                break
            }
            Start-Sleep -Milliseconds 1
        }
        # A descendant may retain a redirected handle after the probe exits.
        # Never wait indefinitely for either stream, even after process exit.
        $remaining = [int][math]::Max(0, $deadlineMs - $watch.ElapsedMilliseconds)
        if (-not $process.WaitForExit($remaining)) {
            throw "Composer probe timed out after $ProbeTimeoutSeconds seconds"
        }
        $remaining = [int][math]::Max(0, $deadlineMs - $watch.ElapsedMilliseconds)
        if (-not [System.Threading.Tasks.Task]::WaitAll(
            [System.Threading.Tasks.Task[]]@($stdoutTask, $stderrTask), $remaining)) {
            throw "Composer probe output timed out after $ProbeTimeoutSeconds seconds"
        }
        $stdout = $stdoutTask.GetAwaiter().GetResult()
        $stderr = $stderrTask.GetAwaiter().GetResult()
        $watch.Stop()
        $exitCode = $process.ExitCode
        try {
            $reportedPeak = $process.PeakWorkingSet64
            if ($reportedPeak -gt $peakBytes) { $peakBytes = $reportedPeak }
        } catch [System.InvalidOperationException] {
            # The live samples remain valid if the exited process cannot refresh.
        }
        $peakMiB = [math]::Round($peakBytes / 1MB, 3)
        $elapsedMs = [math]::Round($watch.Elapsed.TotalMilliseconds, 3)
    } finally {
        # Close the job even if the root already exited and a descendant kept
        # a redirected pipe open. The direct-process fallback covers attach failure.
        $job.Dispose()
        try {
            if ($null -ne $process -and -not $process.HasExited) {
                try {
                    $process.Kill()
                } catch [System.InvalidOperationException] {
                    if (-not $process.HasExited) { throw }
                }
                if (-not $process.WaitForExit(2000)) {
                    throw "Composer probe did not terminate after cleanup"
                }
            }
        } finally {
            if ($null -ne $process) { $process.Dispose() }
        }
    }

    if ($exitCode -ne 0) {
        throw "Composer probe failed with exit code $exitCode. stderr: $stderr"
    }
    if ([string]::IsNullOrWhiteSpace($stdout)) {
        throw "Composer probe produced no stdout for arguments: $ProbeArguments"
    }

    [pscustomobject]@{
        elapsed_ms = $elapsedMs
        peak_working_set_mib = $peakMiB
    }
}

for ($i = 0; $i -lt $Warmup; $i++) {
    Invoke-ComposerProbe -Binary $exe | Out-Null
}

$samples = @()
for ($i = 0; $i -lt $Iterations; $i++) {
    $samples += Invoke-ComposerProbe -Binary $exe
}

$times = @($samples.elapsed_ms | Sort-Object)
$peaks = @($samples.peak_working_set_mib)
$count = $times.Count
if (($count % 2) -eq 1) {
    $medianMs = [double]$times[[int][math]::Floor($count / 2)]
} else {
    $medianMs = ([double]$times[($count / 2) - 1] + [double]$times[$count / 2]) / 2
}
$p95Index = [math]::Max(0, [math]::Ceiling($count * 0.95) - 1)
$p95Ms = [double]$times[$p95Index]
$peakMiB = [double](($peaks | Measure-Object -Maximum).Maximum)

$medianMs = [math]::Round($medianMs, 3)
$p95Ms = [math]::Round($p95Ms, 3)
$peakMiB = [math]::Round($peakMiB, 3)

$checks = [ordered]@{
    median_elapsed_ms = ($medianMs -le $MaxMedianMs)
    p95_elapsed_ms = ($p95Ms -le $MaxP95Ms)
    peak_working_set_mib = ($peakMiB -le $MaxPeakWorkingSetMiB)
    executable_size_mib = ($exeMiB -le $MaxExeMiB)
}
$passed = -not ($checks.Values -contains $false)

$evidence = [ordered]@{
    schema_version = 1
    commit_sha = $env:GITHUB_SHA
    runner_os = $env:RUNNER_OS
    runner_arch = $env:RUNNER_ARCH
    os_version = [System.Environment]::OSVersion.VersionString
    processor_count = [System.Environment]::ProcessorCount
    executable = $exeInfo.Name
    executable_sha256 = $exeSha256
    executable_size_bytes = $exeInfo.Length
    executable_size_mib = $exeMiB
    probe_arguments = $ProbeArguments
    probe_timeout_seconds = $ProbeTimeoutSeconds
    warmup_runs = $Warmup
    measured_runs = $Iterations
    median_elapsed_ms = $medianMs
    p95_elapsed_ms = $p95Ms
    peak_working_set_mib = $peakMiB
    thresholds = [ordered]@{
        max_median_elapsed_ms = $MaxMedianMs
        max_p95_elapsed_ms = $MaxP95Ms
        max_peak_working_set_mib = $MaxPeakWorkingSetMiB
        max_executable_size_mib = $MaxExeMiB
    }
    checks = $checks
    passed = $passed
    samples = @($samples | ForEach-Object {
        [ordered]@{
            elapsed_ms = $_.elapsed_ms
            peak_working_set_mib = $_.peak_working_set_mib
        }
    })
}

$outputDir = Split-Path -Parent $OutputPath
if ($outputDir) { New-Item -ItemType Directory -Force -Path $outputDir | Out-Null }
$evidence | ConvertTo-Json -Depth 8 | Set-Content -Encoding UTF8 -Path $OutputPath

Write-Output ("PERF probe='{0}' median_ms={1} p95_ms={2} peak_mib={3} exe_mib={4} sha256={5}" -f $ProbeArguments, $medianMs, $p95Ms, $peakMiB, $exeMiB, $exeSha256)
if (-not $passed) {
    throw "Composer Windows release performance gate failed"
}
Write-Output "PASS Windows release performance gate"
