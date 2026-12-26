#Requires -Version 7
param([switch]$Offline)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot/../..").Path
$oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
$oldHome = $env:CARGO_HOME
$oldBuildDir = $env:CARGO_BUILD_BUILD_DIR
$scratch = $null
Push-Location $root
try {
    $homeDir = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
    $homeDir = [IO.Path]::GetFullPath($homeDir, $root)
    $target = [IO.Path]::GetFullPath($target, $root)
    . "$PSScriptRoot/build-record.ps1"
    $tip=git rev-parse --verify HEAD 2>$null
    $clean=!$LASTEXITCODE -and $tip -and (Test-LumenBuildInputs $root $tip)
    $source=$root
    $output=$target
    if ($clean) {
        if((rustc -vV) -notcontains 'host: x86_64-pc-windows-msvc' -or $env:CARGO_BUILD_TARGET){throw 'Expected native Windows x64 release'}
        # Cargo never reads transient workspace edits or reuses local build artifacts.
        $null=[IO.Directory]::CreateDirectory($target)
        $scratch=(New-Item -ItemType Directory -Path (Join-Path $target ('la-'+[guid]::NewGuid().ToString('N')))).FullName
        $source=Join-Path $scratch 'src'
        $output=Join-Path $scratch 'out'
        $archive=Join-Path $scratch 'inputs.zip'
        git -C $root -c core.autocrlf=false archive --format=zip "--output=$archive" $tip -- @LumenBuildPaths
        if ($LASTEXITCODE) { throw 'Cannot export release inputs' }
        [IO.Compression.ZipFile]::ExtractToDirectory($archive,$source)
        $guideHash=(Get-FileHash -LiteralPath "$source/$LumenAdapterGuide").Hash
        $env:CARGO_HOME=$homeDir
        $env:CARGO_BUILD_BUILD_DIR=$null
    }
    # rustc applies the last matching prefix first. Keep each flag intact
    # even for build directories containing spaces.
    $flags = @()
    if ($oldFlags) { $flags += $oldFlags.Split([char]31) }
    elseif ($env:RUSTFLAGS) { $flags += @($env:RUSTFLAGS -split '\s+' | Where-Object { $_ }) }
    foreach ($pair in @(@($root,'/lumenarc'),@($homeDir,'/cargo'),@($target,'/build'),@($source,'/lumenarc'),@($output,'/build'))) {
        foreach ($path in @($pair[0], $pair[0].Replace('\','/')) | Select-Object -Unique) {
            $flags += "--remap-path-prefix=$path=$($pair[1])"
        }
    }
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    $options = @('build','--release','--locked','--bin','lumenarc')
    if ($Offline) { $options += '--offline' }
    Push-Location -LiteralPath $source
    try {
        & cargo @options --target-dir $output
        if ($LASTEXITCODE) { throw 'Release build failed' }
    } finally { Pop-Location }
    $exe = Join-Path $output 'release/lumenarc.exe'
    & "$PSScriptRoot/branding-test.ps1" -Exe $exe
    & "$PSScriptRoot/privacy-test.ps1" -Binary $exe
    if($clean){
        if((git rev-parse HEAD) -ne $tip){throw 'Inputs changed during build'}
        Write-LumenBuildRecord $root $exe $tip $guideHash
        $release=Join-Path $target 'release'
        $null=[IO.Directory]::CreateDirectory($release)
        # Keep the installer fallback icon available after removing the isolated output.
        $icon=Get-ChildItem -Path "$output/release/build/lumenarc*/**/out/LumenArc.ico","$output/release/build/lumenarc*/out/LumenArc.ico" -File -ErrorAction SilentlyContinue | Select-Object -First 1
        if($icon){Copy-Item -LiteralPath $icon.FullName -Destination "$release/LumenArc.ico" -Force}
        [IO.File]::Move($exe,"$release/lumenarc.exe",$true)
        [IO.File]::Move("$exe.build.json","$release/lumenarc.exe.build.json",$true)
    }else{Write-Warning 'Local build only. A clean Git checkout is required for a release record.'}
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
    $env:CARGO_HOME = $oldHome
    $env:CARGO_BUILD_BUILD_DIR = $oldBuildDir
    Pop-Location
    if($scratch -and [IO.Path]::GetRelativePath($target,$scratch) -cmatch '^la-[0-9a-f]{32}$'){
        Remove-Item -LiteralPath $scratch -Recurse -Force
    }
}
