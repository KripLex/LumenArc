#Requires -Version 7.4
# Exercise the real export scripts in an isolated checkout with no remote.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$root = [IO.Path]::GetFullPath("$PSScriptRoot/../..")
$repo = Join-Path $root ("target/documents-" + [guid]::NewGuid())
git init -q $repo
foreach ($dir in 'scripts/common', 'scripts/release', 'docs/sub') {
    $null = New-Item -ItemType Directory -Path "$repo/$dir" -Force
}
foreach ($script in 'common/test-artifact', 'release/export-document', 'release/document-source') {
    Copy-Item -LiteralPath "$root/scripts/$script.ps1" -Destination "$repo/scripts/$script.ps1"
}
$export = "$repo/scripts/release/export-document.ps1"
$name = 'docs/sub/示例 guide.md'
$content = "example 371`r`n"
[IO.File]::WriteAllText("$repo/$name", $content)
& $export -Path $name
if ([IO.File]::ReadAllText("$repo/dist/$name") -cne $content) { throw 'Export changed bytes' }
$store = "$repo/.git/lumenarc-document-exports"
foreach ($text in $content, $content.Replace("`r", '')) {
    $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($text)))
    $match = @(Get-ChildItem $store -File -Filter "*-$digest")
    if ($match.Count -ne 1 -or [IO.File]::ReadAllText($match[0].FullName) -cne "$digest`t$name") {
        throw 'Missing or incorrect receipt'
    }
}
'PASS export and path-bound receipts for original and LF bytes'
[IO.File]::WriteAllText("$repo/$name", 'second version')
try {
    & $export -Path $name
    throw 'Unexpected overwrite'
} catch {
    if ($_.Exception.Message -notlike 'Destination already exists*') { throw }
}
if ([IO.File]::ReadAllText("$repo/dist/$name") -cne $content -or @(Get-ChildItem $store -File).Count -ne 2) {
    throw 'Collision changed output or issued new receipt'
}
foreach ($other in 'docs/../README.md', 'docs/sub/file.exe', 'dist/docs/a.md', 'docs/sub/./guide.md') {
    try {
        & $export -Path $other
        throw 'Invalid path accepted'
    } catch {
        if ($_.Exception.Message -notlike 'Expected a repository-relative*') { throw }
    }
}
'PASS duplicate and invalid paths rejected'
git -C $repo -c core.autocrlf=false add -- $name
git -C $repo -c user.name=Fixture -c user.email=fixture@localhost -c commit.gpgsign=false commit -q -m 'Synthetic document'
$tip = git -C $repo rev-parse HEAD
. "$repo/scripts/release/document-source.ps1"
Save-LumenDocumentSources -Root $repo -Commit $tip -Directory "$repo/dist"
$record = "$repo/.git/lumenarc-packages/$tip.tsv"
if (Test-Path $record) { throw 'Certified an unrelated copy' }
Save-LumenDocumentSources -Root $repo -Commit $tip -Directory $repo
if (!(Test-Path $record)) { throw 'Did not certify exact bytes' }
'PASS package certification checks the source commit'
