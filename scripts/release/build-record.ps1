# manifest.rs embeds this document with include_str! in the application.
$LumenAdapterGuide = 'docs/adapters/适配器开发指南.txt'
$LumenBuildPaths = @('Cargo.toml','Cargo.lock','build.rs','rust-toolchain.toml','src','vendor',$LumenAdapterGuide)

function Assert-LumenCommit([string]$Root, [string]$Commit) {
    $PSNativeCommandUseErrorActionPreference = $false
    if ($Commit -cnotmatch '^[a-f0-9]{40}$') { throw 'Expected full Git commit ID' }
    $type = git -C $Root cat-file -t $Commit 2>$null
    if ($LASTEXITCODE -or $type -cne 'commit') { throw 'Expected Git commit object' }
}

function Test-LumenBuildInputs([string]$Root, [string]$Commit, [string[]]$AdditionalPaths = @()) {
    # diff --quiet returns 1 for an ordinary mismatch. Fail closed on Git errors too.
    $PSNativeCommandUseErrorActionPreference = $false
    Assert-LumenCommit $Root $Commit
    $paths = $LumenBuildPaths + $AdditionalPaths
    git -C $Root diff --quiet --cached $Commit -- @paths
    if ($LASTEXITCODE) { return $false }
    git -C $Root diff --quiet $Commit -- @paths
    if ($LASTEXITCODE) { return $false }
    $extra = git -C $Root ls-files --others --exclude-standard -- @paths
    if ($LASTEXITCODE -or $extra) { return $false }
    # include_str! reads raw bytes. Git diff may normalize CRLF to LF.
    $blob = git -C $Root rev-parse --verify "${Commit}:$LumenAdapterGuide" 2>$null
    if ($LASTEXITCODE -or !$blob) { return $false }
    $actual = git -C $Root hash-object --no-filters -- $LumenAdapterGuide
    return (!$LASTEXITCODE -and $actual -ceq $blob)
}

function Get-LumenBuildInputs([string]$Root,[string]$Commit) {
    Assert-LumenCommit $Root $Commit
    git -C $Root cat-file -e "${Commit}:$LumenAdapterGuide"
    if ($LASTEXITCODE) { throw 'Missing embedded adapter guide in Git build inputs' }
    # Keep the non-ASCII path representation independent of local Git settings.
    $tree=git -C $Root -c core.quotePath=true ls-tree -r $Commit -- @LumenBuildPaths
    if($LASTEXITCODE -or !$tree){throw 'Missing Git build inputs'}
    $bytes=[Text.Encoding]::UTF8.GetBytes(($tree -join [char]10))
    [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes))
}
function Assert-LumenArchiveEntry([IO.Compression.ZipArchive]$Archive, [string]$Name, [string]$Expected) {
    $entries = @($Archive.Entries | Where-Object { $_.FullName -eq $Name })
    if ($entries.Count -ne 1 -or $entries[0].FullName -cne $Name) { throw "Missing or duplicate archive entry: $Name" }
    $stream = $entries[0].Open()
    try { $actual = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)) }
    finally { $stream.Dispose() }
    if ($actual -ne $Expected) { throw "Archive content mismatch: $Name" }
}

function Assert-LumenApplication([string]$Path, [string]$Expected) {
    if ((Get-FileHash -LiteralPath $Path -ErrorAction Stop).Hash -ne $Expected) {
        throw 'Application changed during packaging'
    }
}

function Write-LumenBuildRecord([string]$Root,[string]$Binary,[string]$Commit,[string]$GuideHash) {
    if (!(Test-LumenBuildInputs $Root $Commit)) { throw 'Inputs changed during build' }
    if ($GuideHash -ne (Get-FileHash -LiteralPath "$Root/$LumenAdapterGuide").Hash) {
        throw 'Embedded guide differs from build snapshot'
    }
    $record=[ordered]@{
        commit=$Commit
        guide=$GuideHash
        inputs=Get-LumenBuildInputs $Root $Commit
        lock=(Get-FileHash -LiteralPath "$Root/Cargo.lock").Hash
        target='x86_64-pc-windows-msvc'
        profile='release'
        application=(Get-FileHash -LiteralPath $Binary).Hash
    }
    $record | ConvertTo-Json | Set-Content -LiteralPath "$Binary.build.json" -Encoding utf8NoBOM
}
function Assert-LumenBuildRecord([string]$Root,[string]$Binary,[string]$Commit) {
    if (!(Test-LumenBuildInputs $Root $Commit)) { throw 'Build inputs differ from public source' }
    $record=Get-Content -LiteralPath "$Binary.build.json" -Raw -ErrorAction Stop | ConvertFrom-Json
    if($record.target -ne 'x86_64-pc-windows-msvc' -or $record.profile -ne 'release' -or
        $record.commit -isnot [string] -or $record.commit -cnotmatch '^[a-f0-9]{40}$' -or
        $record.guide -ne (Get-FileHash -LiteralPath "$Root/$LumenAdapterGuide").Hash -or
        $record.inputs -ne (Get-LumenBuildInputs $Root $Commit) -or
        $record.inputs -ne (Get-LumenBuildInputs $Root $record.commit) -or
        $record.lock -ne (Get-FileHash -LiteralPath "$Root/Cargo.lock").Hash -or
        $record.application -ne (Get-FileHash -LiteralPath $Binary).Hash){
        throw 'Build provenance mismatch. Rebuild with scripts/release/build.ps1.'
    }
    return $record
}
