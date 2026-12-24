#Requires -Version 7.4
# Supply two trusted builds with distinct product versions. All data, registry
# entries, shortcuts, IPC and hardware are isolated from the user's session.
param([Parameter(Mandatory)][string]$Current,[Parameter(Mandatory)][string]$Next,
      [switch]$Installed,[switch]$Online,[string]$Compiler="$PSScriptRoot/../../target/inno-tools/compiler/ISCC.exe")
. "$PSScriptRoot/../common/test-host.ps1" -Suite smoke
$root=(Resolve-Path "$PSScriptRoot/../..").Path
$old=(Get-Item $Current).VersionInfo.ProductVersion
$new=(Get-Item $Next).VersionInfo.ProductVersion
if([version]$new -le [version]$old){throw 'Expected a newer build'}
$id="LumenArcCheck-$([guid]::NewGuid())"
$uninstall="HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$($id)_is1"
$app=(New-Item -ItemType Directory "$d/app" -Force).FullName
$release=(New-Item -ItemType Directory "$d/mock-release").FullName
$exe=Join-Path $app $(if($Installed){'LumenArc.exe'}else{'晨昏线 portable.exe'})
$hash=(Get-FileHash $Current).Hash
$nextHash=(Get-FileHash $Next).Hash
"Testing $old -> $new in $d"
function New-TestInstaller($Binary,$Version){
    $stage=(New-Item -ItemType Directory "$d/stage-$Version").FullName
    Copy-Item $Binary "$stage/LumenArc.exe"
    Copy-Item "$root/dist/LumenArc.ico" $stage
    foreach($file in 'LICENSE','NOTICE','LICENSE-LUCIDE','LumenArc-source.zip'){
        [IO.File]::WriteAllText("$stage/$file",$Version)
    }
    $script=[IO.File]::ReadAllText("$root/scripts/release/LumenArc.iss")
    $script=$script.Replace('AppId=KripLex.LumenArc',"AppId=$id").Replace('Software\Microsoft\Windows\CurrentVersion\Run',"Software\$id")
    $script=$script.Replace('Solume.',"$id.").Replace('{userprograms}',"$d\Menu").Replace('{userdesktop}',"$d\Desktop")
    $script=$script.Replace('{localappdata}\Programs\LumenArc',$app)
    if(!$script.Contains("AppId=$id") -or !$script.Contains("DefaultDirName=$app") -or
       !$script.Contains('#define RunKey "Software\'+$id+'"') -or
       $script -match '\{userdesktop\}|\{userprograms\}|\{localappdata\}|Solume\.'){throw 'Isolation check failed'}
    [IO.File]::WriteAllText("$stage/check.iss",$script.Replace('lzma2/max','zip/1'))
    & $Compiler --no-signing --no-ide-signtools --quiet-progress "--define=AppVersion=$Version" "--output-dir=$release" "$stage/check.iss"
    if($LASTEXITCODE){throw 'Compile failed'}
}
function Invoke-TestUpdate($Version,[switch]$Reject,[switch]$Rollback){
    $result="$d/update-result.txt"
    if(Test-Path $result){Remove-Item -LiteralPath $result}
    $p=Start-Process $exe -ArgumentList '--test-update',$Version -WindowStyle Hidden -PassThru
    if(!$p.WaitForExit($(if($Online){1900000}else{75000})) -or ($p.ExitCode -ne 0) -ne $Reject.IsPresent){
        throw "Handoff error $(Get-Content "$d/test-update.txt" -Raw)"
    }
    if(!$Reject){
        for($i=0;$i -lt 750 -and !(Test-Path $result);$i++){Start-Sleep -Milliseconds 100}
        $expected=if($Rollback){'更新失败，已保留或恢复旧版本'}else{'更新成功'}
        if((Get-Content $result -Raw) -ne $expected){throw "Expected $expected"}
        Start-Sleep -Milliseconds 1100
    }
    $before=$Reject -or $Rollback
    $want=if($before){$hash}else{$nextHash}
    if((Get-FileHash $exe).Hash -ne $want){throw 'Wrong executable'}
    if($Installed){
        $wantVersion=if($before){$old}else{$new}
        if((Get-ItemPropertyValue $uninstall DisplayVersion) -ne $wantVersion){throw 'Wrong installed version'}
        foreach($file in 'LICENSE','NOTICE','LICENSE-LUCIDE','LumenArc-source.zip'){
            if($Online){
                if(!(Test-Path "$app/$file") -or (Get-Item "$app/$file").Length -le $old.Length){throw "Missing updated $file"}
            }elseif((Get-Content "$app/$file" -Raw) -ne $wantVersion){throw "Wrong $file"}
        }
        if((Get-FileHash "$app/unins000.exe").Hash -ne $uninstaller -or !(Test-Path "$d/Menu/*.lnk")){throw 'Uninstaller or shortcut changed'}
    }
    if((Get-Content "$app/user.txt" -Raw) -ne 'preserve'){throw 'Lost unrelated file'}
    $view=Invoke-LumenArcProbe Get
    if(!$view.started -or !$view.cfg.power.enabled[1] -or $view.cfg.power.seconds[0][0] -ne 300){throw 'Host or saved plan missing'}
    if($Rollback){"Worker failure: $(Get-Content "$d/test-worker-error.txt" -Raw)"}
    if(Get-ChildItem $app -Force -Filter '.lumenarc-update-*'){throw 'Staging directory left behind'}
    "PASS $Version reject=$Reject rollback=$Rollback"
}
try {
    if($Installed){
        if(Test-Path $uninstall){throw 'Unexpected registry key'}
        New-TestInstaller $Current $old
        if(!$Online){New-TestInstaller $Next $new}
        $p=Start-Process "$release/LumenArc-$old-Setup-x64.exe" -ArgumentList '/VERYSILENT /NORESTART /SP- /SUPPRESSMSGBOXES' -WindowStyle Hidden -PassThru -Wait
        if($p.ExitCode -or (Get-FileHash $exe).Hash -ne $hash){throw 'Install failed'}
        [IO.File]::WriteAllText("$d/mock-install-id",$id)
        $uninstaller=(Get-FileHash "$app/unins000.exe").Hash
    }else{
        Copy-Item $Current $exe
        if(!$Online){Copy-Item $Next "$release/LumenArc.exe"}
    }
    [IO.File]::WriteAllText("$app/user.txt",'preserve')
    Start-LumenArcHost
    $tag=([IO.File]::ReadAllText("$d/pipe-name")).Split('.')[-1]
    if(!$tag.StartsWith('test-')){throw 'Unexpected IPC scope'}
    $guard=[Threading.Mutex]::new($false,"Local\Solume.Updater.$tag")
    try{
        if((Invoke-LumenArcProbe @{UpdateExit="$app\other.exe"}).msg -ne '无法安全退出更新'){throw 'Path check failed'}
        [IO.File]::WriteAllText("$d/mock-timeout-delay-ms",'450')
        $v=Invoke-LumenArcProbe Get
        $v.cfg.power.enabled[1]=$true
        foreach($i in 0..2){$v.cfg.power.seconds[$i]=@(300,300,300,300)}
        $null=Invoke-LumenArcProbe @{Save=$v.cfg}
        if((Invoke-LumenArcProbe @{UpdateExit=$exe}).msg -notlike '设备操作尚未结束*'){throw 'Update during active hardware work'}
        [IO.File]::WriteAllText("$d/mock-timeout-delay-ms",'0')
        'PASS running task and mismatched host block exit'
    }finally{$guard.Dispose()}
    if($Online){
        [IO.File]::WriteAllText("$d/test-online-update",'1')
        $null=Invoke-LumenArcProbe CheckUpdate
        $timer=[Diagnostics.Stopwatch]::StartNew()
        do {
            Start-Sleep -Milliseconds 250
            $state=(Invoke-LumenArcProbe Get).updates
        }while($state.checking -and $timer.Elapsed.TotalSeconds -lt 45)
        if($state.failed -or $state.latest -ne $new){throw 'Unexpected live release'}
        Invoke-TestUpdate $new
        if(!(Select-String "$d/lumenarc.log" -Quiet -Pattern '更新响应 .* HTTP 200')){throw 'Missing network evidence'}
        "PASS online $old -> $new installed=$Installed hash=$nextHash"
        return
    }
    $sums="$release/SHA256SUMS.txt"
    Invoke-TestUpdate $old -Reject
    Invoke-TestUpdate $new -Reject
    $wrong="$new".Split('.')
    $wrong=$wrong[0]+'.'+$wrong[1]+'.'+([int]$wrong[2]+1)
    $lines=@("$nextHash  LumenArc.exe")
    if($Installed){
        $name="LumenArc-$new-Setup-x64.exe"
        $other="LumenArc-$wrong-Setup-x64.exe"
        Copy-Item "$release/$name" "$release/$other"
        $setupHash=(Get-FileHash "$release/$name").Hash
        $lines+=@("$setupHash  $name","$setupHash  $other")
    }
    $lines -replace '^[A-F0-9]{64}',('0'*64) | Set-Content $sums
    Invoke-TestUpdate $new -Reject
    $lines | Set-Content $sums
    if($Installed){
        # The test installer's own AppMutex forces a nonzero setup exit.
        $blocked=[Threading.Mutex]::new($false,"Local\$id.Host.false")
        try{Invoke-TestUpdate $new -Rollback}finally{$blocked.Dispose()}
        if((Get-Content "$d/test-worker-error.txt" -Raw) -notmatch '安装程序失败'){throw 'Expected installer failure'}
        $lines -replace '^([A-F0-9]{64})  LumenArc\.exe$',(('0'*64)+'  LumenArc.exe') | Set-Content $sums
        Invoke-TestUpdate $new -Rollback
        if((Get-Content "$d/test-worker-error.txt" -Raw) -notmatch '主程序校验失败'){throw 'Expected inner checksum failure'}
        $lines | Set-Content $sums
        # The executable has already changed when the locked second file fails.
        $handle=[IO.File]::OpenRead("$app/LICENSE")
        try{Invoke-TestUpdate $new -Rollback}finally{$handle.Dispose()}
    }
    Invoke-TestUpdate $wrong -Rollback
    if((Get-Content "$d/test-worker-error.txt" -Raw) -notmatch '版本不匹配'){throw 'Expected candidate version failure'}
    Invoke-TestUpdate $new
    # A rejected candidate may have logged a window before the successful handoff.
    $opened=Select-String -Path "$d/lumenarc.log" -Pattern 'pid=(\d+)\] 管理窗口打开' | Select-Object -Last 1
    $uiId=[int]$opened.Matches[0].Groups[1].Value
    for($i=0;$i -lt 60;$i++){
        $rows=@(if(Test-Path "$d/ui.jsonl"){
            Get-Content "$d/ui.jsonl" | ConvertFrom-Json | Where-Object pid -eq $uiId
        })
        if($rows.event -contains 'ui_ready'){break}
        Start-Sleep -Milliseconds 100
    }
    if(($rows.event -join ',') -ne 'ui_open,ui_ready' -or
       ($rows[0].version -join '.') -ne $new -or
       $rows[1].at_ms-$rows[0].at_ms -lt 450){throw 'Missing or duplicate startup samples after update'}
    "PASS upgraded window sampling"
} finally {
    try {
        if(Get-Process | Where-Object {$_.Path -eq $exe}){
            Invoke-LumenArcProbe Quit | Out-Null
            Start-Sleep -Seconds 1
        }
        if($Installed -and (Test-Path $uninstall) -and (Test-Path "$app/unins000.exe")){
            $p=Start-Process "$app/unins000.exe" -ArgumentList '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait -PassThru -WindowStyle Hidden
            if($p.ExitCode -or (Test-Path $exe) -or (Test-Path $uninstall)){throw 'Uninstall failed'}
        }
    } finally {Restore-LumenArcTestDirectory}
}
