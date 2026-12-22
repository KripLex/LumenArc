# Keep source provenance outside the release, never inside a distributable.
function Save-LumenDocumentSources {
    param([string]$Root, [string]$Commit, [string]$Directory)
    $common = git -C $Root rev-parse --path-format=absolute --git-common-dir
    if ($LASTEXITCODE -or !$common) { throw 'Cannot locate package registry' }
    $registry = Join-Path $common 'lumenarc-packages'
    $null = [IO.Directory]::CreateDirectory($registry)
    if ([IO.File]::GetAttributes($registry) -band [IO.FileAttributes]::ReparsePoint) {
        throw 'Unexpected link in package registry'
    }
    $tree = git -C $Root -c core.quotePath=false ls-tree -r $Commit -- README.md CHANGELOG.md SECURITY.md LICENSE NOTICE docs scripts/report.ps1
    if ($LASTEXITCODE) { throw 'Cannot inspect package source tree' }
    $records = foreach ($line in $tree) {
        if ($line -cnotmatch '^100[0-7]{3} blob ([0-9a-f]{40})\t(.+)$') { continue }
        $oid, $name = $Matches[1], $Matches[2]
        $path = Join-Path $Directory $name
        if (!(Test-Path -LiteralPath $path -PathType Leaf)) { continue }
        # Portable link rewriting can change the bytes. Never certify those
        # changes as identical to the original Git blob.
        $bytes = [IO.File]::ReadAllBytes($path)
        $hash = [Security.Cryptography.IncrementalHash]::CreateHash('SHA1')
        try {
            $hash.AppendData([Text.Encoding]::ASCII.GetBytes("blob $($bytes.Length)`0"))
            $hash.AppendData($bytes)
            if ([Convert]::ToHexString($hash.GetHashAndReset()) -ne $oid) { continue }
        } finally { $hash.Dispose() }
        $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes))
        "$oid`t$digest`t$name"
    }
    if (!$records) { return }
    $tmp = Join-Path $registry ([guid]::NewGuid().ToString() + '.tmp')
    [IO.File]::WriteAllLines($tmp, [string[]]$records)
    [IO.File]::Move($tmp, (Join-Path $registry "$Commit.tsv"), $true)
}
