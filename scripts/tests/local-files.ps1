#Requires -Version 7
# Use synthetic entries only, never copy a real profile into a test archive.
$ErrorActionPreference='Stop'
$root=(Resolve-Path "$PSScriptRoot/../..").Path
$dir=New-Item -ItemType Directory -Path "$root/target/local-files-$([guid]::NewGuid())" -Force
foreach ($name in 'power-skipped-timeout-sample-2147483647.json','state.json','refresh.json','safety.json','brightness-verified.json','adapter-access.json','adapter-restriction.json','devices/sample/device.toml','official-adapters/mock/adapter.exe','updates.json','update-result.txt','.lumenarc-update-1-2/backup/LumenArc.exe','recovery.pause') {
    git -C $root check-ignore --quiet --no-index -- $name
    if ($LASTEXITCODE) {throw "Missing ignore rule for $name"}
    $file=Join-Path $dir ($name.Replace('/','-')+'.zip')
    $zip=[IO.Compression.ZipFile]::Open($file,'Create')
    try { $null=$zip.CreateEntry($name) } finally { $zip.Dispose() }
    try {
        & "$root/scripts/release/privacy-test.ps1" -Archive $file
        throw "Unexpectedly accepted $name"
    } catch {
        if ($_.Exception.Message -ne 'Unexpected archive entry') {throw}
    }
    "PASS $name excluded from both Git and portable packages"
}
