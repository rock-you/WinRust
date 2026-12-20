# Starts a built program, saves a PNG of its window, verifies it is non-blank and crash-free, and closes the process.
# Only for programs with an ordinary window or native --shot mode.
# Never topbar, rs-shell or the installer: they change the desktop or need admin rights.
#   shot-window.ps1 rust-settings out.png [arguments...]
#   shot-window.ps1 rust-shortcuts out.png -Json
param(
    [Parameter(Mandatory)][ValidateSet('rust-settings', 'rust-explorer', 'wintools', 'photoview', 'wiztree', 'rust-shortcuts', 'oxid-settings', 'rtaskmgr-win32')][string]$Name,
    [Parameter(Mandatory)][string]$Png,
    [switch]$Json,
    [int]$WaitMs = 800,
    [Parameter(ValueFromRemainingArguments)][string[]]$Rest
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Set-Location $root

$sw = [System.Diagnostics.Stopwatch]::StartNew()
$fullPng = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Png)
$pngDir = Split-Path -Parent $fullPng
if ($pngDir -and -not (Test-Path $pngDir)) {
    New-Item -ItemType Directory -Force -Path $pngDir | Out-Null
}

$width = 0
$height = 0
$distinctColors = 0
$isBlank = $true
$crashDetected = $false
$errMsg = ''
$ok = $false

function Emit-Result {
    $sw.Stop()
    if ($Json) {
        [ordered]@{
            ok              = $ok
            name            = $Name
            png             = $fullPng
            width           = $width
            height          = $height
            distinct_colors = $distinctColors
            is_blank        = $isBlank
            crash_detected  = $crashDetected
            duration_ms     = [int]$sw.ElapsedMilliseconds
            error           = $errMsg
        } | ConvertTo-Json -Depth 6
    } else {
        if ($ok) {
            Write-Host "saved $Png (${width}x${height}, colors=$distinctColors)"
        } else {
            Write-Host "shot-window: FAILED ($Name): $errMsg" -ForegroundColor Red
        }
    }
    if (-not $ok) { exit 1 }
    exit 0
}

# Build target
$prevEap = $ErrorActionPreference
$ErrorActionPreference = 'Continue'
try {
    $global:LASTEXITCODE = 0
    $buildOut = @(cargo build -q -p $Name 2>&1 | ForEach-Object { "$_" })
    $buildCode = $LASTEXITCODE
} finally {
    $ErrorActionPreference = $prevEap
}
if ($buildCode -ne 0) {
    $errMsg = "cargo build -p $Name failed: " + (($buildOut | Select-Object -Last 10) -join ' ')
    Emit-Result
}

$startedAt = Get-Date
$exePath = Join-Path $root "target\debug\$Name.exe"

try {
    if ($Name -eq 'oxid-settings') {
        # Native headless off-screen snapshot path
        $shotArgs = @('--shot', $fullPng)
        if ($Rest) { $shotArgs += $Rest }
        $p = Start-Process -FilePath $exePath -ArgumentList $shotArgs -PassThru -NoNewWindow
        if (-not $p.WaitForExit(15000)) {
            Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
            throw "oxid-settings --shot timed out after 15s"
        }
        $p.Refresh()
        if ($p.ExitCode -ne 0) {
            throw "oxid-settings --shot exited with code $($p.ExitCode)"
        }
    } else {
        Add-Type -AssemblyName System.Drawing
        Add-Type 'using System; using System.Runtime.InteropServices; public static class Shot {
            [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
            [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
            [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
            [DllImport("user32.dll")] public static extern bool SetProcessDPIAware(); }'
        [void][Shot]::SetProcessDPIAware()
        $start = @{ FilePath = $exePath; PassThru = $true }
        if ($Rest) { $start.ArgumentList = $Rest }
        $p = Start-Process @start
        try {
            for ($i = 0; $i -lt 50 -and -not $p.MainWindowHandle; $i++) { Start-Sleep -Milliseconds 100; $p.Refresh() }
            if (-not $p.MainWindowHandle) { throw "$Name showed no window (already running, or it exited)" }
            Start-Sleep -Milliseconds $WaitMs # first paint and the data behind it
            $r = New-Object Shot+RECT
            [void][Shot]::GetWindowRect($p.MainWindowHandle, [ref]$r)
            $w = $r.R - $r.L
            $h = $r.B - $r.T
            if ($w -le 0 -or $h -le 0) { throw "$Name window has invalid bounds (${w}x${h})" }
            $bmp = New-Object System.Drawing.Bitmap $w, $h
            try {
                $g = [System.Drawing.Graphics]::FromImage($bmp)
                try {
                    $dc = $g.GetHdc()
                    try {
                        [void][Shot]::PrintWindow($p.MainWindowHandle, $dc, 2) # PW_RENDERFULLCONTENT
                    } finally {
                        $g.ReleaseHdc($dc)
                    }
                } finally {
                    $g.Dispose()
                }
                $bmp.Save($fullPng)
            } finally {
                $bmp.Dispose()
            }
        } finally {
            if (-not $p.HasExited) { Stop-Process -Id $p.Id -ErrorAction SilentlyContinue }
        }
    }

    if (-not (Test-Path $fullPng)) {
        throw "PNG was not created at $fullPng"
    }

    Add-Type -AssemblyName System.Drawing
    $img = [System.Drawing.Bitmap]::FromFile($fullPng)
    try {
        $width = $img.Width
        $height = $img.Height
        $seen = New-Object 'System.Collections.Generic.HashSet[int]'
        $steps = 16
        for ($ix = 0; $ix -lt $steps; $ix++) {
            $x = [int]([math]::Floor($ix * ($width - 1) / [math]::Max(1, $steps - 1)))
            for ($iy = 0; $iy -lt $steps; $iy++) {
                $y = [int]([math]::Floor($iy * ($height - 1) / [math]::Max(1, $steps - 1)))
                [void]$seen.Add($img.GetPixel($x, $y).ToArgb())
            }
        }
        $distinctColors = $seen.Count
        $isBlank = ($distinctColors -le 1)
    } finally {
        $img.Dispose()
    }

    $crashDir = Join-Path $env:LOCALAPPDATA 'WinRust\crash'
    if (Test-Path $crashDir) {
        foreach ($cf in @('crash.log', 'backtrace.log')) {
            $cp = Join-Path $crashDir $cf
            if (Test-Path $cp) {
                $item = Get-Item $cp
                if ($item.LastWriteTime -ge $startedAt) {
                    $crashDetected = $true
                }
            }
        }
    }

    $ok = ($width -gt 0 -and $height -gt 0 -and -not $isBlank -and -not $crashDetected)
    if (-not $ok) {
        $reasons = New-Object System.Collections.Generic.List[string]
        if ($width -le 0 -or $height -le 0) { $reasons.Add("invalid dimensions ${width}x${height}") }
        if ($isBlank) { $reasons.Add("captured image appears blank ($distinctColors color)") }
        if ($crashDetected) { $reasons.Add("new crash log written under $crashDir") }
        $errMsg = $reasons -join '; '
    }
} catch {
    $errMsg = $_.Exception.Message
    $ok = $false
}

Emit-Result
