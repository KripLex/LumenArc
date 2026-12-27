param([switch]$Refresh,[string]$Binary,[switch]$Burst)
. "$PSScriptRoot/../common/test-host.ps1" -Suite events
if ($Binary) { $exe=(Resolve-Path -LiteralPath $Binary).Path }
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class LumenArcEvents {
 [DllImport("user32.dll")] public static extern IntPtr GetWindowLongPtrW(IntPtr h,int index);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern uint RegisterWindowMessage(string name);
 [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeout(IntPtr w,int msg,int wp,int lp,int flags,int timeout,out IntPtr result);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string cls,string title);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr w,int m,int key,int flags);
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr w,out int p);
}
"@
function Get-IsolatedHostWindow {
 $tag=([IO.File]::ReadAllText("$d/pipe-name")).Split('.')[-1]
 $window=[LumenArcEvents]::FindWindow("LumenArc.Host.$tag","LumenArc.Host.$tag")
 $owner=0
 $null=[LumenArcEvents]::GetWindowThreadProcessId($window,[ref]$owner)
 if(!$tag.StartsWith('test-') -or !$window -or $owner -ne $hostProcess.Id){throw 'Host window mismatch'}
 return $window
}
function Send-DisplayNotification([int[]]$Messages=@(536,126)) {
 $window=Get-IsolatedHostWindow
 [IntPtr]$result=0
 foreach($msg in $Messages){
   if(![LumenArcEvents]::SendMessageTimeout($window,$msg,0,0,2,1000,[ref]$result)){throw 'Power/display notification failed'}
 }
}
function Wait-DisplayCount($count,$ac){
 foreach($attempt in 1..40) {
   $r=Invoke-LumenArcProbe Get
   if($r.power.screens.Count -eq $count -and $r.power.ac -eq $ac){return $r}
   Start-Sleep -Milliseconds 75
 }
 throw "Stale supply or device list $($r.power|ConvertTo-Json -Depth 4)"
}
function Wait-MockRate([int]$Rate) {
 foreach($attempt in 1..40) {
   $r=Invoke-LumenArcProbe Get
   $m=$r.display.monitors[0]
   if(!$r.display.busy -and $m.key -eq 'mock-0' -and $m.mhz -eq $Rate){return $m}
   Start-Sleep -Milliseconds 75
 }
 throw "Expected mock-0 at $Rate mHz after discovery"
}
function Test-RateBurst {
 $null=Wait-MockRate 120000
 $rule=@{plan=@{mode=3;times=@(420,1140);offsets=@(0,0)};rates=@(@(120000,120000),@(120000,120000))}
 $v=Invoke-LumenArcProbe @{Display=@{Save=@('mock-0',$rule)}}
 if($v.display.monitors[0].rule.plan.mode -ne 3){throw "Could not enable rate plan: $($v.msg)"}
 [IO.File]::WriteAllText("$d/mock-0",'60000')
 # Both the no-op fast path and a real change must reject the old baseline.
 foreach($target in 120000,144000) {
   Send-DisplayNotification 126
   $v=Invoke-LumenArcProbe @{Display=@{Apply=@('mock-0',120000,$target)}}
   if($v.msg -notmatch '正在检测或切换刷新率'){throw "Stale rate request $target accepted: $($v.msg)"}
 }
 $m=Wait-MockRate 60000
 $profile=(Get-Content "$d/refresh.json" -Raw|ConvertFrom-Json).'mock-0'
 if($m.fault -or $profile.blocked -or $profile.rule.plan.mode -ne 3){throw 'Stale request blocked or disabled the plan'}
 # A manual scan can satisfy discovery before the burst timer expires.
 [IO.File]::WriteAllText("$d/mock-0",'120000')
 Send-DisplayNotification 537
 $null=Invoke-LumenArcProbe @{Display='Scan'}
 $null=Wait-MockRate 120000
 $v=Invoke-LumenArcProbe @{Display=@{Apply=@('mock-0',120000,120000)}}
 if($v.msg -ne '已更新刷新率设置'){throw "Fresh rate request rejected: $($v.msg)"}
 'PASS stale refresh requests rejected, plan preserved and fresh baseline accepted'
}
function Test-HardwareBurst {
 $null=Invoke-LumenArcProbe OpenDashboard
 $null=Wait-DisplayCount 2 $true
 function Assert-Scan($count,$source,$device,$display) {
   $rows=@(Get-Content "$d/host.jsonl"|ConvertFrom-Json|Where-Object event -in power_before,power_after)
   if($rows.Count -ne 2*$count){throw "Expected $count pairs, got $($rows.Count) samples"}
   foreach($row in $rows[-2,-1]){
     if($row.request -ne $count -or $row.scan.source -ne $source -or
        $row.scan.device_changes -ne $device -or $row.scan.display_changes -ne $display){
       throw "Expected $source with $device device and $display display notifications, got $($row.scan|ConvertTo-Json -Compress)"
     }
   }
   "PASS $count $source device=$device display=$display"
 }
 Assert-Scan 1 dashboard 0 0
 # One mixed burst lasts longer than the quiet period. No early scan.
 foreach($i in 1..10){
   Send-DisplayNotification @(537,126,537)
   Start-Sleep -Milliseconds 100
 }
 Assert-Scan 1 dashboard 0 0
 Start-Sleep -Milliseconds 950
 Assert-Scan 2 topology 20 10
 # Explicit requests, resume and supply changes consume pending notifications.
 Send-DisplayNotification @(537,537)
 $null=Invoke-LumenArcProbe ScanPower
 Start-Sleep -Milliseconds 1050
 Assert-Scan 3 scan_power 2 0
 Send-DisplayNotification 126
 [IntPtr]$reply=0
 if(![LumenArcEvents]::SendMessageTimeout((Get-IsolatedHostWindow),536,18,0,2,1000,[ref]$reply)){throw 'Resume failed'}
 Start-Sleep -Milliseconds 1050
 Assert-Scan 4 resume 0 1
 Send-DisplayNotification 537
 [IO.File]::WriteAllText("$d/mock-ac",'0')
 Send-DisplayNotification 536
 $null=Wait-DisplayCount 2 $false
 Start-Sleep -Milliseconds 1000
 Assert-Scan 5 supply_change 1 0
 # Do not accept a draft while hardware discovery is still pending.
 $v=Invoke-LumenArcProbe Get
 Send-DisplayNotification 126
 $r=Invoke-LumenArcProbe @{SaveScreens=@($v.cfg,$v.power.discovery)}
 if($r.msg -notmatch '列表已变化'){throw 'Pending change accepted stale draft'}
 Start-Sleep -Milliseconds 1050
 Assert-Scan 6 screen_validation 0 1
 Send-DisplayNotification 537
 Start-Sleep -Milliseconds 1050
 Assert-Scan 7 device_change 1 0
 Send-DisplayNotification 126
 Start-Sleep -Milliseconds 1050
 Assert-Scan 8 display_change 0 1
 Test-RateBurst
}
function Test-LumenArcEvent($message,$wparam) {
 $window=Get-IsolatedHostWindow
 $target="$d/AppsUseLightTheme"
 $state="$d/state.json"
 $before=if(Test-Path $target){Get-Content $target -Raw}else{"1"}
 $want=if($before -eq '1'){'0'}else{'1'}
 [IO.File]::WriteAllText($target,$want)
 $timer=[Diagnostics.Stopwatch]::StartNew()
 [IntPtr]$res=0
 if([LumenArcEvents]::SendMessageTimeout($window,$message,$wparam,0,2,1000,[ref]$res) -eq 0){throw 'Event dispatch'}
 do {
   Start-Sleep -Milliseconds 10
   $v=Get-Content $state -Raw|ConvertFrom-Json
   if($timer.ElapsedMilliseconds -gt 5000){throw "Message $message timeout"}
 } while(!$v.holds[0] -or [int]$v.last[0] -ne [int]$want)
 "Message $message observed after $($timer.ElapsedMilliseconds) ms"
 Invoke-LumenArcProbe Resume|Out-Null
}
function Read-HostRevision {
 [long][LumenArcEvents]::GetWindowLongPtrW((Get-IsolatedHostWindow),-21)
}
function Test-RefreshSignals {
 $cfg=(Invoke-LumenArcProbe Get).cfg
 $cfg.sampling=$false
 $cfg.power.enabled=@($true,$false,$false)
 $cfg.power.brightness=@(80,80,45,45)
 # Keep the observation clear of a real time boundary at any hour.
 $minute=(Get-Date).Hour*60
 $cfg.power.plans[0].times=@((($minute+1080)%1440),(($minute+360)%1440))
 $null=Invoke-LumenArcProbe @{Save=$cfg}
 $v=Wait-DisplayCount 2 $true
 if($v.host_revision -ne (Read-HostRevision) -or $v.state.power.seen.'screen-in'.actual -ne 80){throw 'Initial version mismatch'}
 foreach($msg in 794,26,536){
   $before=Read-HostRevision
   foreach($round in 1..10){Send-DisplayNotification $msg; Start-Sleep -Milliseconds 120}
   Start-Sleep -Milliseconds 300
   $delta=(Read-HostRevision)-$before
   if($delta -ne 0){throw "Unchanged message $msg generated $delta refresh signals"}
   "PASS 10 unchanged notifications $msg, revision delta $delta"
 }
 [IO.File]::WriteAllText("$d/mock-screen-in",'51')
 [IO.File]::WriteAllText("$d/AppsUseLightTheme",'0')
 $before=Read-HostRevision
 Send-DisplayNotification 794
 Start-Sleep -Milliseconds 250
 $v=Invoke-LumenArcProbe Get
 if($v.actual[0] -or $v.host_revision -ne ($before+1) -or $v.state.power.seen.'screen-in'.actual -ne 80){throw 'Theme notification queried the monitor or missed the theme'}
 Send-DisplayNotification 26
 Start-Sleep -Milliseconds 350
 $v=Invoke-LumenArcProbe Get
 if(!$v.state.power.seen.'screen-in'.held -or $v.host_revision -ne ($before+2) -or $v.host_revision -ne (Read-HostRevision)){throw 'Missed brightness change'}
 "PASS theme and brightness each caused one refresh"
 # Use a known baseline even when Windows transparency is currently off.
 [IO.File]::WriteAllText("$d/mock-transparency",'1')
 Send-DisplayNotification 26
 $before=(Invoke-LumenArcProbe Get).host_revision
 [IO.File]::WriteAllText("$d/mock-transparency",'0')
 Send-DisplayNotification 26
 Send-DisplayNotification 26
 if ((Invoke-LumenArcProbe Get).host_revision -ne ($before+1)){throw 'Missing or repeated transparency refresh'}
 'PASS transparency-only change signalled once'
 $before=Read-HostRevision
 Start-Sleep -Seconds 32
 if((Read-HostRevision) -ne $before){throw 'Idle poll unnecessarily invalidated the panel'}
 [IO.File]::WriteAllText("$d/mock-screen-in",'57')
 $deadline=[datetime]::UtcNow.AddSeconds(33)
 while((Read-HostRevision) -eq $before){
   if([datetime]::UtcNow -ge $deadline){throw 'Polling stopped after unchanged result'}
   Start-Sleep -Milliseconds 150
 }
 $v=Invoke-LumenArcProbe Get
 if($v.state.power.seen.'screen-in'.actual -ne 57 -or $v.host_revision -ne ($before+1)){throw 'Expected one refresh on the next poll'}
 "PASS first idle interval suppressed, next interval published a real change"
}
Start-LumenArcHost
try {
 if($Refresh){Test-RefreshSignals; return}
 if($Burst){Test-HardwareBurst; return}
 $null=Invoke-LumenArcProbe ScanPower
 $v=Wait-DisplayCount 2 $true
 # Resume alone, with unchanged AC and all plans disabled, must invalidate
 # the removal draft even without a device or display notification.
 $cfg=$v.cfg
 $cfg.power.unified=$false
 $cfg.power.screens=@{'screen-out'=@(33,25,22,15)}
 $null=Invoke-LumenArcProbe @{Save=$cfg}
 [IO.File]::WriteAllText("$d/mock-offline",'1')
 Send-DisplayNotification 126
 $offline=Wait-DisplayCount 1 $true
 $cfg.power.screens.Remove('screen-out')
 [IO.File]::WriteAllText("$d/mock-offline",'0')
 [IO.File]::WriteAllText("$d/mock-mode-false",'2')
 $dc='timeout-'+('0'*32)+'-0-false'
 [IO.File]::WriteAllText("$d/mock-$dc",'420')
 [IntPtr]$reply=0
 if(![LumenArcEvents]::SendMessageTimeout((Get-IsolatedHostWindow),536,18,0,2,1000,[ref]$reply)){throw 'Resume failed'}
 $v=Wait-DisplayCount 2 $true
 if($v.power.discovery -eq $offline.power.discovery -or $v.power.status[1][3] -notmatch '7 分钟' -or $v.power.status[2][1] -notmatch '最佳性能'){throw 'Resume missed disabled sections'}
 $v=Invoke-LumenArcProbe @{SaveScreens=@($cfg,$offline.power.discovery)}
 if($v.msg -notmatch '列表已变化' -or ($v.cfg.power.screens.'screen-out' -join ',') -ne '33,25,22,15'){throw 'Deleted returned screen'}
 $cfg.power.unified=$true
 $null=Invoke-LumenArcProbe @{Save=$cfg}
 $v=Wait-DisplayCount 2 $true
 'PASS resume refreshes disabled sections and protects returning screen'
 $old=$v.power.discovery
 [IO.File]::WriteAllText("$d/mock-ac",'0')
 [IO.File]::WriteAllText("$d/mock-offline",'1')
 Send-DisplayNotification
 $v=Wait-DisplayCount 1 $false
 $stale=$v.cfg
 $stale.power.enabled[0]=$true
 $v=Invoke-LumenArcProbe @{SaveScreens=@($stale,$old)}
 if($v.cfg.power.enabled[0] -or $v.msg -notmatch '显示器列表已变化'){throw 'Accepted stale monitor data'}
 $v.cfg.power.enabled[2]=$true
 $null=Invoke-LumenArcProbe @{Save=$v.cfg}
 # Let a routine check see AC before the power status message arrives.
 $old=$v.power.discovery
 [IO.File]::WriteAllText("$d/mock-ac",'1')
 [IO.File]::WriteAllText("$d/mock-offline",'0')
 Send-DisplayNotification 26
 $v=Wait-DisplayCount 2 $true
 if($v.power.discovery -eq $old){throw 'Settings refresh published AC with stale screens'}
 Send-DisplayNotification 536
 $v=Wait-DisplayCount 2 $true
 'PASS settings notification before power message refreshes disabled brightness'
 if((Test-Path "$d/mock-screen-in") -or (Test-Path "$d/mock-screen-out")){throw 'Disabled brightness was written'}
 "PASS 6 device notifications with all disabled and mode only, stale save rejected"
 $v.cfg.power.enabled[2]=$false
 $v.cfg.plans[0].mode=1
 $v=Invoke-LumenArcProbe @{Save=$v.cfg}
 # Exercise the real WM_POWERBROADCAST path without a ScanPower command.
 $v.cfg.power.enabled[0]=$true
 $v.cfg.power.brightness=@(77,77,34,34)
 $null=Invoke-LumenArcProbe @{Save=$v.cfg}
 $deadline=[DateTime]::UtcNow.AddSeconds(4)
 while(!(Test-Path "$d/mock-screen-in") -and [DateTime]::UtcNow -lt $deadline){Start-Sleep -Milliseconds 40}
 if([IO.File]::ReadAllText("$d/mock-screen-in") -ne '77'){throw 'Initial AC brightness'}
 # An ordinary settings notification triggers the same refresh as a poll.
 # Do not use ScanPower here, as it explicitly advances the version.
 [IO.File]::WriteAllText("$d/mock-read-fail",'1')
 Send-DisplayNotification 26
 $v=Wait-DisplayCount 1 $true
 $old=$v.power.discovery
 $stale=$v.cfg
 $stale.power.unified=$false
 $stale.power.screens=@{'screen-in'=@(68,68,68,68)}
 [IO.File]::WriteAllText("$d/mock-read-fail",'0')
 Send-DisplayNotification 26
 $v=Wait-DisplayCount 2 $true
 if($v.power.discovery -eq $old){throw 'Ordinary refresh did not advance screen version'}
 $v=Invoke-LumenArcProbe @{SaveScreens=@($stale,$old)}
 if(!$v.cfg.power.unified -or $v.msg -notmatch '显示器列表已变化'){throw 'Stale screen list accepted after recovery'}
 "PASS ordinary read recovery invalidates older screen mappings"
 # Block the hardware worker and deliver both edges before the next read.
 [IO.File]::WriteAllText("$d/mock-screen-in",'51')
 Send-DisplayNotification 536
 $deadline=[DateTime]::UtcNow.AddSeconds(4)
 do {
   $v=Invoke-LumenArcProbe Get
   if([DateTime]::UtcNow -gt $deadline){throw 'Missing manual hold'}
 }while(!$v.state.power.seen.'screen-in'.held)
 [IO.File]::WriteAllText("$d/mock-timeout-delay-ms",'180')
 $v.cfg.power.enabled[1]=$true
 foreach($i in 0..2){$v.cfg.power.seconds[$i]=@(300,300,300,300)}
 $null=Invoke-LumenArcProbe @{Save=$v.cfg}
 $deadline=[DateTime]::UtcNow.AddSeconds(4)
 while(!(Test-Path "$d/mock-timeout-$('0'*32)-0-true")){
   if([DateTime]::UtcNow -gt $deadline){throw 'Expected slow timeout batch'}
   Start-Sleep -Milliseconds 10
 }
 [IO.File]::WriteAllText("$d/mock-ac",'0')
 Send-DisplayNotification 536
 Start-Sleep -Milliseconds 250
 [IO.File]::WriteAllText("$d/mock-ac",'1')
 Send-DisplayNotification 536
 if(Test-Path "$d/mock-timeout-$('0'*32)-2-false"){throw 'Missed slow batch interval'}
 do {
   $v=Invoke-LumenArcProbe Get
   if([DateTime]::UtcNow -gt $deadline){throw 'Supply round trip did not release hold'}
   Start-Sleep -Milliseconds 40
 }while(!$v.power.ac -or $v.state.power.seen.'screen-in'.held -or [IO.File]::ReadAllText("$d/mock-screen-in") -ne '77')
 [IO.File]::WriteAllText("$d/mock-timeout-delay-ms",'0')
 $v.cfg.power.enabled[1]=$false
 $null=Invoke-LumenArcProbe @{Save=$v.cfg}
 "PASS supply round trip during blocked worker released hold"
 [IO.File]::WriteAllText("$d/mock-ac",'0')
 Test-LumenArcEvent 536 18
 $deadline=[DateTime]::UtcNow.AddSeconds(4)
 while([IO.File]::ReadAllText("$d/mock-screen-in") -ne '34' -and [DateTime]::UtcNow -lt $deadline){Start-Sleep -Milliseconds 40}
 if([IO.File]::ReadAllText("$d/mock-screen-in") -ne '34'){throw 'Power event failed to apply battery brightness'}
 "PASS supply change through WM_POWERBROADCAST"
 [IO.File]::WriteAllText("$d/mock-screen-in",'51')
 $null=Invoke-LumenArcProbe ScanPower
 $deadline=[datetime]::UtcNow.AddSeconds(5)
 do {
   $v=Invoke-LumenArcProbe Get
   if([datetime]::UtcNow -gt $deadline){throw 'Expected DC hold'}
 } until($v.state.power.seen.'screen-in'.held)
 $lock=[IO.File]::Open("$d/power-guard.json",'Open','Read','None')
 try {
   [IO.File]::WriteAllText("$d/mock-ac",'1')
   Send-DisplayNotification 536
   $v=Wait-DisplayCount 2 $true
   if(!$v.power.faults[0] -or !$v.state.power.ac -or [IO.File]::ReadAllText("$d/mock-screen-in") -ne '51'){throw 'Unsafe guard failure'}
 } finally {$lock.Dispose()}
 [IO.File]::WriteAllText("$d/mock-ac",'0')
 Send-DisplayNotification 536
 $v=Wait-DisplayCount 2 $false
 if($v.power.faults[0] -or $v.state.power.seen.'screen-in'.held -or [IO.File]::ReadAllText("$d/mock-screen-in") -ne '34'){throw 'Lost supply round trip during guard lock'}
 'PASS guard lock blocks writes but preserves supply transitions'
 Test-LumenArcEvent 30 0
 Test-LumenArcEvent 26 0
 Test-LumenArcEvent 794 0
 # Re-register the notification icon on the isolated window only.
 $taskbarMessage=[LumenArcEvents]::RegisterWindowMessage('TaskbarCreated')
 if(!$taskbarMessage){throw 'No shell notification ID'}
 Test-LumenArcEvent $taskbarMessage 0
 if(!(Invoke-LumenArcProbe Check).tray){throw 'Tray registration failed'}
 "PASS simulated shell refresh"
 Stop-LumenArcHost
 $state=Get-Content "$d/state.json" -Raw|ConvertFrom-Json
 $state.geo=$true
 $state.attempt=[DateTimeOffset]::UtcNow.AddHours(-25).ToUnixTimeSeconds()
 [IO.File]::WriteAllText("$d/state.json",($state|ConvertTo-Json -Depth 10))
 [IO.File]::WriteAllText("$d/mock-position",'[40.71,-74.00]')
 Start-LumenArcHost
 $v=Invoke-LumenArcProbe Get
 if($v.state.cache[0][1] -ne -74){throw '24-hour refresh'}
 "PASS simulated 24-hour refresh"
 # Exercise the wire format directly, with no probe processes.
 $name=[IO.File]::ReadAllText("$d/pipe-name")
 $hostProcess.Refresh()
 $handles=$hostProcess.HandleCount
 $timer=[Diagnostics.Stopwatch]::StartNew()
 foreach($i in 1..500) {
   $client=[IO.Pipes.NamedPipeClientStream]::new('.',$name,[IO.Pipes.PipeDirection]::InOut,[IO.Pipes.PipeOptions]::Asynchronous)
   try {
    $client.Connect(2000)
    $client.Write([byte[]](5,0,0,0,34,71,101,116,34),0,9)
    $timeout=[Threading.CancellationTokenSource]::new(3000)
    $buf=[byte[]]::new(4)
    $client.ReadExactlyAsync($buf,0,4,$timeout.Token).AsTask().GetAwaiter().GetResult()|Out-Null
    $n=[BitConverter]::ToUInt32($buf)
    if(!$n -or $n -gt 65532){throw 'Bad frame'}
    $buf=[byte[]]::new($n)
    $client.ReadExactlyAsync($buf,0,$n,$timeout.Token).AsTask().GetAwaiter().GetResult()|Out-Null
    if(([Text.Encoding]::UTF8.GetString($buf)|ConvertFrom-Json).cfg.plans[0].mode -ne 1){throw "Bad response $i"}
    $timeout.Dispose()
   }finally{$client.Dispose()}
 }
 $timer.Stop()
 Start-Sleep -Milliseconds 300
 $hostProcess.Refresh()
 "PASS 500 IPC requests in $($timer.ElapsedMilliseconds)ms. Handles $handles -> $($hostProcess.HandleCount)"
 if($hostProcess.HandleCount -gt ($handles+8)){throw 'Excess handles'}
 "PASS $d"
}finally{try{Stop-LumenArcHost}finally{Restore-LumenArcTestDirectory}}
