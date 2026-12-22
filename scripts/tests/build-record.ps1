#Requires -Version 7.4
$ErrorActionPreference='Stop'
$root=(Resolve-Path "$PSScriptRoot/../..").Path
. "$root/scripts/release/build-record.ps1"
$tip=git -C $root rev-parse HEAD
$dir=(New-Item -ItemType Directory "$root/target/build-record-$([guid]::NewGuid())" -Force).FullName
$file="$dir/sample.exe"
[IO.File]::WriteAllText($file,'first build')
Write-LumenBuildRecord $root $file $tip
Assert-LumenBuildRecord $root $file $tip
$original=Get-Content "$file.build.json" -Raw
foreach($case in 'inputs','lock','profile','target','application','replaced'){
    $record=$original | ConvertFrom-Json
    if($case -eq 'replaced'){[IO.File]::WriteAllText($file,'second build')}else{$record.$case='mismatch'}
    $record | ConvertTo-Json | Set-Content "$file.build.json"
    try {Assert-LumenBuildRecord $root $file $tip; throw "Accepted $case"}
    catch {if($_.Exception.Message -notlike 'Build provenance mismatch*'){throw}}
    "PASS rejected $case"
}
