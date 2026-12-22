#Requires -Version 7.4
# Exercise the installer in a disposable directory, with unique uninstall and
# startup keys. Never run LumenArc or touch its real startup or data paths.
param([Parameter(Mandatory)][string]$PackageDirectory,
      [string]$Compiler="$PSScriptRoot/../../target/inno-tools/compiler/ISCC.exe")
$ErrorActionPreference='Stop'
$pkg=(Resolve-Path -LiteralPath $PackageDirectory).Path
$build=Get-Content "$pkg/build.json" -Raw | ConvertFrom-Json
$version=$build.version
if($version -notmatch '^\d+\.\d+\.\d+$'){throw 'Unexpected version'}
$setup="$pkg/LumenArc-$version-Setup-x64.exe"
if((Get-FileHash $setup).Hash -ne $build.installer -or (Get-AuthenticodeSignature $setup).Status -ne 'NotSigned'){throw 'Unexpected installer'}
$stage=Join-Path $pkg 'stage'
if((Get-FileHash "$stage/LumenArc.exe").Hash -ne $build.application){throw 'Application mismatch'}
$id="LumenArcCheck-$([guid]::NewGuid())"
$work=(New-Item -ItemType Directory -Path "$pkg/$id").FullName
$app="$work\程序 目录"
$startup="Software\$id"
$key="HKCU:\$startup"
$uninstall="HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\${id}_is1"
if((Test-Path $key) -or (Test-Path $uninstall)){throw 'Test registry paths unavailable'}
$script=[IO.File]::ReadAllText("$stage/LumenArc.iss")
$script=$script.Replace('AppId=KripLex.LumenArc',"AppId=$id").Replace('Software\Microsoft\Windows\CurrentVersion\Run',$startup)
$script=$script.Replace('Solume.',"$id.").Replace('{userprograms}',"$work\Menu").Replace('{userdesktop}',"$work\Desktop")
$script=$script.Replace('{localappdata}\Programs\LumenArc',$app)
if(!$script.Contains("AppId=$id") -or !$script.Contains("DefaultDirName=$app") -or
   !$script.Contains("Local\$id.Host.false") -or !$script.Contains('#define RunKey "'+$startup+'"') -or
   $script -match '\{userdesktop\}|\{userprograms\}|\{localappdata\}|Solume\.'){throw 'Isolation check failed'}
$iss="$work/check.iss"
[IO.File]::WriteAllText($iss,$script.Replace('[Setup]',"[Setup]"+[Environment]::NewLine+"SourceDir=$stage"))
& $Compiler --no-signing --no-ide-signtools --quiet-progress "--define=AppVersion=$version" "--output-dir=$work" --output-filename=check $iss
if($LASTEXITCODE){throw 'Test compilation failed'}
function Invoke-SetupCheck([string]$Path,[string]$Name,[string]$Options='', [switch]$Blocked) {
    $log=Join-Path $work "$Name.log"
    $argsList="/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /LOG=" + '"' + $log + '" ' + $Options
    $p=Start-Process -FilePath $Path -ArgumentList $argsList -PassThru -Wait -WindowStyle Hidden
    if(($p.ExitCode -ne 0) -ne $Blocked.IsPresent){throw "$Name exit $($p.ExitCode), see $log"}
    "PASS $Name exit=$($p.ExitCode)"
}
function Assert-Installation {
    if(!(Test-Path $uninstall) -or (Get-ItemPropertyValue -Path $uninstall -Name DisplayVersion) -ne $version){throw 'Missing uninstall registration'}
    foreach ($file in 'LumenArc.exe','LumenArc-source.zip','LICENSE','NOTICE','LICENSE-LUCIDE'){
        if((Get-FileHash "$stage/$file").Hash -ne (Get-FileHash "$app/$file").Hash){throw "Mismatch $file"}
    }
    if(!(Test-Path "$work/Menu/晨昏线 · LumenArc.lnk")){throw 'Missing program shortcut'}
}
function Uninstall-TestCopy {
    if((Test-Path "$app/unins000.exe") -and (Test-Path $uninstall)){
        Invoke-SetupCheck "$app/unins000.exe" uninstall
        if((Test-Path $uninstall) -or (Test-Path "$app/LumenArc.exe") -or (Test-Path "$work/Menu/*.lnk") -or (Test-Path "$work/Desktop/*.lnk")){throw 'Uninstall incomplete'}
    }
}
"Test directory $work"
$null=New-Item -Path $key
try {
    $mutex=[Threading.Mutex]::new($false,"Local\$id.Host.false")
    try {
        Invoke-SetupCheck "$work/check.exe" busy -Blocked
        if((Test-Path $app) -or (Test-Path $uninstall)){throw 'Busy install wrote files'}
    } finally {$mutex.Dispose()}
    Invoke-SetupCheck "$work/check.exe" install '/LANG=zhCN'
    Assert-Installation
    if(Test-Path "$work/Desktop/*.lnk"){throw 'Desktop shortcut should be optional'}
    $other='"C:\Portable\LumenArc.exe" --background'
    Set-ItemProperty -Path $key -Name LumenArc -Value $other
    [IO.File]::WriteAllText("$app/local-data.txt",'preserve')
    [IO.File]::WriteAllText("$app/LumenArc.exe",'old binary')
    Invoke-SetupCheck "$work/check.exe" replace '/LANG=zhCN /TASKS=desktopicon'
    Assert-Installation
    if(!(Test-Path "$work/Desktop/晨昏线 · LumenArc.lnk")){throw 'Missing optional shortcut'}
    Uninstall-TestCopy
    if((Get-ItemPropertyValue $key LumenArc) -ne $other -or (Get-Content "$app/local-data.txt" -Raw) -ne 'preserve'){throw 'Unrelated data changed'}
    Invoke-SetupCheck "$work/check.exe" reinstall '/LANG=en'
    Assert-Installation
    Set-ItemProperty -Path $key -Name LumenArc -Value ('"'+$app+'\LumenArc.exe" --background')
    Uninstall-TestCopy
    if((Get-ItemProperty -Path $key).PSObject.Properties.Name -contains 'LumenArc'){throw 'Stale startup entry'}
    'PASS file hashes, registration, shortcuts, user files and both startup ownership cases'
} finally {
    Uninstall-TestCopy
    if((Test-Path $key) -and !(Get-ChildItem $key)){Remove-Item -LiteralPath $key}
}
