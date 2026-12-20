# The one command that says whether a change is good: agent-lint, clippy (warnings are errors) and tests of all four Cargo projects.
#   check.ps1                  everything
#   check.ps1 -p topbar        one workspace package (also works for rust-search, chrome-rs, rust-glass)
#   check.ps1 -Json            compact structured JSON summary
#   check.ps1 -SkipLint        skip scripts\agent-lint.ps1
#   check.ps1 -Selftest        also run target\release\plugin-launcher.exe selftest
param(
    [Alias('p')][string]$Package,
    [switch]$Json,
    [switch]$SkipLint,
    [switch]$Selftest
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$steps = New-Object System.Collections.Generic.List[object]

function Run-Step {
    param(
        [string]$Step,
        [string]$Dir,
        [scriptblock]$Action
    )
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $ok = $true
    $errTail = ''
    if ($Json) {
        $out = @()
        $prevEap = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        try {
            $global:LASTEXITCODE = 0
            $out = @(& $Action 2>&1 | ForEach-Object { "$_" })
            if ($LASTEXITCODE -ne 0) {
                $ok = $false
                $errTail = ($out | Select-Object -Last 25) -join "`n"
            }
        } catch {
            $ok = $false
            $errTail = $_.Exception.Message
        } finally {
            $ErrorActionPreference = $prevEap
        }
    } else {
        try {
            $global:LASTEXITCODE = 0
            & $Action | Out-Host
            if ($global:LASTEXITCODE -ne 0) { $ok = $false }
        } catch {
            $ok = $false
            $errTail = $_.Exception.Message
            Write-Host "check: $Step failed: $errTail" -ForegroundColor Red
        }
    }
    $sw.Stop()
    $steps.Add([ordered]@{
        step        = $Step
        dir         = $Dir
        ok          = $ok
        duration_ms = [int]$sw.ElapsedMilliseconds
        error_tail  = $errTail
    })
    return $ok
}

# the installer embeds the plugin exes (build.rs), so it cannot compile with an empty payload\
if (-not $Package -and -not (Test-Path "$root\payload\*.exe")) {
    if (-not $Json) { Write-Host 'check: payload\ is empty, running build-plugins.ps1...' }
    $built = Run-Step -Step 'build-plugins' -Dir $root -Action {
        & "$PSScriptRoot\build-plugins.ps1"
    }
    if (-not $built) {
        if ($Json) {
            [ordered]@{ ok = $false; steps = @($steps.ToArray()) } | ConvertTo-Json -Depth 6
        } else {
            Write-Host "check: FAILED in build-plugins" -ForegroundColor Red
        }
        exit 1
    }
}

$failed = $false

# Run static guardrails on full checks unless skipped
if (-not $Package -and -not $SkipLint) {
    $lintArgs = if ($Json) { @('-Json') } else { @() }
    $lintOk = Run-Step -Step 'agent-lint' -Dir $root -Action {
        & "$PSScriptRoot\agent-lint.ps1" @lintArgs
    }
    if (-not $lintOk) { $failed = $true }
}

# assigned in each branch: an `if` used as a value unrolls `, @(..)`, and -p then ran in a folder named after the first
# letter of the path ("Cannot find path '...\D'")
if ($Package) {
    if ($Package -eq 'rust-search') {
        $runs = , @("$root\plugins\rust-search", @())
    } elseif ($Package -eq 'chrome-rs') {
        $runs = , @("$root\plugins\chrome-rs", @())
    } elseif ($Package -eq 'rust-glass') {
        $runs = , @("$root\vendor\rust-glass", @())
    } else {
        $runs = , @($root, @('-p', $Package))
    }
} else {
    $runs = @($root, @('--workspace')),
            @("$root\plugins\rust-search", @()),
            @("$root\plugins\chrome-rs", @()),
            @("$root\vendor\rust-glass", @())
}

if (-not $failed) {
    foreach ($r in $runs) {
        $dir = $r[0]
        $sel = $r[1]
        $label = if ($dir -eq $root) {
            if ($Package) { $Package } else { 'workspace' }
        } else {
            Split-Path $dir -Leaf
        }
        Push-Location $dir
        try {
            $clippyOk = Run-Step -Step "clippy:$label" -Dir $dir -Action {
                cargo clippy @sel --all-targets -- -D warnings
            }
            if (-not $clippyOk) {
                $failed = $true
                break
            }
            $testOk = Run-Step -Step "test:$label" -Dir $dir -Action {
                cargo test @sel
            }
            if (-not $testOk) {
                $failed = $true
                break
            }
        } finally {
            Pop-Location
        }
    }
}

if (-not $failed -and $Selftest) {
    $launcherExe = "$root\target\release\plugin-launcher.exe"
    if (-not (Test-Path $launcherExe)) {
        $steps.Add([ordered]@{
            step        = 'selftest'
            dir         = $root
            ok          = $false
            duration_ms = 0
            error_tail  = "plugin-launcher.exe not built at $launcherExe; run scripts\build-all.ps1 first"
        })
        $failed = $true
    } else {
        $stOk = Run-Step -Step 'selftest' -Dir $root -Action {
            & $launcherExe selftest
        }
        if (-not $stOk) { $failed = $true }
    }
}

if ($Json) {
    [ordered]@{
        ok    = (-not $failed)
        steps = @($steps.ToArray())
    } | ConvertTo-Json -Depth 6
} else {
    if ($failed) {
        $bad = $steps | Where-Object { -not $_.ok } | Select-Object -First 1
        Write-Host "check: FAILED in $($bad.step) ($($bad.dir))" -ForegroundColor Red
    } else {
        Write-Host 'check: OK' -ForegroundColor Green
    }
}

if ($failed) { exit 1 }
exit 0
