# Mechanical guardrails for WinRust agent-readiness.
#   powershell -ExecutionPolicy Bypass -File scripts\agent-lint.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\agent-lint.ps1 -Json
param([switch]$Json)
$ErrorActionPreference = 'Stop'

$root = (Resolve-Path (Split-Path $PSScriptRoot)).Path
$checks = New-Object System.Collections.Generic.List[object]
$warnings = New-Object System.Collections.Generic.List[string]

function Add-Check {
    param(
        [string]$Name,
        [bool]$Ok,
        [string]$Message,
        [string[]]$Details = @()
    )
    $checks.Add([ordered]@{
        name    = $Name
        ok      = $Ok
        message = $Message
        details = @($Details)
    })
}

function Get-RelPath {
    param([string]$FullPath)
    return $FullPath.Substring($root.Length + 1).Replace('\', '/')
}

function Get-LineCount {
    param([string]$Path)
    return [System.IO.File]::ReadAllLines($Path).Length
}

function Is-IgnoredDir {
    param([string]$FullPath)
    return ($FullPath -match '[\\/](target|\.git|\.zcode|node_modules)[\\/]')
}

$cargoTomlPath = Join-Path $root 'Cargo.toml'
$cargoToml = Get-Content -Path $cargoTomlPath -Raw -Encoding UTF8

# 1. src-tests-registered
$srcTestMissing = New-Object System.Collections.Generic.List[string]
$registeredTests = New-Object System.Collections.Generic.HashSet[string]([System.StringComparer]::OrdinalIgnoreCase)
foreach ($m in [regex]::Matches($cargoToml, '(?s)\[\[test\]\](.*?)(?=\r?\n\[|\z)')) {
    $pm = [regex]::Match($m.Groups[1].Value, '(?m)^\s*path\s*=\s*"([^"]+)"')
    if ($pm.Success) {
        [void]$registeredTests.Add($pm.Groups[1].Value.Replace('\', '/'))
    }
}
# Upstream also registers a src/ file's tests indirectly: a registered test file pulls it in with `#[path = "..."] mod`
# (tests/update_swap.rs -> src/update/swap.rs). Honor those references too.
foreach ($tp in @($registeredTests)) {
    $tf = Join-Path $root ($tp.Replace('/', '\'))
    if (Test-Path -LiteralPath $tf) {
        $tc = [System.IO.File]::ReadAllText($tf)
        foreach ($pm in [regex]::Matches($tc, '#\[path\s*=\s*"([^"]+)"\]')) {
            $resolved = [System.IO.Path]::GetFullPath((Join-Path (Split-Path $tf -Parent) $pm.Groups[1].Value.Replace('/', '\')))
            [void]$registeredTests.Add((Get-RelPath $resolved))
        }
    }
}
$srcFiles = Get-ChildItem -Path (Join-Path $root 'src') -Recurse -Filter '*.rs' -File
foreach ($f in $srcFiles) {
    $content = [System.IO.File]::ReadAllText($f.FullName)
    if ($content -match '#\[cfg\(test\)\]') {
        $rel = Get-RelPath $f.FullName
        if (-not $registeredTests.Contains($rel)) {
            $srcTestMissing.Add($rel)
        }
    }
}
Add-Check -Name 'src-tests-registered' `
    -Ok ($srcTestMissing.Count -eq 0) `
    -Message $(if ($srcTestMissing.Count -eq 0) { 'all src/ files with #[cfg(test)] are registered in Cargo.toml [[test]]' } else { "$($srcTestMissing.Count) src/ test file(s) missing from Cargo.toml [[test]]" }) `
    -Details $srcTestMissing.ToArray()

# 2. payload-targets-sync
$payloadPath = Join-Path $root 'payload.txt'
$updateModPath = Join-Path $root 'src\update\release_targets.rs' # `targets()` moved here when upstream split `update/` (v0.8.9)
$updateMod = Get-Content -Path $updateModPath -Raw -Encoding UTF8
$fnMatch = [regex]::Match($updateMod, '(?s)fn targets\b.*?\{(.*?)\n\}')
$targetExes = New-Object System.Collections.Generic.HashSet[string]([System.StringComparer]::OrdinalIgnoreCase)
if ($fnMatch.Success) {
    foreach ($lm in [regex]::Matches($fnMatch.Groups[1].Value, '"([^"]+\.exe)"')) {
        [void]$targetExes.Add($lm.Groups[1].Value)
    }
}
$missingTargets = New-Object System.Collections.Generic.List[string]
foreach ($line in (Get-Content -Path $payloadPath -Encoding UTF8)) {
    if ($line -match '^\s*(#|$)') { continue }
    $name = ($line -split '=', 2)[0].Trim()
    if ($name -and -not $targetExes.Contains($name)) {
        $missingTargets.Add($name)
    }
}
Add-Check -Name 'payload-targets-sync' `
    -Ok ($missingTargets.Count -eq 0) `
    -Message $(if ($missingTargets.Count -eq 0) { 'all payload.txt entries are mapped in src/update/release_targets.rs targets()' } else { "$($missingTargets.Count) payload.txt exe(s) missing from src/update/release_targets.rs targets()" }) `
    -Details $missingTargets.ToArray()

# 3. crates-registered
$knownCrates = New-Object System.Collections.Generic.HashSet[string]([System.StringComparer]::OrdinalIgnoreCase)
foreach ($blockName in @('members', 'exclude')) {
    $bm = [regex]::Match($cargoToml, "(?s)(?m)^$blockName\s*=\s*\[(.*?)\]")
    if ($bm.Success) {
        foreach ($sm in [regex]::Matches($bm.Groups[1].Value, '"([^"]+)"')) {
            [void]$knownCrates.Add($sm.Groups[1].Value.Replace('\', '/').TrimEnd('/'))
        }
    }
}
$unregisteredCrates = New-Object System.Collections.Generic.List[string]
$pluginManifests = Get-ChildItem -Path (Join-Path $root 'plugins') -Directory | ForEach-Object {
    $m = Join-Path $_.FullName 'Cargo.toml'
    if (Test-Path $m) { $_ }
}
foreach ($dir in $pluginManifests) {
    $rel = Get-RelPath $dir.FullName
    if (-not $knownCrates.Contains($rel)) {
        $unregisteredCrates.Add($rel)
    }
}
Add-Check -Name 'crates-registered' `
    -Ok ($unregisteredCrates.Count -eq 0) `
    -Message $(if ($unregisteredCrates.Count -eq 0) { 'all plugins/* crates are listed in Cargo.toml members or exclude' } else { "$($unregisteredCrates.Count) plugins/* crate(s) not listed in Cargo.toml members or exclude" }) `
    -Details $unregisteredCrates.ToArray()

# 4. agents-md-coverage
$missingAgents = New-Object System.Collections.Generic.List[string]
foreach ($req in @('AGENTS.md', 'common/AGENTS.md', 'src/install/AGENTS.md', 'ReShell/AGENTS.md', 'vendor/rust-glass/AGENTS.md')) {
    if (-not (Test-Path (Join-Path $root $req))) {
        $missingAgents.Add($req)
    }
}
# Single-purpose small utilities stay optional unless they grow substantially.
$optionalPlugins = New-Object System.Collections.Generic.HashSet[string]([System.StringComparer]::OrdinalIgnoreCase)
foreach ($opt in @('debloat', 'purge', 'rs-du', 'rs-wallpaper')) { [void]$optionalPlugins.Add($opt) }
foreach ($dir in $pluginManifests) {
    if ($optionalPlugins.Contains($dir.Name)) { continue }
    $srcDir = Join-Path $dir.FullName 'src'
    $rsFiles = if (Test-Path $srcDir) {
        @(Get-ChildItem -Path $srcDir -Recurse -Filter '*.rs' -File)
    } else {
        @(Get-ChildItem -Path $dir.FullName -Recurse -Filter '*.rs' -File | Where-Object { -not (Is-IgnoredDir $_.FullName) })
    }
    $totalLines = 0
    foreach ($rf in $rsFiles) { $totalLines += Get-LineCount $rf.FullName }
    if ($rsFiles.Count -ge 2 -or $totalLines -gt 400) {
        $agentsPath = Join-Path $dir.FullName 'AGENTS.md'
        if (-not (Test-Path $agentsPath)) {
            $missingAgents.Add((Get-RelPath $agentsPath))
        }
    }
}
Add-Check -Name 'agents-md-coverage' `
    -Ok ($missingAgents.Count -eq 0) `
    -Message $(if ($missingAgents.Count -eq 0) { 'all required crates and folders have AGENTS.md' } else { "$($missingAgents.Count) required AGENTS.md file(s) missing" }) `
    -Details $missingAgents.ToArray()

# 5. agents-doc-links
$docFiles = New-Object System.Collections.Generic.List[System.IO.FileInfo]
foreach ($top in @('AGENTS.md', 'CLAUDE.md')) {
    $p = Join-Path $root $top
    if (Test-Path $p) { $docFiles.Add((Get-Item $p)) }
}
$docsAgentsDir = Join-Path $root 'docs\agents'
if (Test-Path $docsAgentsDir) {
    foreach ($df in (Get-ChildItem -Path $docsAgentsDir -Filter '*.md' -File)) { $docFiles.Add($df) }
}
foreach ($af in (Get-ChildItem -Path $root -Recurse -Filter 'AGENTS.md' -File)) {
    if (Is-IgnoredDir $af.FullName) { continue }
    if ($af.FullName -ieq (Join-Path $root 'AGENTS.md')) { continue }
    $docFiles.Add($af)
}

$repoPrefixRegex = '^(scripts|docs|src|common|plugins|ReShell|vendor|tools|tests|mods)(/|$)'
$repoRootFileRegex = '^(payload\.txt|Cargo\.toml|rustfmt\.toml|update-key\.pub|AGENTS\.md|CLAUDE\.md|README(\.[A-Za-z-]+)?\.md|ROADMAP(\.[A-Za-z-]+)?\.md)$'
$brokenLinks = New-Object System.Collections.Generic.List[string]

function Should-SkipRef {
    param([string]$Ref)
    if ([string]::IsNullOrWhiteSpace($Ref)) { return $true }
    if ($Ref -match '^(https?|mailto|file):') { return $true }
    if ($Ref -match '[*<>|{}]') { return $true }
    if ($Ref -match '^%' -or $Ref -match '^[A-Za-z]:[\\/]' -or $Ref -match '^HK(LM|CU|CR|U|CC)\\') { return $true }
    if ($Ref -match '^target([\\/]|$)') { return $true }
    return $false
}

function Test-RefExists {
    param(
        [string]$RawRef,
        [string]$DocDir,
        [bool]$AllowCrateSrcRelative
    )
    $clean = ($RawRef -split '#', 2)[0].Trim()
    # The fork's docs anchor code with `path/to/file.rs:123`; the line number is not part of the path.
    $clean = ($clean -replace ':\d+$', '').Trim()
    if (Should-SkipRef $clean) { return $true }
    $norm = $clean.Replace('\', '/').TrimEnd('/')
    if (-not $norm) { return $true }

    # Relative to doc directory (handles sub-crate `src/lib.rs`, `src/bin/foo.rs`, etc.)
    if (Test-Path (Join-Path $DocDir $norm.Replace('/', '\'))) { return $true }
    # Repo-relative explicit paths
    if ($norm -match $repoPrefixRegex -or $norm -match $repoRootFileRegex) {
        if (Test-Path (Join-Path $root $norm.Replace('/', '\'))) { return $true }
    }
    # Sub-crate AGENTS.md table rows referencing files under src/
    if ($AllowCrateSrcRelative) {
        $srcCandidate = Join-Path (Join-Path $DocDir 'src') $norm.Replace('/', '\')
        if (Test-Path $srcCandidate) { return $true }
    }
    return $false
}

foreach ($doc in $docFiles) {
    $docRel = Get-RelPath $doc.FullName
    $docDir = $doc.DirectoryName
    $inSrcTable = $false
    $isSubCrateDoc = ($docDir -ine $root -and $docDir -ine $docsAgentsDir -and $doc.Name -ieq 'AGENTS.md')
    $lines = Get-Content -Path $doc.FullName -Encoding UTF8
    for ($i = 0; $i -lt $lines.Count; $i++) {
        $line = $lines[$i]
        $lineNo = $i + 1

        if ($isSubCrateDoc -and $line -match '^\|\s*File(?:\s+under\s+`src/`)?') {
            $inSrcTable = $true
            continue
        }
        if ($inSrcTable -and $line -notmatch '^\|') {
            $inSrcTable = $false
        }

        # Markdown links: [text](target)
        foreach ($lm in [regex]::Matches($line, '\[[^\]]+\]\(([^)\s]+)\)')) {
            $target = $lm.Groups[1].Value
            if (Should-SkipRef $target) { continue }
            $targetNoHash = ($target -split '#', 2)[0]
            if (-not $targetNoHash) { continue }
            $exists = (Test-Path (Join-Path $docDir $targetNoHash.Replace('/', '\'))) -or
                      (Test-Path (Join-Path $root $targetNoHash.Replace('/', '\')))
            if (-not $exists) {
                $brokenLinks.Add("${docRel}:${lineNo} -> $target")
            }
        }

        # Backticked repo-relative paths
        foreach ($bm in [regex]::Matches($line, '`([^`]+)`')) {
            $tok = $bm.Groups[1].Value.Trim()
            # Skip shell commands or flags with spaces
            if ($tok -match '\s') { continue }
            if (Should-SkipRef $tok) { continue }
            if ($tok -match $repoPrefixRegex -or $tok -match $repoRootFileRegex) {
                if (-not (Test-RefExists -RawRef $tok -DocDir $docDir -AllowCrateSrcRelative $false)) {
                    $brokenLinks.Add("${docRel}:${lineNo} -> $tok")
                }
            }
        }

        # Sub-crate AGENTS.md file-table first column (`foo.rs`, `foo/bar.rs`, `foo.rs`, `bar.rs`)
        if ($inSrcTable -and $line -match '^\|([^|]+)\|') {
            $firstCol = $Matches[1]
            foreach ($fm in [regex]::Matches($firstCol, '`([A-Za-z0-9_./-]+\.rs)`')) {
                $tok = $fm.Groups[1].Value
                if (-not (Test-RefExists -RawRef $tok -DocDir $docDir -AllowCrateSrcRelative $true)) {
                    $brokenLinks.Add("${docRel}:${lineNo} -> $tok")
                }
            }
        }
    }
}
Add-Check -Name 'agents-doc-links' `
    -Ok ($brokenLinks.Count -eq 0) `
    -Message $(if ($brokenLinks.Count -eq 0) { "all checked links in $($docFiles.Count) agent doc(s) resolve" } else { "$($brokenLinks.Count) broken path reference(s) in agent docs" }) `
    -Details $brokenLinks.ToArray()

# 6. monolith-size-guard
$baselinePath = Join-Path $PSScriptRoot 'agent-lint-baseline.json'
$baseline = @{}
if (Test-Path $baselinePath) {
    $parsed = Get-Content -Path $baselinePath -Raw -Encoding UTF8 | ConvertFrom-Json
    foreach ($prop in $parsed.PSObject.Properties) {
        $baseline[$prop.Name.Replace('\', '/')] = [int]$prop.Value
    }
}
$sizeFailures = New-Object System.Collections.Generic.List[string]
$seenBaselined = New-Object System.Collections.Generic.HashSet[string]([System.StringComparer]::OrdinalIgnoreCase)
$allRs = Get-ChildItem -Path $root -Recurse -Filter '*.rs' -File | Where-Object { -not (Is-IgnoredDir $_.FullName) }
foreach ($rf in $allRs) {
    $rel = Get-RelPath $rf.FullName
    $count = Get-LineCount $rf.FullName
    if ($baseline.ContainsKey($rel)) {
        [void]$seenBaselined.Add($rel)
        $base = $baseline[$rel]
        if ($count -gt ($base + 50)) {
            $sizeFailures.Add("$rel grew to $count lines (baseline $base, max $($base + 50))")
        } elseif ($count -lt 950) {
            $warnings.Add("baseline shrink: $rel is now $count lines (baseline $base)")
        }
    } elseif ($count -gt 1000) {
        $sizeFailures.Add("$rel is $count lines (new file over 1000-line limit)")
    }
}
foreach ($key in $baseline.Keys) {
    if (-not $seenBaselined.Contains($key)) {
        $warnings.Add("baseline entry no longer exists: $key")
    }
}
Add-Check -Name 'monolith-size-guard' `
    -Ok ($sizeFailures.Count -eq 0) `
    -Message $(if ($sizeFailures.Count -eq 0) { "no new >1000-line .rs files and no baselined file grew >50 lines ($($baseline.Count) baselined)" } else { "$($sizeFailures.Count) file(s) violated monolith size guard" }) `
    -Details $sizeFailures.ToArray()

# 7. msrv-let-chains-advisory (warning-only)
$letChainHits = New-Object System.Collections.Generic.List[string]
foreach ($rf in $allRs) {
    $rel = Get-RelPath $rf.FullName
    if ($rel.StartsWith('vendor/rust-glass/')) { continue }
    $lines = [System.IO.File]::ReadAllLines($rf.FullName)
    for ($i = 0; $i -lt $lines.Count; $i++) {
        $ln = $lines[$i]
        if ($ln -match '^\s*//') { continue }
        if ($ln -match '\b(if|while)\s+let\b.*&&\s*let\b') {
            $letChainHits.Add("${rel}:$($i + 1)")
        }
    }
}
if ($letChainHits.Count -gt 0) {
    $warnings.Add("msrv-let-chains-advisory: $($letChainHits.Count) let-chain(s) outside vendor/rust-glass ($($letChainHits -join ', '))")
}
Add-Check -Name 'msrv-let-chains-advisory' `
    -Ok $true `
    -Message $(if ($letChainHits.Count -eq 0) { 'no let-chains found outside vendor/rust-glass' } else { "$($letChainHits.Count) advisory let-chain(s) outside vendor/rust-glass (warning only)" }) `
    -Details $letChainHits.ToArray()

$allOk = $true
foreach ($c in $checks) {
    if (-not $c.ok) { $allOk = $false }
}

if ($Json) {
    $out = [ordered]@{
        ok       = $allOk
        checks   = @($checks.ToArray())
        warnings = @($warnings.ToArray())
    }
    $out | ConvertTo-Json -Depth 6
} else {
    foreach ($c in $checks) {
        $tag = if ($c.ok) { 'PASS' } else { 'FAIL' }
        $color = if ($c.ok) { 'Green' } else { 'Red' }
        Write-Host "[$tag] $($c.name): $($c.message)" -ForegroundColor $color
        if (-not $c.ok) {
            foreach ($d in $c.details) {
                Write-Host "       $d" -ForegroundColor Red
            }
        }
    }
    foreach ($w in $warnings) {
        Write-Host "[WARN] $w" -ForegroundColor Yellow
    }
    if ($allOk) {
        Write-Host 'agent-lint: OK' -ForegroundColor Green
    } else {
        Write-Host 'agent-lint: FAILED' -ForegroundColor Red
    }
}

if (-not $allOk) { exit 1 }
exit 0
