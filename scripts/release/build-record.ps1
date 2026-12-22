# The manifest is written only by a successful build from clean Git inputs.
function Get-LumenBuildInputs([string]$Root,[string]$Commit) {
    $paths=@('Cargo.toml','Cargo.lock','build.rs','rust-toolchain.toml','src','vendor')
    $tree=git -C $Root ls-tree -r $Commit -- @paths
    if($LASTEXITCODE -or !$tree){throw 'Missing Git build inputs'}
    $bytes=[Text.Encoding]::UTF8.GetBytes(($tree -join [char]10))
    [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes))
}
function Write-LumenBuildRecord([string]$Root,[string]$Binary,[string]$Commit) {
    $record=[ordered]@{
        commit=$Commit
        inputs=Get-LumenBuildInputs $Root $Commit
        lock=(Get-FileHash -LiteralPath "$Root/Cargo.lock").Hash
        target='x86_64-pc-windows-msvc'
        profile='release'
        application=(Get-FileHash -LiteralPath $Binary).Hash
    }
    $record | ConvertTo-Json | Set-Content -LiteralPath "$Binary.build.json" -Encoding utf8NoBOM
}
function Assert-LumenBuildRecord([string]$Root,[string]$Binary,[string]$Commit) {
    $record=Get-Content -LiteralPath "$Binary.build.json" -Raw -ErrorAction Stop | ConvertFrom-Json
    if($record.target -ne 'x86_64-pc-windows-msvc' -or $record.profile -ne 'release' -or
        $record.commit -notmatch '^[a-f0-9]{40}$' -or
        $record.inputs -ne (Get-LumenBuildInputs $Root $Commit) -or
        $record.inputs -ne (Get-LumenBuildInputs $Root $record.commit) -or
        $record.lock -ne (Get-FileHash -LiteralPath "$Root/Cargo.lock").Hash -or
        $record.application -ne (Get-FileHash -LiteralPath $Binary).Hash){
        throw 'Build provenance mismatch. Rebuild with scripts/release/build.ps1.'
    }
}
