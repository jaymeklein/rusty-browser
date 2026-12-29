# Check C1 (MEM-02): the browser shell process alone stays at or below the budget.
# Builds the release binary, starts it with a throwaway profile, waits for the filter engine and
# companion to be built and the shell to settle, reads the shell's private bytes (WebView2 child processes are not counted), and
# stops only the process it started.
# -SeedVault writes a full Ad Vault (1,000 ads, ad-noise check C1) into the profile first.
param(
    [int]$BudgetMB = 30,
    [int]$SettleSeconds = 15,
    [switch]$SeedVault
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
if (-not (Test-Path $cargo)) { $cargo = 'cargo' }

& $cargo build --release -p rusty-browser --manifest-path (Join-Path $root 'Cargo.toml') | Out-Host
if ($LASTEXITCODE -ne 0) { throw "release build failed" }
$exe = Join-Path $root 'target\release\rusty-browser.exe'

Add-Type -TypeDefinition @"
using System;
using System.Diagnostics;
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
    public static Process StartMinimizedNoActivate(string exe) {
        var si = new STARTUPINFO { cb = Marshal.SizeOf(typeof(STARTUPINFO)), dwFlags = 1, wShowWindow = 7 };
        PROCESS_INFORMATION pi;
        if (!CreateProcessW(exe, null, IntPtr.Zero, IntPtr.Zero, false, 0, IntPtr.Zero, null, ref si, out pi))
            throw new System.ComponentModel.Win32Exception();
        CloseHandle(pi.hThread); CloseHandle(pi.hProcess);
        return Process.GetProcessById(pi.dwProcessId);
    }
}
"@

$profileRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("rusty-mem-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $profileRoot | Out-Null
if ($SeedVault) {
    # 1,000 clicked ads from 100 sites to 20 networks over the last 90 days, text at its 200-char
    # limit, so the vault is as large as it gets.
    $data = Join-Path $profileRoot 'RustyBrowser\data'
    New-Item -ItemType Directory -Path $data -Force | Out-Null
    $now = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    $text = 'x' * 200
    $ads = for ($i = 0; $i -lt 1000; $i++) {
        $at = $now - ($i * 7776000L)
        @{ id = $i + 1; page = "https://site$($i % 100).example/page$i"; site = "site$($i % 100).example";
           link = "https://click.network$($i % 20).example/c?id=$i"; text = $text; image = $null;
           found_at = $at; state = @{ Clicked = $at }; attempts = 0 }
    }
    $pages = @{}
    foreach ($ad in $ads) { $pages[$ad.page] = $ad.found_at }
    $vault = @{ next_id = 1001; ads = @($ads); pages = $pages } | ConvertTo-Json -Depth 5 -Compress
    [System.IO.File]::WriteAllText((Join-Path $data 'vault.json'), $vault)
}
$previous = $env:LOCALAPPDATA
$env:LOCALAPPDATA = $profileRoot
try {
    # SW_SHOWMINNOACTIVE: minimized and never activated, so the check does not take focus.
    $process = [Launcher]::StartMinimizedNoActivate($exe)
} finally {
    $env:LOCALAPPDATA = $previous
}
try {
    # C1 is measured with the lists and resources loaded: wait for the engine and the companion
    # generation to be written on a fresh profile (downloads included), then let the shell settle.
    $deadline = (Get-Date).AddSeconds(180)
    do {
        Start-Sleep -Seconds 2
        $engine = Get-ChildItem -Path $profileRoot -Recurse -Filter 'engine.dat' -ErrorAction SilentlyContinue
        $companion = Get-ChildItem -Path $profileRoot -Recurse -Directory -Filter 'companion-*' -ErrorAction SilentlyContinue
    } until (($engine -and $companion) -or (Get-Date) -gt $deadline)
    if (-not ($engine -and $companion)) { throw "the filter engine and companion were not built within 180 s" }
    Start-Sleep -Seconds $SettleSeconds
    $process.Refresh()
    if ($process.HasExited) { throw "rusty-browser exited early with code $($process.ExitCode)" }
    $mb = [math]::Round($process.PrivateMemorySize64 / 1MB, 1)
    Write-Output "rusty-browser.exe private bytes: $mb MB (budget $BudgetMB MB)"
    if ($SeedVault) {
        # An unreadable store is renamed <name>.corrupt-<time> (DATA-02): then the vault measured
        # would have been empty.
        $aside = Get-ChildItem -Path (Join-Path $profileRoot 'RustyBrowser\data') -Filter 'vault.json.corrupt-*' -ErrorAction SilentlyContinue
        if ($aside -or -not (Test-Path (Join-Path $profileRoot 'RustyBrowser\data\vault.json'))) {
            throw "the seeded vault was not read"
        }
        Write-Output "seeded vault: 1,000 ads, read"
    }
} finally {
    if (-not $process.HasExited) { Stop-Process -Id $process.Id -Confirm:$false }
    Start-Sleep -Seconds 2
    Remove-Item -Recurse -Force $profileRoot -ErrorAction SilentlyContinue
}
if ($mb -gt $BudgetMB) { exit 1 }
exit 0
