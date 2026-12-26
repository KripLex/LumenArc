#Requires -Version 7.4
# Build an unsigned per-user installer. Never pick an arbitrary prior release EXE.
[CmdletBinding(DefaultParameterSetName='Build')]
param(
    [Parameter(ParameterSetName='Build')][switch]$Offline,
    [Parameter(Mandatory,ParameterSetName='Verified')][string]$Binary,
    [Parameter(Mandatory,ParameterSetName='Verified')][ValidatePattern('^[a-fA-F0-9]{64}$')][string]$Sha256,
    [string]$Compiler,
    [string]$Icon,
    [string]$OutputDirectory
)
$ErrorActionPreference='Stop'
$root=(Resolve-Path "$PSScriptRoot/../..").Path
$tip=git -C $root rev-parse --verify HEAD
if($LASTEXITCODE){throw 'Build from a Git checkout'}
. "$PSScriptRoot/build-record.ps1"
if(!(Test-LumenBuildInputs $root $tip -AdditionalPaths @('LICENSE','NOTICE'))){
    throw 'Commit application inputs, including the embedded adapter guide, LICENSE and NOTICE, before packaging'
}
if (!$Compiler) {
    $Compiler=@("$root/target/inno-tools/compiler/ISCC.exe",
        "$env:LOCALAPPDATA/Programs/Inno Setup 7/ISCC.exe",
        "$env:ProgramFiles/Inno Setup 7/ISCC.exe",
        (Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source) |
        Where-Object {$_ -and (Test-Path -LiteralPath $_ -PathType Leaf)} | Select-Object -First 1
}
if (!$Compiler) {throw 'Install Inno Setup 7 or pass -Compiler with the path to ISCC.exe'}
$Compiler=(Resolve-Path -LiteralPath $Compiler).Path
$compilerVersion=& $Compiler --version
if ($LASTEXITCODE -or "$compilerVersion" -notmatch '^7\.') {throw 'Expected Inno Setup 7'}
$manifest=Get-Content -LiteralPath "$root/Cargo.toml" -Raw
if($manifest -notmatch '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"'){throw 'Expected a three-part release version'}
$version=$Matches[1]
$target=if ($env:CARGO_TARGET_DIR) {[IO.Path]::GetFullPath($env:CARGO_TARGET_DIR,$root)} else {"$root/target"}
if (!$Binary) {
    & "$PSScriptRoot/build.ps1" -Offline:$Offline
    $Binary="$target/release/lumenarc.exe"
}
$record=Assert-LumenBuildRecord $root $Binary $tip
if($Sha256 -and $Sha256 -ne $record.application){throw 'Unexpected application hash'}
if (!$Icon) {
    $Icon="$root/dist/LumenArc.ico"
    if (!(Test-Path -LiteralPath $Icon)) {
        $Icon=(Get-ChildItem -Path "$target/release/LumenArc.ico","$target/release/build/lumenarc*/**/out/LumenArc.ico","$target/release/build/lumenarc*/out/LumenArc.ico" -File -ErrorAction SilentlyContinue |
            Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
    }
}
if (!$Icon) {throw 'Provide the matching build.rs icon with -Icon'}
if (!$OutputDirectory) {$OutputDirectory="$root/target/installer-$version-$([guid]::NewGuid())"}
$out=(New-Item -ItemType Directory -Path $OutputDirectory).FullName
$stage=(New-Item -ItemType Directory -Path "$out/stage").FullName
$exe="$stage/LumenArc.exe"
Copy-Item -LiteralPath $Binary -Destination $exe
Assert-LumenApplication $exe $record.application
if((Get-Item $exe).VersionInfo.ProductVersion -ne $version){throw 'Unexpected application version'}
Copy-Item -LiteralPath $Icon -Destination "$stage/LumenArc.ico"
& "$PSScriptRoot/branding-test.ps1" -Exe $exe -Icon "$stage/LumenArc.ico"
& "$PSScriptRoot/privacy-test.ps1" -Binary $exe
Copy-Item -LiteralPath "$root/LICENSE","$root/NOTICE","$root/vendor/gpui-kit-assets/LICENSE-LUCIDE","$PSScriptRoot/LumenArc.iss" -Destination $stage
$source="$stage/LumenArc-source.zip"
git -C $root -c core.autocrlf=false archive --format=zip -9 "--output=$source" $tip -- . ':(exclude)dist'
if($LASTEXITCODE){throw 'Cannot archive the application sources'}
# Include the exact packaging scripts used for this build, including local revisions.
$zip=[IO.Compression.ZipFile]::Open($source,'Update')
try {
    Assert-LumenArchiveEntry $zip $LumenAdapterGuide $record.guide
    foreach ($entry in 'scripts/release/LumenArc.iss','scripts/release/installer.ps1','scripts/tests/installer-test.ps1') {
        $old=$zip.GetEntry($entry)
        if($old){$old.Delete()}
        $null=[IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip,"$root/$entry",$entry)
    }
} finally {$zip.Dispose()}
& "$PSScriptRoot/privacy-test.ps1" -Archive $source
$applicationStream=[IO.File]::OpenRead($exe)
try {
    Assert-LumenApplication $exe $record.application
    & $Compiler --no-signing --no-ide-signtools --quiet-progress "--define=AppVersion=$version" "--output-dir=$out" "$stage/LumenArc.iss"
    if($LASTEXITCODE){throw 'Inno Setup compilation failed'}
} finally { $applicationStream.Dispose() }
$name="LumenArc-$version-Setup-x64.exe"
$setup=Join-Path $out $name
& "$PSScriptRoot/privacy-test.ps1" -Binary $setup
if ((Get-AuthenticodeSignature -LiteralPath $setup).Status -ne 'NotSigned'){throw 'Unexpected installer signature status'}
$hash=(Get-FileHash -LiteralPath $setup).Hash
Assert-LumenApplication $exe $record.application
@("$($record.application)  LumenArc.exe","$hash  $name") | Set-Content -LiteralPath "$out/SHA256SUMS.txt" -Encoding utf8NoBOM
[ordered]@{commit=$tip;version=$version;compiler=$compilerVersion;application=$record.application;installer=$hash;source=(Get-FileHash $source).Hash; signed=$false} |
    ConvertTo-Json | Set-Content -LiteralPath "$out/build.json" -Encoding utf8NoBOM
"PASS unsigned installer $setup"
