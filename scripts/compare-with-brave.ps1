# Compare Rusty Browser with Brave: memory and CPU of each browser's whole process tree.
# Each browser starts minimized without activation (it never takes focus), with its own warmed
# throwaway profile, on the same pages. Only processes this script started are stopped.
param(
    [string]$Rusty,
    [string]$Brave = 'C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe',
    [int]$Runs = 3,
    [int]$Seconds = 90,
    [string]$Out
)
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class Launcher {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct STARTUPINFO {
        public int cb; public string lpReserved, lpDesktop, lpTitle;
        public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags;
        public short wShowWindow, cbReserved2; public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct PROCESS_INFORMATION { public IntPtr hProcess, hThread; public int dwProcessId, dwThreadId; }
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool CreateProcessW(string app, string cmd, IntPtr pa, IntPtr ta, bool inherit,
        uint flags, IntPtr env, string dir, ref STARTUPINFO si, out PROCESS_INFORMATION pi);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    public static int Start(string exe, string cmd) {
        // STARTF_USESHOWWINDOW + SW_SHOWMINNOACTIVE: minimized, never activated.
        var si = new STARTUPINFO { cb = Marshal.SizeOf(typeof(STARTUPINFO)), dwFlags = 1, wShowWindow = 7 };
        PROCESS_INFORMATION pi;
        if (!CreateProcessW(exe, cmd, IntPtr.Zero, IntPtr.Zero, false, 0, IntPtr.Zero, null, ref si, out pi))
            throw new System.ComponentModel.Win32Exception();
        CloseHandle(pi.hThread); CloseHandle(pi.hProcess);
        return pi.dwProcessId;
    }
}
"@

$sites = @(
    'https://en.wikipedia.org/wiki/Rust_(programming_language)',
    'https://github.com/rust-lang/rust',
    'https://news.ycombinator.com/',
    'https://www.reddit.com/r/rust/',
    'https://developer.mozilla.org/en-US/docs/Web/JavaScript',
    'https://edition.cnn.com/'
)
$scenarios = [ordered]@{ 'one-page' = @('https://duckduckgo.com/'); 'six-pages' = $sites }

function Get-Tree([int]$root) {
    $all = Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, CreationDate
    $ids = New-Object 'System.Collections.Generic.HashSet[int]'
    [void]$ids.Add($root)
    do {
        $added = $false
        foreach ($p in $all) {
            if ($ids.Contains([int]$p.ParentProcessId) -and -not $ids.Contains([int]$p.ProcessId)) {
                [void]$ids.Add([int]$p.ProcessId); $added = $true
            }
        }
    } while ($added)
    @($ids)
}

function Sample([int]$root, $cpuSeen) {
    $priv = 0L; $ws = 0L; $n = 0
    foreach ($id in (Get-Tree $root)) {
        $p = Get-Process -Id $id -ErrorAction SilentlyContinue
        if (-not $p) { continue }
        $n++; $priv += $p.PrivateMemorySize64; $ws += $p.WorkingSet64
        try { $cpuSeen[$id] = $p.TotalProcessorTime.TotalSeconds } catch {}
    }
    [pscustomobject]@{ Private = $priv; WorkingSet = $ws; Count = $n }
}

function Stop-Tree([int]$root) {
    $ids = Get-Tree $root
    foreach ($id in $ids) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
}

function Launch($name, $profile, $urls) {
    if ($name -eq 'Rusty') {
        $previous = $env:LOCALAPPDATA
        $env:LOCALAPPDATA = $profile
        try { return [Launcher]::Start($Rusty, "`"$Rusty`" " + ($urls -join ' ')) }
        finally { $env:LOCALAPPDATA = $previous }
    }
    $flags = "--user-data-dir=`"$profile`" --no-first-run --no-default-browser-check --mute-audio --disable-sync"
    [Launcher]::Start($Brave, "`"$Brave`" $flags " + ($urls -join ' '))
}

function Measure-Run($name, $profile, $urls) {
    $root = Launch $name $profile $urls
    $cpu = @{}
    $samples = @()
    $cpuAt30 = 0.0
    $start = Get-Date
    try {
        for ($t = 1; $t -le $Seconds; $t++) {
            Start-Sleep -Milliseconds 1000
            $s = Sample $root $cpu
            $samples += $s
            if ($t -eq 30) { $cpuAt30 = ($cpu.Values | Measure-Object -Sum).Sum }
        }
    } finally {
        Stop-Tree $root
    }
    $cpuEnd = ($cpu.Values | Measure-Object -Sum).Sum
    $last = $samples | Select-Object -Last 10
    [pscustomobject]@{
        Browser       = $name
        PeakPrivateMB = [math]::Round((($samples | Measure-Object Private -Maximum).Maximum) / 1MB, 1)
        PrivateMB     = [math]::Round((($last | Measure-Object Private -Average).Average) / 1MB, 1)
        WorkingSetMB  = [math]::Round((($last | Measure-Object WorkingSet -Average).Average) / 1MB, 1)
        Processes     = [math]::Round((($last | Measure-Object Count -Average).Average), 0)
        CpuLoadSec    = [math]::Round($cpuAt30, 2)
        CpuIdleSec    = [math]::Round($cpuEnd - $cpuAt30, 2)
    }
}

$work = Join-Path ([System.IO.Path]::GetTempPath()) "rusty-vs-brave-profiles"
Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
$results = @()
foreach ($b in 'Rusty', 'Brave') {
    $profile = Join-Path $work $b
    New-Item -ItemType Directory -Force $profile | Out-Null
    # Warm-up: first start downloads filter lists / components and builds caches; not counted.
    Write-Host "warm-up $b"
    [void](Measure-Run $b $profile $sites)
}
foreach ($scenario in $scenarios.Keys) {
    for ($r = 1; $r -le $Runs; $r++) {
        foreach ($b in 'Rusty', 'Brave') {
            $profile = Join-Path $work $b
            $row = Measure-Run $b $profile $scenarios[$scenario]
            $row | Add-Member Scenario $scenario
            $row | Add-Member Run $r
            Write-Host ($row | ConvertTo-Json -Compress)
            $results += $row
            Start-Sleep -Seconds 5
        }
    }
}
$results | ConvertTo-Json | Set-Content -Encoding utf8 $Out
