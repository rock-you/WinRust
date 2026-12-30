# What the installer code of one plugin (or `all`) mentions: registry keys, services, tasks, processes, paths.
# Read only, nothing is executed. A search of the source, not a simulation: read the file before relying on it.
#   install-touches.ps1 topbar
#   install-touches.ps1 rust-capture -Json
#   install-touches.ps1 all -Json
param(
    [Parameter(Mandatory)][ValidateSet(
        'all',
        'explorer', 'search', 'session', 'taskmgr', 'tools', 'topbar', 'trial',
        'rust-explorer', 'rust-explorer-app', 'rust-search', 'rtaskmgr-win32', 'rust-capture',
        'rust-settings', 'rust-shortcuts', 'wiztree', 'photoview', 'wintools', 'debloat', 'purge', 'oxid-settings', 'rs-butler'
    )][string]$Name,
    [switch]$Json
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot

$aliases = @{
    'rust-explorer'     = 'explorer'
    'rust-explorer-app' = 'explorer'
    'rust-search'       = 'search'
    'rtaskmgr-win32'    = 'taskmgr'
    'rust-capture'      = 'topbar'
    'oxid-settings'     = 'topbar'
    'rust-settings'     = 'tools'
    'rust-shortcuts'    = 'tools'
    'wiztree'           = 'tools'
    'photoview'         = 'tools'
    'wintools'          = 'tools'
    'debloat'           = 'tools'
    'purge'             = 'tools'
    'rs-butler'         = 'butler'
}

$resolved = if ($aliases.ContainsKey($Name)) { $aliases[$Name] } else { $Name }

if ($resolved -eq 'all') {
    $files = @(Get-ChildItem "$root\src\install" -Recurse -Filter '*.rs' -File | Sort-Object FullName | ForEach-Object FullName)
} else {
    $primary = "$root\src\install\$resolved.rs"
    $files = @()
    if (Test-Path $primary) { $files += $primary }
    $subDir = "$root\src\install\$resolved"
    if (Test-Path $subDir) {
        $files += @(Get-ChildItem $subDir -Recurse -Filter '*.rs' -File | Sort-Object FullName | ForEach-Object FullName)
    }
}

$kinds = [ordered]@{
    'Registry'            = 'HK(LM|CU|CR|U)\\|"reg"|reg_(set|add|delete|dword|str)|reg::'
    'Services'            = '"sc"|svc::|service'
    'Scheduled tasks'     = 'Task \{|task::|schtasks'
    'Processes'           = 'taskkill|Command::new|\brun\("'
    'Files and shortcuts' = 'shortcut\(|start_lnk|fs::(copy|write|remove|rename|create)|\bput\('
}

$relFiles = @($files | ForEach-Object { $_.Substring($root.Length + 1).Replace('\', '/') })
$touches = [ordered]@{}
$totalHits = 0

foreach ($k in $kinds.Keys) {
    $hits = @()
    if ($files.Count -gt 0) {
        $hits = @(Select-String -Path $files -Pattern $kinds[$k] | Where-Object { $_.Line -notmatch '^\s*//' } | ForEach-Object {
            [ordered]@{
                file = $_.Path.Substring($root.Length + 1).Replace('\', '/')
                line = $_.LineNumber
                text = $_.Line.Trim()
            }
        })
    }
    $touches[$k] = $hits
    $totalHits += $hits.Count
}

if ($Json) {
    [ordered]@{
        name       = $Name
        resolved   = $resolved
        files      = $relFiles
        touches    = $touches
        total_hits = $totalHits
    } | ConvertTo-Json -Depth 6
} else {
    foreach ($k in $kinds.Keys) {
        "== $k"
        foreach ($h in $touches[$k]) {
            '  {0}:{1}  {2}' -f (Split-Path $h.file -Leaf), $h.line, $h.text
        }
    }
}
