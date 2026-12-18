#Requires -Version 7
# Stage a release in a new directory, without touching any prior public files.
param([string]$Ref='HEAD',[string]$OutputDirectory,[ValidatePattern('^r[1-9][0-9]*$')][string]$Revision)
$ErrorActionPreference='Stop'
$root=(Resolve-Path "$PSScriptRoot/../..").Path
$tip=git -C $root rev-parse --verify --end-of-options "$Ref^{commit}"
if($LASTEXITCODE){throw 'Missing public source commit'}
& "$PSScriptRoot/privacy-test.ps1" -Ref $tip
$binary=Join-Path $root 'target/release/lumenarc.exe'
& "$PSScriptRoot/branding-test.ps1" -Exe $binary -Icon "$root/dist/LumenArc.ico"
& "$PSScriptRoot/privacy-test.ps1" -Binary $binary
$version=(Get-Item $binary).VersionInfo.ProductVersion
if((git -C $root show "$($tip):Cargo.toml") -notcontains ('version="'+$version+'"')){throw 'Source and binary version mismatch'}
git -C $root diff --quiet $tip -- Cargo.lock Cargo.toml build.rs rust-toolchain.toml src
if($LASTEXITCODE){throw 'Build inputs differ from public source'}
if(!$OutputDirectory){$OutputDirectory=Join-Path $root ("target/package-$version-"+[guid]::NewGuid())}
$out=(New-Item -ItemType Directory -Path $OutputDirectory).FullName
# A packaging revision changes the asset names, not the executable version.
$packageVersion=if($Revision){"$version-$Revision"}else{$version}
$source="LumenArc-$packageVersion-source.zip"
$portable="LumenArc-$packageVersion-windows-x64.zip"
git -C $root -c core.autocrlf=false archive --format=zip -9 "--output=$out/$source" $tip
if($LASTEXITCODE){throw 'Cannot archive source'}
& "$PSScriptRoot/privacy-test.ps1" -Archive "$out/$source"
$src=[IO.Compression.ZipFile]::OpenRead("$out/$source")
try {
    foreach($entry in $src.Entries){
        if(!$entry.Name -or $entry.FullName -notmatch '^(?:docs/|README\.md$|CHANGELOG\.md$|SECURITY\.md$|LICENSE$|NOTICE$|scripts/report\.ps1$)'){continue}
        $path=Join-Path $out $entry.FullName
        $null=[IO.Directory]::CreateDirectory((Split-Path $path))
        [IO.Compression.ZipFileExtensions]::ExtractToFile($entry,$path)
    }
} finally { $src.Dispose() }
Copy-Item -LiteralPath $binary -Destination "$out/LumenArc.exe"
Copy-Item -LiteralPath "$root/dist/LumenArc.ico","$root/dist/LumenArc.png" -Destination $out
$files=Get-ChildItem -LiteralPath $out -File -Recurse
$zip=[IO.Compression.ZipFile]::Open("$out/$portable",[IO.Compression.ZipArchiveMode]::Create)
try {
    foreach($file in $files) {
        $name=[IO.Path]::GetRelativePath($out,$file.FullName).Replace('\','/')
        $null=[IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip,$file.FullName,$name,[IO.Compression.CompressionLevel]::SmallestSize)
    }
} finally { $zip.Dispose() }
& "$PSScriptRoot/privacy-test.ps1" -Archive "$out/$portable"
@($portable,$source,'LumenArc.exe') | ForEach-Object {
    "$( (Get-FileHash -LiteralPath "$out/$_").Hash )  $_"
} | Set-Content -LiteralPath "$out/SHA256SUMS.txt" -Encoding utf8NoBOM
"PASS release files staged at $out"
