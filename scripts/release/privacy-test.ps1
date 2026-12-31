#Requires -Version 7
# Inspect local artifacts in memory. Never print the matched personal data.
[CmdletBinding()]
param([string]$Binary, [string[]]$Archive, [string]$Ref)
$ErrorActionPreference='Stop'
$root=(Resolve-Path "$PSScriptRoot/../..").Path
$blocked='(?i)(^|/)(\.git|\.cargo-home|\.codex|\.idea|\.vs(code)?|target|dist|\.env(?!\.example$)(\..*)?|config\.toml|state\.json|activity\.json|peripherals\.json|adapter-access\.json|adapter-restriction\.json|devices|official-adapters|refresh\.json|brightness-verified\.json|safety\.json|updates\.json|update-result\.txt|\.lumenarc-update-[^/]*|recovery\.pause|peripheral-backups|power-originals\.json|power-guard\.json|power-skipped-[^/]*\.json|power-restore-\d+\.pending|before-import.*\.toml|probe\.json|config\.backup-.*|.*\.broken-\d+|LumenArc-(diagnostics|backup).*|.*\.(log|jsonl|pdb|dmp|pem|key|pfx|p12|bundle))($|/)'
function Test-LumenData([byte[]]$Bytes,[string]$Label,[bool]$IsText) {
    $text=[Text.Encoding]::UTF8.GetString($Bytes)
    foreach($value in @($root,$env:USERPROFILE,$env:COMPUTERNAME,$env:CARGO_HOME,$env:CARGO_TARGET_DIR)) {
        if (!$value -or $value.Length -lt 5) { continue }
        foreach($path in @($value,$value.Replace('\','/')) | Select-Object -Unique) {
            if ($text.Contains($path,[StringComparison]::OrdinalIgnoreCase) -or
                (!$IsText -and [Text.Encoding]::Latin1.GetString($Bytes).Contains([Text.Encoding]::Latin1.GetString([Text.Encoding]::Unicode.GetBytes($path))))) {
                throw "Local identifier detected in $Label"
            }
        }
    }
    if ($text -match '(?i)[a-z]:[\\/]+users[\\/]|/(?:home|Users)/[^/\s]+/|[\w.+-]+@(?:outlook|hotmail|gmail|qq|163)\.[a-z]+' ) {
        throw "Personal path or contact detected in $Label"
    }
}
function Test-LumenZip([IO.Stream]$Stream, [int]$Depth=0) {
    if($Depth -gt 1){ throw 'Unexpected nesting' }
    $zip=[IO.Compression.ZipArchive]::new($Stream,[IO.Compression.ZipArchiveMode]::Read,$true)
    try {
        foreach($e in $zip.Entries) {
            if ($e.FullName -match $blocked -or $e.FullName -match '(^/|\\|(^|/)\.\./)' -or $e.Length -gt 64MB) { throw 'Unexpected archive entry' }
            if (!$e.Name) {continue}
            $inputStream=$e.Open()
            $buffer=[IO.MemoryStream]::new()
            try {
                $inputStream.CopyTo($buffer)
                $buffer.Position=0
                if($e.Name -like '*.zip'){ Test-LumenZip $buffer ($Depth+1) }
                else { Test-LumenData $buffer.ToArray() $e.Name ($e.Name -notmatch '\.(exe|png|ico)$') }
            } finally { $buffer.Dispose(); $inputStream.Dispose() }
        }
    } finally { $zip.Dispose() }
}
if (!$Binary -and !$Archive -and !$Ref) { throw 'Specify -Binary, -Archive or -Ref' }
if ($Binary) {
    Test-LumenData ([IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $Binary).Path)) 'EXE' $false
    'PASS binary privacy checks'
}
foreach($item in $Archive){
    $stream=[IO.File]::OpenRead((Resolve-Path -LiteralPath $item).Path)
    try { Test-LumenZip $stream } finally { $stream.Dispose() }
    "PASS archive privacy checks: $(Split-Path -Leaf $item)"
}
if ($Ref) {
    $tip=git -C $root rev-parse --verify --end-of-options "$Ref^{commit}"
    if($LASTEXITCODE){throw 'Unknown publication commit'}
    $emails=git -C $root log --format='%ae%n%ce' $tip
    if($LASTEXITCODE -or ($emails | Where-Object {$_ -notmatch '^[^@\s]+@users\.noreply\.github\.com$'})){throw 'Non-private author or committer email'}
    $paths=git -C $root log --name-only --format= $tip
    if($LASTEXITCODE -or ($paths | Where-Object {$_ -match $blocked})){throw 'Unexpected private artifact in publication history'}
    'PASS public history email and path checks'
}
