#Requires -Version 7.4
# Copy a repository document into dist without overwriting any existing file.
# Example: ./scripts/release/export-document.ps1 -Path docs/guide-preview.md
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Path)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath "$PSScriptRoot/../..").Path
$name = $Path.Replace('\','/')
if ($name -cnotmatch '^(README\.md|CHANGELOG\.md|SECURITY\.md|LICENSE|NOTICE|docs/.+\.(md|png|csv)|scripts/report\.ps1)\z' -or
    $name -match '(^|/)(\.{1,2}|\.git)(/|$)|[:*?"<>|\x00-\x1f]|//|[. ]/') {
    throw 'Expected a repository-relative document path'
}
if (!(Test-Path -LiteralPath "$root/.git")) { throw 'A Git checkout is required' }
. "$PSScriptRoot/../common/test-artifact.ps1"
$store = Join-Path (Split-Path -Parent $script:LumenArcArtifactStore) 'lumenarc-document-exports'
$source = Join-Path $root $name
$dest = Join-Path "$root/dist" $name

function Assert-LumenOrdinaryPath([string]$Item) {
    if ([IO.File]::GetAttributes($Item) -band [IO.FileAttributes]::ReparsePoint) {
        throw "Links are not allowed in a document export: $Item"
    }
}
$part = $root
foreach ($segment in $name.Split('/')) {
    $part = Join-Path $part $segment
    Assert-LumenOrdinaryPath $part
}
$part = $root
$parent = [IO.Path]::GetRelativePath($root, (Split-Path -Parent $dest))
foreach ($segment in $parent.Replace('\','/').Split('/')) {
    $part = Join-Path $part $segment
    $null = [IO.Directory]::CreateDirectory($part)
    Assert-LumenOrdinaryPath $part
}
$null = [IO.Directory]::CreateDirectory($store)
Assert-LumenOrdinaryPath $store
if (Test-Path -LiteralPath $dest) { throw "Destination already exists: $dest" }

# Hold the source against writers and use the same bytes for the output
# and its receipt. Do not certify a pre-existing or failed copy.
$inputFile = [IO.File]::Open($source, 'Open', 'Read', 'Read')
try {
    if ($inputFile.Length -gt 64MB) { throw 'Document exceeds the local Git size limit' }
    $bytes = [byte[]]::new($inputFile.Length)
    $inputFile.ReadExactly($bytes, 0, $bytes.Length)
    $tmp = Join-Path (Split-Path -Parent $dest) ('.' + [guid]::NewGuid() + '.tmp')
    $outputFile = [IO.File]::Open($tmp, 'CreateNew', 'Write', 'None')
    try { $outputFile.Write($bytes, 0, $bytes.Length) } finally { $outputFile.Dispose() }
    $locked = [LumenArc.TestPublication]::Open($tmp)
    try {
        $raw = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes))
        if ([Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($locked)) -ne $raw) {
            throw 'Staging file changed before publication'
        }
        [LumenArc.TestPublication]::Publish($locked, $dest)
        $hashes = @($raw)
        if ([Array]::IndexOf($bytes, [byte]0) -lt 0) {
            $text = [Text.Encoding]::Latin1.GetString($bytes)
            if ($text.Contains("`r`n")) {
                $lf = [Text.Encoding]::Latin1.GetBytes($text.Replace("`r`n", "`n"))
                $hashes += [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($lf))
            }
        }
        $key = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($name)))
        foreach ($digest in $hashes) {
            $receipt = Join-Path $store ([guid]::NewGuid().ToString() + '.tmp')
            [IO.File]::WriteAllText($receipt, "$digest`t$name")
            [IO.File]::Move($receipt, (Join-Path $store "$key-$digest"), $true)
        }
    } finally { $locked.Dispose() }
} finally { $inputFile.Dispose() }
