param([string]$Binary,[int]$IdleSeconds=5)
. "$PSScriptRoot/../common/test-host.ps1" -Suite smoke
if($Binary){$exe=(Resolve-Path -LiteralPath $Binary).Path}

Start-LumenArcHost
try{
 $v=Invoke-LumenArcProbe Get
 if($v.cfg.auto -or ($v.cfg.plans.mode -join '') -ne '00'){throw 'Defaults'}
 $dup=Start-Process $exe -ArgumentList '--background' -WindowStyle Hidden -PassThru
 if(!$dup.WaitForExit(2000)){throw 'Singleton'}
 foreach($a in $true,$false){foreach($b in $true,$false){
 Invoke-LumenArcProbe @{Paint=@(0,$a)}|Out-Null
 $v=Invoke-LumenArcProbe @{Paint=@(1,$b)}
 if($v.actual[0] -ne $a -or $v.actual[1] -ne $b){throw 'Theme'}
 }}
 # Per-directory pipe names allow concurrent isolated hosts.
 $pipe=[IO.Pipes.NamedPipeClientStream]::new('.',([IO.File]::ReadAllText("$d/pipe-name")),[IO.Pipes.PipeDirection]::InOut)
 $pipe.Connect(1000)
 $pipe.WriteByte(1)
 # Keep the half-frame open. Other clients must proceed, then its worker must time out.
 $v=Invoke-LumenArcProbe Get
 Start-Sleep -Milliseconds 2500
 if(!(Select-String -Quiet -Path "$d/lumenarc.log" -Pattern '管道读取超时')){throw 'Pipe timeout missing'}
 $pipe.Dispose()
 $v=Invoke-LumenArcProbe Get
 $v.cfg.auto=$true
 $v=Invoke-LumenArcProbe @{Save=$v.cfg}
 if(!$v.startup){throw 'Enable mock startup'}
 Stop-LumenArcHost
 [IO.File]::WriteAllText("$d/mock-run",'"X:\old\LumenArc.exe" --background')
 Start-LumenArcHost
 $v=Invoke-LumenArcProbe Get
 if(!$v.startup -or (Get-Content "$d/mock-run") -like '*old*'){throw 'Migration'}
 $v.cfg.auto=$false
 $v=Invoke-LumenArcProbe @{Save=$v.cfg}
 if($v.startup -or (Test-Path "$d/mock-run")){throw 'Disable startup'}
 "PASS single instance, four themes, partial IPC, startup migration"
 $v.cfg.plans[0].times=@(420,420)
 $v=Invoke-LumenArcProbe @{Save=$v.cfg}
 if($v.msg -notlike '*失败*' -or $v.cfg.plans[0].times[1] -eq 420){throw 'Invalid plan accepted'}
 $v.cfg.manual=@(91,0)
 $v=Invoke-LumenArcProbe @{Save=$v.cfg}
 if($v.msg -notlike '*失败*' -or $null -ne $v.cfg.manual){throw 'Invalid location accepted'}
 $v.cfg.manual=@(-33.87,151.21)
 $v=Invoke-LumenArcProbe @{Save=$v.cfg}
 if($v.cfg.manual[0] -ne -33.87){throw 'Negative coordinate'}
 foreach($a in 0..2){foreach($b in 0..2){
   $v.cfg.plans[0].mode=$a
   $v.cfg.plans[1].mode=$b
   $v=Invoke-LumenArcProbe @{Save=$v.cfg}
   if(($v.cfg.plans.mode -join '') -ne "$a$b" -or $v.msg -ne '已保存'){throw "Modes $a$b"}
 }}
 $v.cfg.plans[1].mode=0
 $v.cfg.plans[0].mode=0
 $v=Invoke-LumenArcProbe @{Save=$v.cfg}
 $v=Invoke-LumenArcProbe @{Paint=@(2,$false)}
 [IO.File]::WriteAllText("$d/fail-0",'1')
 $v=Invoke-LumenArcProbe @{Paint=@(2,$true)}
 if($v.actual[0] -or !$v.actual[1] -or !$v.errors[0] -or $v.errors[1]){throw 'Partial failure'}
 [IO.File]::Move("$d/fail-0","$d/fail-0.off")
 $v=Invoke-LumenArcProbe @{Paint=@(2,$true)}
 if(!$v.actual[0] -or $v.errors[0]){throw 'Partial recovery'}
 "PASS nine policies, failed writes, validation"
 $v.cfg.plans[0].mode=1
 $v=Invoke-LumenArcProbe @{Save=$v.cfg}
 $expected=!$v.actual[0]
 $v=Invoke-LumenArcProbe @{Paint=@(0,$expected)}
 if(!$v.state.holds[0] -or $v.state.holds[1]){throw 'Override'}
 Stop-LumenArcHost
 Start-LumenArcHost
 $v=Invoke-LumenArcProbe Get
 if(!$v.state.holds[0] -or $v.actual[0] -ne $expected){throw 'Restart'}
 $v=Invoke-LumenArcProbe Resume
 if($v.actual[0] -eq $expected){throw 'Resume'}
 [IO.File]::WriteAllText("$d/AppsUseLightTheme",[int]$expected)
 $v=Invoke-LumenArcProbe Get
 if(!$v.state.holds[0]){throw 'External change'}
 $v=Invoke-LumenArcProbe @{Restore=0}
 if($v.state.holds[0] -or $v.actual[0] -eq $expected){throw 'Restore'}
 [IO.File]::WriteAllText("$d/high-contrast",'1')
 [IO.File]::WriteAllText("$d/AppsUseLightTheme",[int]$expected)
 $v=Invoke-LumenArcProbe Get
 if(!$v.high -or $v.actual[0] -ne $expected -or $v.state.holds[0]){throw 'High contrast'}
 [IO.File]::Move("$d/high-contrast","$d/high-contrast.off")
 $v=Invoke-LumenArcProbe Get
 if($v.high -or $v.actual[0] -eq $expected){throw 'High contrast resume'}
 $v=Invoke-LumenArcProbe Pause
 Stop-LumenArcHost
 Start-LumenArcHost
 $v=Invoke-LumenArcProbe Get
 if(!$v.state.paused){throw 'Pause restart'}
 $v=Invoke-LumenArcProbe Resume
 function Invoke-TestLocation {
   Invoke-LumenArcProbe Locate|Out-Null
   for($j=0;$j -lt 20;$j++){
    $r=Invoke-LumenArcProbe Get
    if($r.state.status -ne '正在定位…'){return $r}
    Start-Sleep -Milliseconds 50
   }
   throw "Location timeout"
 }
 $v=Invoke-TestLocation
 if($v.state.status -notlike '*定位失败*' -or $null -ne $v.cfg.manual){throw 'Mock location'}
 [IO.File]::WriteAllText("$d/mock-position",'[31.23,121.47]')
 $v=Invoke-TestLocation
 if($v.state.cache[0][0] -ne 31.23 -or !$v.state.geo){throw 'Location success'}
 [IO.File]::Move("$d/mock-position","$d/mock-position.off")
 $v=Invoke-TestLocation
 if($v.state.status -notlike '*使用缓存*'){throw 'Cache fallback'}
 [IO.File]::WriteAllText("$d/denied",'1')
 $v=Invoke-TestLocation
 if($v.state.geo -or $v.state.status -notlike '*撤权*'){throw 'Permission revoked'}
 $v=Invoke-LumenArcProbe Clear
 if($null -ne $v.state.cache){throw 'Clear'}
 "PASS override, pause, high contrast, location and cache"
 Stop-LumenArcHost
 Set-Content "$d/state.json" '{'
 Start-LumenArcHost
 $v=Invoke-LumenArcProbe Get
 if(($v.cfg.plans.mode -join '') -ne '00' -or !(Test-Path "$d/config.backup-*")){throw 'Preserve plan backup'}
 Stop-LumenArcHost
 [IO.File]::WriteAllText("$d/lumenarc.log",('x'*530000))
 Start-LumenArcHost
 if(!(Test-Path "$d/previous.log")){throw 'Log rotation'}
 "PASS config backup, log rotation"
 Stop-LumenArcHost
 Set-Content "$d/config.toml" 'invalid = ['
 Set-Content "$d/state.json" '{'
 Start-LumenArcHost
 $v=Invoke-LumenArcProbe Get
 if(($v.cfg.plans.mode -join '') -ne '00' -or @(Get-ChildItem "$d/*.broken-*").Count -ne 3){throw 'Recovery'}
 if(!$v.state.paused){throw 'Recovery must pause all plans'}
 $v=Invoke-LumenArcProbe Resume
 if($v.state.paused){throw 'Explicit resume failed'}
 $hostProcess.Refresh()
 $at=(Get-Date).AddMinutes(1)
 if($at.Second -ge 55){$at=$at.AddMinutes(1)}
 $at=$at.Date.AddHours($at.Hour).AddMinutes($at.Minute)
 $m=$at.Hour*60+$at.Minute
 $v.cfg.plans[0].mode=1
 $v.cfg.plans[0].times=@($m,(($m+720)%1440))
 $v=Invoke-LumenArcProbe @{Save=$v.cfg}
 if($v.actual[0]){throw 'Before event'}
 $file=Join-Path $d 'AppsUseLightTheme'
 while((Get-Date) -lt $at.AddSeconds(6) -and [IO.File]::ReadAllText($file) -ne '1'){Start-Sleep -Milliseconds 50}
 if([IO.File]::ReadAllText($file) -ne '1'){throw 'Scheduled switch'}
 $delta=((Get-Item $file).LastWriteTime-$at).TotalMilliseconds
 "Scheduled switch delta $delta ms"
 if([math]::Abs($delta) -gt 5000){throw 'Schedule late'}
 $hostProcess.Refresh()
 $before=$hostProcess.CPU
 $sw=[Diagnostics.Stopwatch]::StartNew()
 Start-Sleep -Seconds $IdleSeconds
 $hostProcess.Refresh()
 "Idle $IdleSeconds s CPU(single core) {0:F4}% private commit {1:F2} MiB total WS {2:F2} MiB" -f (100*($hostProcess.CPU-$before)/$sw.Elapsed.TotalSeconds),($hostProcess.PrivateMemorySize64/1MB),($hostProcess.WorkingSet64/1MB)
 "PASS $d"
}finally{try{Stop-LumenArcHost}finally{Restore-LumenArcTestDirectory}}
