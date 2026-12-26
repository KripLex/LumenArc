#Requires -Version 7.4
# Called only from build-record.ps1. Use the real release entry points and Git
# archives, with a minimal Rust executable and stand-ins for branding and ISCC.
param([Parameter(Mandatory)][string]$Fixture)
$ErrorActionPreference='Stop'
$testRoot=[IO.Path]::GetFullPath("$PSScriptRoot/../../target")
if ([IO.Path]::GetRelativePath($testRoot,(Resolve-Path -LiteralPath $Fixture).Path) -notmatch '^build-record-[a-f0-9-]{36}$' -or
    $env:CARGO_TARGET_DIR -ne "$Fixture/target") {throw 'Expected isolated build-record fixture'}
$release="$Fixture/scripts/release"
$null=New-Item -ItemType Directory -Path $release,"$Fixture/scripts/tests","$Fixture/dist"
foreach($name in 'build','build-record','installer','package','portable-links','document-source','privacy-test'){
    Copy-Item -LiteralPath "$PSScriptRoot/../release/$name.ps1" -Destination $release
}
foreach($name in 'dist/LumenArc.ico','dist/LumenArc.png','scripts/release/LumenArc.iss','scripts/tests/installer-test.ps1'){
    [IO.File]::WriteAllText("$Fixture/$name",'fixture')
}
$fixtureGuide='docs/adapters/适配器开发指南.txt'
$fixtureExe="$Fixture/target/release/lumenarc.exe"
$compiler="$Fixture/compiler.ps1"
@'
if ($args[0] -eq '--version') { '7.1.1'; return }
$dest=($args | Where-Object {$_ -like '--output-dir=*'}).Substring(13)
Copy-Item -LiteralPath "$dest/stage/LumenArc.exe" -Destination "$dest/LumenArc-1.2.3-Setup-x64.exe"
'@ | Set-Content -LiteralPath $compiler
@'
param($Exe,$Icon)
'@ | Set-Content -LiteralPath "$release/branding-test.ps1"

# The fixture has no Windows version resource. Simulate only its version lookup.
# Neither the dummy application nor the dummy installer is executed.
function Get-Item {
    param($Path)
    if ([IO.Path]::GetFileName($Path) -ieq 'lumenarc.exe') {
        return [pscustomobject]@{VersionInfo=@{ProductVersion='1.2.3'}}
    }
    Microsoft.PowerShell.Management\Get-Item -Path $Path
}
function cargo {
    $live="$Fixture/$fixtureGuide"
    $saved=[IO.File]::ReadAllBytes($live)
    try {
        [IO.File]::AppendAllText($live,'transient edit')
        $snapshot=Join-Path $PWD $fixtureGuide
        if ($PWD.Path -eq $Fixture -or (Get-FileHash $snapshot).Hash -ne $expectedGuide) {
            throw 'Build consumed live worktree changes'
        }
        & cargo.exe @args
        if ($LASTEXITCODE) { throw 'Fixture Cargo build failed' }
    } finally { [IO.File]::WriteAllBytes($live,$saved) }
}
$expectedGuide=(Get-FileHash "$Fixture/$fixtureGuide").Hash
& "$release/build.ps1" -Offline
$fixtureHash=(Get-FileHash $fixtureExe).Hash
$embedded=[Text.Encoding]::UTF8.GetString([IO.File]::ReadAllBytes($fixtureExe))
if(!$embedded.Contains([IO.File]::ReadAllText("$Fixture/$fixtureGuide")) -or $embedded.Contains('transient edit')){
    throw 'Embedded text did not match the committed guide'
}
$sample="$Fixture/original.exe"
Copy-Item -LiteralPath $fixtureExe -Destination $sample
& "$release/installer.ps1" -Binary $fixtureExe -Sha256 $fixtureHash -Compiler $compiler -OutputDirectory "$Fixture/setup"
& "$release/package.ps1" -InstallerDirectory "$Fixture/setup" -OutputDirectory "$Fixture/portable"
foreach($path in 'setup/stage/LumenArc-source.zip','portable/LumenArc-1.2.3-source.zip','portable/LumenArc-1.2.3-windows-x64.zip'){
    $zip=[IO.Compression.ZipFile]::OpenRead("$Fixture/$path")
    try {
        Assert-LumenArchiveEntry $zip $fixtureGuide $expectedGuide
        if($path.EndsWith('windows-x64.zip')){ Assert-LumenArchiveEntry $zip 'LumenArc.exe' $fixtureHash }
    } finally { $zip.Dispose() }
}
'PASS isolated build, installer and portable archive contents'
$zip=[IO.Compression.ZipFile]::OpenRead("$Fixture/portable/LumenArc-1.2.3-windows-x64.zip")
try {
    Assert-Rejected 'wrong archived EXE digest' 'Archive content mismatch' {
        Assert-LumenArchiveEntry $zip 'LumenArc.exe' $expectedGuide
    }
    Assert-Rejected 'wrong archived guide digest' 'Archive content mismatch' {
        Assert-LumenArchiveEntry $zip $fixtureGuide $fixtureHash
    }
} finally { $zip.Dispose() }

# Replace the EXE immediately after the record validator reads its hash.
# A second hash of the source file would silently accept the replacement.
function Get-FileHash {
    [CmdletBinding()]
    param([Alias('Path')]$LiteralPath)
    $result=Microsoft.PowerShell.Utility\Get-FileHash -LiteralPath $LiteralPath
    if ((Get-PSCallStack)[1].Command -eq 'Assert-LumenBuildRecord' -and $LiteralPath -like '*.exe') {
        [IO.File]::AppendAllText($LiteralPath,'replaced')
    }
    $result
}
Assert-Rejected 'portable EXE replaced after validation' 'Application changed' {
    & "$release/package.ps1" -OutputDirectory "$Fixture/bad-portable"
}
Copy-Item -LiteralPath $sample -Destination $fixtureExe -Force
Assert-Rejected 'installer EXE replaced after validation' 'Application changed' {
    & "$release/installer.ps1" -Compiler $compiler -OutputDirectory "$Fixture/bad-installer"
}
[IO.File]::AppendAllText("$Fixture/$fixtureGuide",'dirty')
Assert-Rejected 'portable with dirty guide' 'Build inputs differ' {
    & "$release/package.ps1" -OutputDirectory "$Fixture/dirty-portable"
}
Assert-Rejected 'installer with dirty guide' 'Commit application inputs' {
    & "$release/installer.ps1" -Compiler $compiler -OutputDirectory "$Fixture/dirty-installer"
}
