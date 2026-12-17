# Background-load sampling for the resident WinRust processes: CPU seconds per second, working set,
# handles — the numbers the README's "Light" claim rests on (v0.5.7 measured idle CPU 0.5 ms/s by hand).
# Run before and after a change; a regression shows up as a bigger ms/s than the run before.
# Usage:  powershell -File scripts\bench-bg.ps1 [-Seconds 5] [-Names topbar,rs-launcher,...]
# Needs no admin; GDI/USER object counts are not visible to Get-Process (they need GetGuiResources, so a
# per-exe selftest asserts those instead — see winrust_common::gdi).
param(
    [int]$Seconds = 5,
    [string[]]$Names = @("topbar", "rs-launcher", "rust-explorer", "Task manager", "rust-settings", "rs-shell", "rs", "rust-capture", "photoview", "reshell")
)

$ErrorActionPreference = "SilentlyContinue"
$procs = @(Get-Process | Where-Object { $Names -contains $_.Name } | Sort-Object Name)
if ($procs.Count -eq 0) {
    Write-Output "no WinRust processes found (looking for: $($Names -join ', '))"
    exit 1
}

$rows = @{}
foreach ($p in $procs) {
    $rows[$p.Id] = [pscustomobject]@{
        Name    = $p.Name
        Pid     = $p.Id
        Cpu0    = $p.TotalProcessorTime.TotalSeconds
        WsMB    = [math]::Round($p.WorkingSet64 / 1MB, 1)
        Handles = $p.HandleCount
        CpuPs   = 0.0
    }
}

Start-Sleep -Seconds $Seconds

$total = 0.0
foreach ($p in @($procs | Where-Object { -not $_.HasExited })) {
    $p.Refresh()
    $r = $rows[$p.Id]
    if ($null -eq $r) { continue }
    $r.CpuPs = [math]::Round(($p.TotalProcessorTime.TotalSeconds - $r.Cpu0) / $Seconds * 1000, 2) # ms/s
    $r.WsMB = [math]::Round($p.WorkingSet64 / 1MB, 1)
    $r.Handles = $p.HandleCount
    $total += $r.CpuPs
}

$rows.Values |
    Sort-Object @{e = "CpuPs"; Descending = $true }, Name |
    Format-Table @{l = "Name"; e = { $_.Name } }, Pid,
    @{l = "CPU ms/s"; e = { $_.CpuPs } },
    @{l = "WS MB"; e = { $_.WsMB } },
    @{l = "Handles"; e = { $_.Handles } } -AutoSize | Out-String -Width 200

Write-Output ("total CPU: {0} ms/s over {1} process(es), sampled {2}s" -f [math]::Round($total, 2), $rows.Count, $Seconds)
