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
    . "$PSScriptRoot/build-record.ps1"
    $inputs=@('Cargo.toml','Cargo.lock','build.rs','rust-toolchain.toml','src','vendor')
    $tip=git rev-parse --verify HEAD 2>$null
    $clean=$false
    if(!$LASTEXITCODE -and $tip){
        $changes=git status --porcelain --untracked-files=all -- @inputs
        $clean=!$LASTEXITCODE -and !$changes
    }
    $options = @('build','--release','--locked','--bin','lumenarc')
    if ($Offline) { $options += '--offline' }
    & cargo @options
    if ($LASTEXITCODE) { throw 'Release build failed' }
    $exe = Join-Path $target 'release/lumenarc.exe'
    & "$PSScriptRoot/branding-test.ps1" -Exe $exe
    & "$PSScriptRoot/privacy-test.ps1" -Binary $exe
    if($clean){
        $changes=git status --porcelain --untracked-files=all -- @inputs
        if($LASTEXITCODE -or $changes -or (git rev-parse HEAD) -ne $tip){throw 'Inputs changed during build'}
        if((rustc -vV) -notcontains 'host: x86_64-pc-windows-msvc' -or $env:CARGO_BUILD_TARGET){throw 'Expected native Windows x64 release'}
        Write-LumenBuildRecord $root $exe $tip
    }else{Write-Warning 'Local build only. A clean Git checkout is required for a release record.'}
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
    Pop-Location
}
