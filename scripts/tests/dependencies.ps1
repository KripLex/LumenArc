#Requires -Version 7
# Catch reintroduction through optional features as well as Windows targets.
param([switch]$Offline)
$ErrorActionPreference='Stop'
Push-Location "$PSScriptRoot/../.."
try {
    $options=@('--locked')
    if($Offline){$options+='--offline'}
    $graph=cargo metadata @options --format-version 1 --filter-platform x86_64-pc-windows-msvc
    if($LASTEXITCODE){throw 'Cannot resolve the locked Windows graph'}
    $packages=($graph | ConvertFrom-Json -Depth 100 -AsHashtable).packages
    $removed='chrono','chrono-tz','instant','paste','ttf-parser',
        'rustls-pemfile','zbus_names','zvariant','zvariant_derive'
    $locked=Select-String -Path Cargo.lock -Pattern '^name = "([^"]+)"' |
        ForEach-Object { $_.Matches[0].Groups[1].Value }
    $found=@($locked | Where-Object {$_ -in $removed})
    if($found){throw "Retired dependency in Cargo.lock: $($found -join ', ')"}
    foreach($name in 'jiff','web-time','pastey','skrifa'){
        if($name -notin $packages.name){throw "Missing replacement: $name"}
    }
    'PASS Windows dependencies and complete lockfile'
} finally {Pop-Location}
