#Requires -Version 7.4
$ErrorActionPreference='Stop'
$root=(Resolve-Path "$PSScriptRoot/../..").Path
. "$root/scripts/release/build-record.ps1"
$PSNativeCommandUseErrorActionPreference=$true
function Assert-Rejected([string]$Case,[string]$Expected,[scriptblock]$Action) {
    try { & $Action }
    catch {
        if ($_.Exception.Message -notlike "$Expected*") { throw }
        "PASS rejected $Case"
        return
    }
    throw "Accepted $Case"
}

# Only create commits in the disposable fixture, never in the working repository.
# Keep paths short enough for MSVC even when the system temp path is deeply nested.
$testRoot=Join-Path $root 'target'
$hadTarget=Test-Path -LiteralPath $testRoot
$null=[IO.Directory]::CreateDirectory($testRoot)
if ((Get-Item -LiteralPath $testRoot).Attributes -band [IO.FileAttributes]::ReparsePoint) {
    throw 'Expected a local target directory'
}
$dir=(New-Item -ItemType Directory -Path (Join-Path $testRoot "build-record-$([guid]::NewGuid())")).FullName
$previousTarget=$env:CARGO_TARGET_DIR
$previousTriple=$env:CARGO_BUILD_TARGET
try {
    if ($env:GIT_DIR -or $env:GIT_WORK_TREE -or $env:GIT_INDEX_FILE) {
        throw 'Run the isolated build-record test without Git directory or index overrides'
    }
    git init -q --object-format=sha1 $dir
    git -C $dir config core.hooksPath "$dir/no-hooks"
    git -C $dir config commit.gpgsign false
    git -C $dir config user.name Fixture
    git -C $dir config user.email fixture@users.noreply.github.com
    git -C $dir config core.autocrlf true
    $env:CARGO_TARGET_DIR="$dir/target"
    $env:CARGO_BUILD_TARGET=$null
    $guide='docs/adapters/适配器开发指南.txt'
    $null=New-Item -ItemType Directory -Path "$dir/docs/adapters","$dir/src","$dir/vendor/gpui-kit-assets" -Force
    Copy-Item -LiteralPath "$root/.gitattributes" -Destination $dir
    Copy-Item -LiteralPath "$root/rust-toolchain.toml" -Destination $dir
    foreach($name in 'LICENSE','NOTICE','docs/guide.md','vendor/gpui-kit-assets/LICENSE-LUCIDE'){
        [IO.File]::WriteAllText("$dir/$name","fixture $name")
    }
    [IO.File]::WriteAllText("$dir/Cargo.toml","[package]`nname='lumenarc'`nversion=`"1.2.3`"`nedition='2024'`n[workspace]`n")
    [IO.File]::WriteAllText("$dir/Cargo.lock","version = 4`n[[package]]`nname='lumenarc'`nversion='1.2.3'`n")
    [IO.File]::WriteAllText("$dir/build.rs",'fn main() {}')
    [IO.File]::WriteAllText("$dir/src/main.rs",'fn main() { print!("{}", include_str!("../docs/adapters/适配器开发指南.txt")); }')
    $text="示例指南`nsecond line`n"
    [IO.File]::WriteAllText("$dir/$guide",$text)
    git -C $dir add -- .
    git -C $dir commit -qm 'Fixture inputs'
    $tip=git -C $dir rev-parse HEAD
    $tree=git -C $dir rev-parse 'HEAD^{tree}'
    if((git -C $dir check-attr eol -- $guide) -notmatch 'eol: lf$'){throw 'Guide is not pinned to LF'}
    $guideHash=(Get-FileHash -LiteralPath "$dir/$guide").Hash
    $file="$dir/sample.exe"
    [IO.File]::WriteAllText($file,'first build')
    Write-LumenBuildRecord $dir $file $tip $guideHash
    $null=Assert-LumenBuildRecord $dir $file $tip
    $original=Get-Content "$file.build.json" -Raw
    foreach($case in 'inputs','lock','profile','target','application','guide','replaced'){
        $record=$original | ConvertFrom-Json
        if($case -eq 'replaced'){[IO.File]::WriteAllText($file,'second build')}else{$record.$case='mismatch'}
        $record | ConvertTo-Json | Set-Content "$file.build.json"
        Assert-Rejected $case 'Build provenance mismatch' { Assert-LumenBuildRecord $dir $file $tip }
    }
    [IO.File]::WriteAllText($file,'first build')
    $badCommit=$original | ConvertFrom-Json
    $badCommit.commit=$tree
    $badCommit | ConvertTo-Json | Set-Content "$file.build.json"
    Assert-Rejected 'tree posing as commit' 'Expected Git commit object' {
        Assert-LumenBuildRecord $dir $file $tip
    }
    [IO.File]::WriteAllText("$file.build.json",$original)
    $legacy=$original | ConvertFrom-Json
    $oldTree=git -C $dir ls-tree -r $tip -- Cargo.toml Cargo.lock build.rs rust-toolchain.toml src vendor
    $legacy.inputs=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData(
        [Text.Encoding]::UTF8.GetBytes(($oldTree -join [char]10))))
    $legacy | ConvertTo-Json | Set-Content "$file.build.json"
    Assert-Rejected 'legacy record without embedded guide' 'Build provenance mismatch' {
        Assert-LumenBuildRecord $dir $file $tip
    }
    [IO.File]::WriteAllText("$file.build.json",$original)
    [IO.File]::AppendAllText("$dir/docs/guide.md",' unrelated edit')
    git -C $dir config core.quotePath false
    $null=Assert-LumenBuildRecord $dir $file $tip
    foreach($item in 'LICENSE','NOTICE'){
        [IO.File]::AppendAllText("$dir/$item",' change')
        if(Test-LumenBuildInputs $dir $tip -AdditionalPaths @('LICENSE','NOTICE')){throw "Accepted modified $item"}
        [IO.File]::WriteAllText("$dir/$item","fixture $item")
    }
    [IO.File]::WriteAllText("$dir/$guide",$text.Replace("`n","`r`n"))
    if(Test-LumenBuildInputs $dir $tip){throw 'Accepted CRLF guide'}
    [IO.File]::WriteAllText("$dir/$guide",$text)
    Assert-Rejected 'mismatched snapshot guide' 'Embedded guide differs' {
        Write-LumenBuildRecord $dir $file $tip 'wrong'
    }
    [IO.File]::WriteAllText("$dir/src/extra.rs",'untracked')
    if(Test-LumenBuildInputs $dir $tip){throw 'Accepted untracked source'}
    Remove-Item -LiteralPath "$dir/src/extra.rs"
    [IO.File]::AppendAllText("$dir/$guide",' revised')
    if(Test-LumenBuildInputs $dir $tip){throw 'Accepted dirty guide before build'}
    Assert-Rejected 'guide changed during build' 'Inputs changed during build' {
        Write-LumenBuildRecord $dir $file $tip $guideHash
    }
    Assert-Rejected 'guide changed before packaging' 'Build inputs differ' {
        Assert-LumenBuildRecord $dir $file $tip
    }
    git -C $dir add -- $guide
    [IO.File]::WriteAllText("$dir/$guide",$text)
    if(Test-LumenBuildInputs $dir $tip){throw 'Accepted staged guide change'}
    [IO.File]::AppendAllText("$dir/$guide",' revised')
    git -C $dir commit -qm 'Fixture guide revision'
    $next=git -C $dir rev-parse HEAD
    Assert-Rejected 'old binary after guide-only revision' 'Build provenance mismatch' {
        Assert-LumenBuildRecord $dir $file $next
    }
    Write-LumenBuildRecord $dir $file $next (Get-FileHash "$dir/$guide").Hash
    $null=Assert-LumenBuildRecord $dir $file $next
    & "$PSScriptRoot/release-entrypoints.ps1" -Fixture $dir
    Remove-Item -LiteralPath "$dir/$guide"
    if(Test-LumenBuildInputs $dir $next){throw 'Accepted missing guide'}
    'PASS clean inputs, unrelated docs, installer inputs, untracked sources and guide checks'
} finally {
    $env:CARGO_TARGET_DIR=$previousTarget
    $env:CARGO_BUILD_TARGET=$previousTriple
    if([IO.Path]::GetRelativePath($testRoot,(Resolve-Path -LiteralPath $dir).Path) -match '^build-record-[a-f0-9-]{36}$'){
        Remove-Item -LiteralPath $dir -Recurse -Force
    }
    if(!$hadTarget -and ![IO.Directory]::EnumerateFileSystemEntries($testRoot).GetEnumerator().MoveNext()){
        [IO.Directory]::Delete($testRoot,$false)
    }
}
# The final negative Git diff intentionally returns 1. Actions propagates LASTEXITCODE.
exit 0
