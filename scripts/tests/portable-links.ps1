#Requires -Version 7
$ErrorActionPreference='Stop'
. "$PSScriptRoot/../release/portable-links.ps1"
$folder=New-Item -ItemType Directory -Path "$PSScriptRoot/../../target/link-test-$([guid]::NewGuid())" -Force
$docs=New-Item -ItemType Directory -Path "$folder/docs"
$doc="$docs/guide.md"
$local='[local](../README.md) [site](https://example.org/) [section](#name) <img src="a.png">'
Set-Content -LiteralPath $doc -Value "$local [code](../src/ui.rs#L5)" -NoNewline
Set-Content "$folder/README.md" 'readme'
Set-Content "$docs/a.png" 'placeholder'
$archive=[IO.MemoryStream]::new()
$tip='a'*40
try {
    $zip=[IO.Compression.ZipArchive]::new($archive,'Create',$true)
    foreach($path in 'README.md','docs/a.png','src/ui.rs'){$null=$zip.CreateEntry($path)}
    $zip.Dispose()
    $archive.Position=0
    $zip=[IO.Compression.ZipArchive]::new($archive,'Read')
    Update-PortableLinks $folder $zip $tip
    $expected="$local [code](https://github.com/KripLex/LumenArc/blob/$tip/src/ui.rs#L5)"
    if((Get-Content -LiteralPath $doc -Raw) -cne $expected){throw 'Wrong rewritten document'}
    foreach($bad in '../src/missing.rs','../../outside.rs','%2e%2e/%2e%2e/escape.rs'){
        Set-Content -LiteralPath $doc -Value "[invalid]($bad)"
        try {
            Update-PortableLinks $folder $zip $tip
            throw "Accepted $bad"
        } catch {
            if($_.Exception.Message -notmatch 'Missing link target|Link outside'){throw}
        }
    }
    'PASS preserved local links and anchors; rejected missing and escaping links'
} finally {
    $zip.Dispose()
    $archive.Dispose()
}
