#Requires -Version 7.4
# Use a disposable repository so synthetic receipts cannot affect the developer.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$root = [IO.Path]::GetFullPath("$PSScriptRoot/../..")
$case = Join-Path $root ("target/artifact-" + [guid]::NewGuid())
$null = New-Item -ItemType Directory -Path "$case/scripts/common" -Force
git init -q $case
Copy-Item "$root/scripts/common/test-artifact.ps1" "$case/scripts/common"
. "$case/scripts/common/test-artifact.ps1"
$db = Join-Path $case '.git/lumenarc-generated'
$file = Join-Path $case 'sample.csv'
$data = "value,count`r`nalpha,423`r`n"
[IO.File]::WriteAllText("$file.tmp", $data)
Publish-LumenArcTestArtifact $file
foreach ($variant in $data, $data.Replace("`r", '')) {
    $key = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($variant)))
    if (!(Test-Path -LiteralPath "$db/$key")) { throw 'Missing artifact receipt' }
}
if ([IO.File]::ReadAllText($file) -cne $data) { throw 'Unexpected output' }
'PASS automatic registration for raw and LF bytes'
[IO.File]::WriteAllText("$file.tmp", 'new content')
try {
    Publish-LumenArcTestArtifact $file
    throw 'Duplicate publication was allowed'
} catch [IO.IOException] {}
if ([IO.File]::ReadAllText($file) -cne $data -or [IO.File]::ReadAllText("$file.tmp") -cne 'new content') {
    throw 'Publication lost data'
}
'PASS collision preserves both versions'
# An attempt to append or swap the staging file during registration must fail.
if ($IsWindows) {
    $pending = "$case/concurrent.csv.tmp"
    [IO.File]::WriteAllText($pending, 'stable')
    $stream = [LumenArc.TestPublication]::Open($pending)
    try {
        Write-LumenArcReceipt $stream
        try {
            [IO.File]::AppendAllText($pending, 'late')
            throw 'Concurrent append succeeded'
        } catch [IO.IOException] {}
        try {
            [IO.File]::Move($pending, "$pending.renamed")
            throw 'Concurrent rename succeeded'
        } catch [IO.IOException] {}
        [LumenArc.TestPublication]::Publish($stream, "$case/concurrent.csv")
    } finally { $stream.Dispose() }
    if ([IO.File]::ReadAllText("$case/concurrent.csv") -cne 'stable') { throw 'Published bytes changed' }
    'PASS concurrent append and rename blocked through publication'
}
$script:LumenArcArtifactStore = $file
[IO.File]::WriteAllText("$case/blocked.tmp", 'pending')
try {
    Publish-LumenArcTestArtifact "$case/blocked"
    throw 'Publication succeeded without registration'
} catch [IO.IOException] {}
if ((Test-Path "$case/blocked") -or !(Test-Path "$case/blocked.tmp")) { throw 'Failed publication lost data' }
'PASS failed registration leaves output unpublished'
