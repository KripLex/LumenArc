#Requires -Version 7
param([switch]$Offline)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot/../..").Path
$oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location $root
try {
    $homeDir = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
    $homeDir = [IO.Path]::GetFullPath($homeDir, $root)
    $target = [IO.Path]::GetFullPath($target, $root)
    # rustc applies the last matching prefix first. Keep each flag intact
    # even for build directories containing spaces.
    $flags = @()
    if ($oldFlags) { $flags += $oldFlags.Split([char]31) }
    elseif ($env:RUSTFLAGS) { $flags += @($env:RUSTFLAGS -split '\s+' | Where-Object { $_ }) }
    foreach ($pair in @(@($root,'/lumenarc'),@($homeDir,'/cargo'),@($target,'/build'))) {
        foreach ($path in @($pair[0], $pair[0].Replace('\','/')) | Select-Object -Unique) {
            $flags += "--remap-path-prefix=$path=$($pair[1])"
        }
    }
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    $options = @('build','--release','--locked','--bin','lumenarc')
    if ($Offline) { $options += '--offline' }
    & cargo @options
    if ($LASTEXITCODE) { throw 'Release build failed' }
    $exe = Join-Path $target 'release/lumenarc.exe'
    & "$PSScriptRoot/branding-test.ps1" -Exe $exe
    & "$PSScriptRoot/privacy-test.ps1" -Binary $exe
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
    Pop-Location
}
