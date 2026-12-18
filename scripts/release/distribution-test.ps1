#Requires -Version 7
# Read-only check of the archived snapshot, independent of local builds.
$ErrorActionPreference = 'Stop'
$tracked = @(git -C "$PSScriptRoot/../.." -c core.quotepath=false ls-files -- dist/)
$manifest = 'dist/SHA256SUMS.txt'
if ($LASTEXITCODE -or $tracked -cnotcontains $manifest) {
    throw 'Run from a Git checkout with the tracked release manifest'
}
$entries = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
foreach ($line in Get-Content -LiteralPath (Join-Path (Resolve-Path "$PSScriptRoot/../..").Path $manifest)) {
    if ($line -notmatch '^([a-f0-9]{64})  (.+)$') { throw "Invalid manifest line: $line" }
    $path = 'dist/' + $Matches[2]
    if ($path -ceq $manifest -or $tracked -cnotcontains $path) { throw "Not an archived file: $path" }
    if (!$entries.TryAdd($path, $Matches[1])) { throw "Duplicate manifest entry: $path" }
}
foreach ($path in $tracked) {
    if ($path -ceq $manifest) { continue }
    if (!$entries.ContainsKey($path)) { throw "Missing manifest entry: $path" }
    $actual = (Get-FileHash -LiteralPath (Join-Path (Resolve-Path "$PSScriptRoot/../..").Path $path) -Algorithm SHA256).Hash
    if ($actual -ne $entries[$path]) { throw "SHA-256 mismatch: $path" }
}
"PASS $($entries.Count) archived files verified, plus the tracked manifest"
