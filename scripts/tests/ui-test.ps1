param([string]$Binary,[switch]$Support,[switch]$Reconnect,[switch]$P2,[switch]$P3,[switch]$Recovery)
$binaryPath=if ($Binary) { (Resolve-Path -LiteralPath $Binary -ErrorAction Stop).Path }
. "$PSScriptRoot/../common/test-host.ps1" -Suite ui
if ($binaryPath) { $exe=$binaryPath }
# Only post keys to this isolated UI. Never inject input into the global queue.
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class LumenArcWindow {
 [DllImport("kernel32.dll",SetLastError=true)] static extern bool K32GetProcessMemoryInfo(IntPtr process,[In,Out] long[] info,int size);
 public static long PrivateWS(IntPtr handle) {
   var c=new long[12]; c[0]=96;
   if(IntPtr.Size!=8 || !K32GetProcessMemoryInfo(handle,c,96)) throw new System.ComponentModel.Win32Exception();
   return c[10];
 }
 [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr w,IntPtr after,int x,int y,int width,int height,int flags);
 [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr w);
 [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll")] public static extern int GetWindowLongW(IntPtr h,int index);
 [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeoutW(IntPtr h,int msg,int w,int l,int flags,int timeout,out IntPtr result);
 [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr w,int mode);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string cls,string title);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr w,int m,int key,int flags);
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr w,out int p);
 [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr w,IntPtr dc,int flags);
 [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr w,out Rect rect);
 [DllImport("user32.dll")] public static extern uint MapVirtualKey(uint code,uint type);
 [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
 public struct Rect {public int x,y,width,height;}
}
"@
function Test-LumenArcWindow {
 $owner=0
 $null=[LumenArcWindow]::GetWindowThreadProcessId($window,[ref]$owner)
 if($owner -ne $ui.Id -or $ui.HasExited){throw 'UI handle mismatch'}
}
function Send-WindowKey([int]$Key){
 Test-LumenArcWindow
 $flags=[int](1 -bor ([LumenArcWindow]::MapVirtualKey($Key,0) -shl 16))
 if(![LumenArcWindow]::PostMessage($window,256,$Key,$flags)){throw 'keydown'}
 $null=[LumenArcWindow]::PostMessage($window,257,$Key,($flags -bor -1073741824))
 Start-Sleep -Milliseconds 85
}
function Send-WindowClick([double]$X,[double]$Y) {
 Test-LumenArcWindow
 $scale=[LumenArcWindow]::GetDpiForWindow($window)/96.0
 $loc=([int]($Y*$scale) -shl 16) -bor [int]($X*$scale)
 foreach($msg in 512,513,514) {
  if(![LumenArcWindow]::PostMessage($window,$msg,[int]($msg -eq 513),$loc)){throw "Mouse message $msg"}
  Start-Sleep -Milliseconds 45
 }
 Start-Sleep -Milliseconds 140
}
function Save-WindowImage($Name){
 Start-Sleep -Milliseconds 380
 Test-LumenArcWindow
 $ui.Refresh()
 [pscustomobject]@{
    View=$Name;PrivateWS=[LumenArcWindow]::PrivateWS($ui.Handle);Commit=$ui.PrivateMemorySize64
    TotalWS=$ui.WorkingSet64;Threads=$ui.Threads.Count;Handles=$ui.HandleCount
 }|Export-Csv -NoTypeInformation -Append "$d/views.csv"
 $rect=New-Object LumenArcWindow+Rect
 $null=[LumenArcWindow]::GetClientRect($window,[ref]$rect)
 $bitmap=[Drawing.Bitmap]::new($rect.width,$rect.height)
 $graphics=[Drawing.Graphics]::FromImage($bitmap)
 $dc=$graphics.GetHdc()
 try {$ok=[LumenArcWindow]::PrintWindow($window,$dc,3)}
 finally {$graphics.ReleaseHdc($dc);$graphics.Dispose()}
 try {
  if(!$ok -or $bitmap.GetPixel(10,10).B -eq 0){throw "Empty frame $Name"}
  $bitmap.Save("$d/$Name.png",[Drawing.Imaging.ImageFormat]::Png)
 } finally {$bitmap.Dispose()}
}
function Test-TrayHost {
 # Wait for IPC readiness before reading the tag on slow first launches.
 if(!(Invoke-LumenArcProbe Get).tray){throw 'Tray icon unavailable'}
 $tag=([IO.File]::ReadAllText("$d/pipe-name")).Split('.')[-1]
 $hostWindow=[LumenArcWindow]::FindWindow("LumenArc.Host.$tag","LumenArc.Host.$tag")
 $owner=0
 $null=[LumenArcWindow]::GetWindowThreadProcessId($hostWindow,[ref]$owner)
 if(!$tag.StartsWith('test-') -or !$hostWindow -or $owner -ne $hostProcess.Id){throw 'Wrong tray owner'}
 if([LumenArcWindow]::IsWindowVisible($hostWindow) -or !([LumenArcWindow]::GetWindowLongW($hostWindow,-20) -band 0x80)){throw 'Background host can appear on taskbar'}
 if([LumenArcWindow]::FindWindow("LumenArc.Taskbar.$tag",[NullString]::Value) -ne [IntPtr]::Zero){throw 'Obsolete proxy exists'}
}
function Test-WindowIcon($Handle) {
 [IntPtr]$icon=0
 if(![LumenArcWindow]::SendMessageTimeoutW($Handle,127,0,0,2,2000,[ref]$icon) -or !$icon){throw 'Missing WM_GETICON'}
}
function Start-TestWindow([switch]$Tray) {
 $tag=([IO.File]::ReadAllText("$d/pipe-name")).Split('.')[-1]
 $title="晨昏线 · LumenArc（隔离测试）$tag"
 $timer=[Diagnostics.Stopwatch]::StartNew()
 if($Tray){
    Test-TrayHost
    $hostWindow=[LumenArcWindow]::FindWindow("LumenArc.Host.$tag","LumenArc.Host.$tag")
    if(![LumenArcWindow]::PostMessage($hostWindow,32769,1,514)){throw 'Tray click callback'}
    $script:ui=$null
 }else{
    $script:ui=Start-Process $exe -ArgumentList '--settings' -WindowStyle Hidden -PassThru
 }
 do {
   Start-Sleep -Milliseconds 10
   if($ui){$ui.Refresh()}
   if(($ui -and $ui.HasExited) -or $timer.ElapsedMilliseconds -gt 5000){throw 'No window'}
   $script:window=[LumenArcWindow]::FindWindow([NullString]::Value,$title)
 } until ($window -ne 0)
 if($Tray){
   $owner=0
   $null=[LumenArcWindow]::GetWindowThreadProcessId($window,[ref]$owner)
   $script:ui=Get-Process -Id $owner
 }
 Test-LumenArcWindow
 "Window detected $($timer.ElapsedMilliseconds) ms"
 $null=[LumenArcWindow]::ShowWindowAsync($window,4)
 Test-TrayHost
 Test-WindowIcon $window
}
function Close-TestWindow {
 if($ui -and !$ui.HasExited){
   if($window){Test-LumenArcWindow; $null=[LumenArcWindow]::PostMessage($window,16,0,0)}
   if(!$ui.WaitForExit(3000)){throw 'UI did not close'}
 }
}
function Close-IsolatedWindow {
 if(!$ui -or $ui.HasExited){return}
 Test-LumenArcWindow
 if($ui.Path -ne $exe -or $env:LUMENARC_TEST_DIR -ne $d){throw 'Cleanup isolation mismatch'}
 $null=[LumenArcWindow]::PostMessage($window,16,0,0)
 if(!$ui.WaitForExit(1800)){
   # A failed input assertion can leave an unsaved test-only draft.
   Test-LumenArcWindow
   $ui.Kill()
   if(!$ui.WaitForExit(3000)){throw 'Test instance did not stop'}
 }
}
if($Support){
  # Seed the previous generation only. The new process writes current
  # samples alongside it, so the actual export contains both schemas.
  $legacy=Join-Path $d 'legacy-solume'
  $null=New-Item -ItemType Directory -Path $legacy -Force
  $row=[ordered]@{at=1740000000;pid=12;created_100ns=133850000000000000;cpu_100ns=1000;handles=88;private_ws=100;commit=110;total_ws=200;page=0;version=@(0,6,1);extra='drop-unknown'}
  $row|ConvertTo-Json -Compress|Set-Content "$legacy/host.previous.jsonl" -Encoding utf8NoBOM
  $row.version=@(0,7,0)
  $row.event='ui_close'
  $row|ConvertTo-Json -Compress|Set-Content "$legacy/ui.previous.jsonl" -Encoding utf8NoBOM
}
Start-LumenArcHost
$originalContext=[LumenArcWindow]::SetThreadDpiAwarenessContext(-4)
try {
 "Artifacts $d"
 Test-TrayHost
 if ($Recovery) {
   Start-TestWindow -Tray
   Start-Sleep -Milliseconds 450
   Save-WindowImage firstFrame
   # Leave a separate unsaved Windows plan. Only the application mode
   # should be updated when the delayed receipt reaches the overview.
   Send-WindowClick 70 151
   Send-WindowClick 745 240
   Save-WindowImage independentDraft
   Send-WindowClick 70 108
   $v = Invoke-LumenArcProbe Get
   if (($v.cfg.plans.mode -join '') -ne '00') { throw 'Draft unexpectedly persisted' }
   [IO.File]::WriteAllText("$d/mock-slow-command",'1')
   try {
     # A no-op save before the UI save takes the total past 2 x 2 seconds.
     $proc = [Diagnostics.ProcessStartInfo]::new($exe)
     $proc.UseShellExecute = $false
     $proc.CreateNoWindow = $true
     $proc.ArgumentList.Add('--probe')
     $proc.ArgumentList.Add((ConvertTo-Json -InputObject @{Save=$v.cfg} -Compress -Depth 10))
     $pending = [Diagnostics.Process]::Start($proc)
     Start-Sleep -Milliseconds 120
     Send-WindowClick 745 324
     if (!$pending.WaitForExit(5500) -or $pending.ExitCode -notin 0,2) { throw 'Queue setup failed' }
     # Allow two five-second polls, since the first may see a busy window.
     Start-Sleep -Milliseconds 7000
   } finally { [IO.File]::Move("$d/mock-slow-command","$d/normal") }
   $v = Invoke-LumenArcProbe Get
   if (($v.cfg.plans.mode -join '') -ne '10' -or $v.receipt.message -ne '已保存' -or
       ($v.receipt.id[0] -shr 32) -ne $ui.Id -or
       @(Select-String -LiteralPath "$d/lumenarc.log" -Pattern 'timed out waiting on channel').Count -lt 4) {
       throw 'Expected both the save and its first receipt query to time out'
   }
   Save-WindowImage confirmed
   Send-WindowClick 70 151
   Save-WindowImage draft
   Send-WindowClick 835 609
   $v = Invoke-LumenArcProbe Get
   if (($v.cfg.plans.mode -join '') -ne '11') { throw 'Lost confirmed mode or unrelated draft' }
   'PASS first frame, delayed mode confirmation and independent Windows draft'
   # No Save or Clear while permission is pending. An editor change alone
   # must invalidate the authorization, including the paired-paste path
   # checked with ClipboardItem in the Rust tests.
   [IO.File]::WriteAllText("$d/mock-permission",'1')
   [IO.File]::WriteAllText("$d/mock-position",'[44.5,123.1]')
   Send-WindowClick 70 193
   Send-WindowClick 320 256
   Send-WindowClick 292 435
   foreach ($key in 51,49,9,49,50,49) { Send-WindowKey $key }
   Start-Sleep -Milliseconds 3300
   $v = Invoke-LumenArcProbe Get
   if ($v.state.geo -or $v.state.cache -or $v.cfg.manual) { throw 'Stale location permission applied' }
   Send-WindowKey 13
   $v = Invoke-LumenArcProbe Get
   if (!$v.cfg.manual -or $v.cfg.manual[0] -ne 31 -or $v.cfg.manual[1] -ne 121) {
       throw 'Pending permission lost the unsubmitted coordinate draft'
   }
   Close-TestWindow
   'PASS coordinate edits alone cancel stale authorization without losing the draft'
   return
 }
 if ($P3) {
   # Keep report reads possible while the management window cannot append.
   $file = "$d/LumenArc-diagnostics.json"
   [IO.File]::WriteAllText("$d/ui.jsonl", '')
   $lock = [IO.File]::Open("$d/ui.jsonl", 'Open', 'Read', 'Read')
   try {
     Start-TestWindow -Tray
     Start-Sleep -Milliseconds 850
     Send-WindowClick 74 235
     Save-WindowImage uiSampleError
     Send-WindowClick 822 109
     $report = Get-Content -LiteralPath $file -Raw | ConvertFrom-Json
     if ($report.host_sample_error -ne $false -or !$report.ui_sample_error -or !$report.sample_error) {
       throw 'UI-only sampling failure missing from exported report'
     }
     $summary = & "$PSScriptRoot/../report.ps1" -Path $file
     if (!($summary -like '*host=False*ui=True*')) { throw 'Missing offline sampling warning' }
   } finally { $lock.Dispose() }
   Close-TestWindow
   [IO.File]::Move($file, "$d/failed-report.json")
   Start-TestWindow -Tray
   Start-Sleep -Milliseconds 850
   Send-WindowClick 74 235
   Send-WindowClick 822 109
   $report = Get-Content -LiteralPath $file -Raw | ConvertFrom-Json
   if ($report.sample_error -ne $false -or $report.host_sample_error -ne $false -or
       $report.ui_sample_error -ne $false -or !$report.'ui.jsonl'.Count) {
     throw 'Sampling did not recover'
   }
   Close-TestWindow
   'PASS B4 UI-only sampling failure, offline summary and recovery'
   return
 }
 if ($P2) {
   [IO.File]::WriteAllText("$d/mock-first-disconnect",'1')
   [IO.File]::WriteAllText("$d/mock-permission",'1')
   [IO.File]::WriteAllText("$d/mock-position",'[44.5,123.1]')
   foreach ($mode in 'button','poll') {
     Start-TestWindow -Tray
     Start-Sleep -Milliseconds 500
     Send-WindowClick 70 193
     Send-WindowClick 292 511
     $latitude = if ($mode -eq 'button') {31} else {32}
     foreach ($digit in "$latitude".ToCharArray()) { Send-WindowKey ([int]$digit) }
     Send-WindowKey 9
     foreach ($digit in '121'.ToCharArray()) { Send-WindowKey ([int]$digit) }
     Save-WindowImage "offline-$mode"
     if ($mode -eq 'button') {
       Send-WindowClick 825 104
       Start-Sleep -Milliseconds 500
     } else { Start-Sleep -Milliseconds 5400 }
     Save-WindowImage "online-$mode"
     $yGeo = if ($mode -eq 'button') { 256 } else { 275 }
     $yApply = if ($mode -eq 'button') { 506 } else { 525 }
     Send-WindowClick 320 $yGeo
     Send-WindowClick 289 $yApply
     Start-Sleep -Milliseconds 3250
     $v = Invoke-LumenArcProbe Get
     if ($v.cfg.manual[0] -ne $latitude -or $v.cfg.manual[1] -ne 121 -or $v.state.geo) {
        throw "First connection lost draft or stale permission applied ($mode)"
     }
     "PASS B2 $mode reconnect and B1 manual coordinates supersede pending permission"
     if ($mode -eq 'button') { Close-TestWindow }
   }
   Send-WindowClick 320 275
   Send-WindowClick 458 275
   Start-Sleep -Milliseconds 3250
   $v = Invoke-LumenArcProbe Get
   if ($v.state.geo -or $v.state.cache -or $v.cfg.manual[0] -ne 32 -or $v.state.status -ne '缓存已清除') {
       throw 'Stale permission after clear'
   }
   Send-WindowClick 320 275
   Start-Sleep -Milliseconds 3650
   $v = Invoke-LumenArcProbe Get
   if (!$v.state.geo -or $v.cfg.manual -or $v.state.cache[0][0] -ne 44.5) { throw 'Fresh permission ignored' }
   'PASS B1 clear cancels pending permission, new authorization works'
   Close-TestWindow
   return
 }
 Start-TestWindow -Tray
 Save-WindowImage overview
 if($Reconnect){
   Send-WindowClick 70 193
   Send-WindowClick 292 435
   Send-WindowKey 51
   Send-WindowKey 49
   Send-WindowKey 9
   foreach($key in 49,50,49){Send-WindowKey $key}
   Test-LumenArcWindow
   $tag=([IO.File]::ReadAllText("$d/pipe-name")).Split('.')[-1]
   $hwnd=[LumenArcWindow]::FindWindow("LumenArc.Host.$tag","LumenArc.Host.$tag")
   $owner=0
   $null=[LumenArcWindow]::GetWindowThreadProcessId($hwnd,[ref]$owner)
   if(!$tag.StartsWith('test-') -or $owner -ne $hostProcess.Id -or $hostProcess.Path -ne $exe){throw 'Isolation check'}
   $hostProcess.Kill()
   if(!$hostProcess.WaitForExit(3000)){throw 'Simulated host loss failed'}
   Start-Sleep -Milliseconds 7700
   Save-WindowImage disconnected
   Send-WindowClick 825 104
   Start-Sleep -Milliseconds 950
   $hwnd=[LumenArcWindow]::FindWindow("LumenArc.Host.$tag","LumenArc.Host.$tag")
   $owner=0
   $null=[LumenArcWindow]::GetWindowThreadProcessId($hwnd,[ref]$owner)
   if(!$owner -or (Get-Process -Id $owner).Path -ne $exe){throw 'Reconnect failed'}
   $hostProcess=Get-Process -Id $owner
   Save-WindowImage reconnected
   Send-WindowClick 289 506
   $v=Invoke-LumenArcProbe Get
   if($v.cfg.manual[0] -ne 31 -or $v.cfg.manual[1] -ne 121){throw 'Draft after host loss'}
   Test-TrayHost
   Close-TestWindow
   Test-TrayHost
   "PASS host loss, explicit reconnect, preserved drafts and tray recovery"
   return
 }
 if($Support){
   Send-WindowClick 74 235
   Save-WindowImage diagnostics
   [IO.File]::AppendAllText("$d/ui.jsonl","{bad-line-private-coordinate`n")
   Send-WindowClick 822 109
   $file="$d/LumenArc-diagnostics.json"
   $raw=Get-Content $file -Raw
   $report=$raw|ConvertFrom-Json
   if(!$report.'host.jsonl'.Count -or !$report.'ui.jsonl'.Count -or $report.skipped_rows -ne 1 -or $raw -match 'bad-line|manual|cache|latitude|longitude'){throw 'Unsafe diagnostic export'}
   if($report.version -ne '0.8.2' -or ($report.'host.previous.jsonl'[0].version -join '.') -ne '0.6.1' -or $report.'ui.previous.jsonl'[0].event -ne 'ui_close' -or $raw -match 'drop-unknown'){throw 'Historical diagnostic export'}
   $summary=& "$PSScriptRoot/../report.ps1" -Path $file -Details
   if(@($summary|Where-Object Process -in 'host','ui').Count -lt 4){throw 'Incomplete offline report'}
   'PASS mixed 0.6.1, 0.7.0 and 0.8.2 diagnostic export and offline analysis'
   Send-WindowClick 849 372
   if((Invoke-LumenArcProbe Get).cfg.sampling){throw 'Pause sampling'}
   Save-WindowImage disabled
   Send-WindowClick 715 109
   Save-WindowImage confirmClear
   Send-WindowClick 600 375
   if((Get-ChildItem "$d/*.jsonl") -or @(Get-ChildItem "$legacy/*.jsonl").Count -ne 2){throw 'Clear sampling'}
   Send-WindowClick 849 372
   if(!(Invoke-LumenArcProbe Get).cfg.sampling){throw 'Resume sampling'}
   if((Test-Path "$d/host.previous.jsonl") -or (Test-Path "$d/ui.previous.jsonl")){throw 'History resurfaced'}
   "PASS export, sample privacy, pause, clear and resume"
   Send-WindowClick 75 608
   Save-WindowImage preferences
   Send-WindowClick 285 381
   if(!(Test-Path "$d/LumenArc-backup.toml")){throw 'Export configuration'}
   if(Select-String -Path "$d/LumenArc-backup.toml" -Quiet -Pattern 'tray_only'){throw 'Obsolete field exported'}
   $v=Invoke-LumenArcProbe Get
   $v.cfg.appearance=2
   $null=Invoke-LumenArcProbe @{Save=$v.cfg}
   Close-TestWindow
   Start-Sleep -Milliseconds 400
   Test-TrayHost
   Start-TestWindow
   Start-Sleep -Milliseconds 400
   Send-WindowClick 75 608
   Send-WindowClick 399 381
   Save-WindowImage import
   Send-WindowClick 600 385
   if((Invoke-LumenArcProbe Get).cfg.appearance -ne 0 -or !(Test-Path "$d/before-import.toml")){throw 'Import configuration'}
   Close-TestWindow
   Test-TrayHost
   "PASS configuration roundtrip, import backup, tray-only background"
   return
 }
 # A command from outside the UI must invalidate the cached view.
 $null=Invoke-LumenArcProbe Pause
 Start-Sleep -Milliseconds 5200
 Save-WindowImage paused
 $before=[Drawing.Bitmap]::new("$d/overview.png")
 $after=[Drawing.Bitmap]::new("$d/paused.png")
 try {
   $changed=0
   foreach($x in ([int]($before.Width*0.80))..($before.Width-1)){
    foreach($y in 0..([int]($before.Height*0.10))){
     if($before.GetPixel($x,$y).ToArgb() -ne $after.GetPixel($x,$y).ToArgb()){$changed++}
    }
   }
   if($changed -lt 100){throw 'Pause not reflected in UI status'}
 }finally{$before.Dispose();$after.Dispose()}
 $null=Invoke-LumenArcProbe Resume
 Start-Sleep -Milliseconds 5200
 Save-WindowImage resumed
 "PASS external status refresh"
 $dup=Start-Process $exe -ArgumentList '--settings' -WindowStyle Hidden -PassThru
 if(!$dup.WaitForExit(3000)){throw 'Duplicate UI'}
 Send-WindowKey 9; Send-WindowKey 13
 Save-WindowImage schedule
 Send-WindowKey 9; Send-WindowKey 13
 Save-WindowImage location
 1..5|ForEach-Object {Send-WindowKey 9}
 foreach($key in 189,51,51,190,56,55,9,49,53,49,190,50,49,9,13){Send-WindowKey $key}
 Save-WindowImage coordinates
 $v=Invoke-LumenArcProbe Get
 if($v.cfg.manual[0] -ne -33.87 -or $v.cfg.manual[1] -ne 151.21){throw 'Coordinates input'}
 Send-WindowClick 528 454
 Send-WindowClick 292 454
 Send-WindowKey 57; Send-WindowKey 49
 Send-WindowClick 289 525
 Save-WindowImage invalidLatitude
 $v=Invoke-LumenArcProbe Get
 if($v.cfg.manual[0] -ne -33.87){throw 'Invalid latitude saved'}
 Send-WindowClick 88 608
 Save-WindowImage settings
 1..3|ForEach-Object {Send-WindowKey 9}
 Send-WindowKey 13
 Save-WindowImage dark
 $v=Invoke-LumenArcProbe Get
 if($v.cfg.appearance -ne 2){throw 'Appearance save'}
 # The invalid coordinate is a draft even after switching pages.
 $null=[LumenArcWindow]::PostMessage($window,16,0,0)
 Save-WindowImage unsaved
 Send-WindowKey 27
 Save-WindowImage cancelled
 Send-WindowClick 70 193
 Save-WindowImage draftAfterCancel
 Send-WindowClick 528 454
 Send-WindowClick 292 454
 Send-WindowKey 51
 Send-WindowKey 49
 Save-WindowImage amended
 Send-WindowClick 289 525
 Save-WindowImage submitted
 if((Invoke-LumenArcProbe Get).cfg.manual[0] -ne 31){throw 'Cancel close lost draft'}
 Close-TestWindow
 if($hostProcess.HasExited){throw 'Host exited with UI'}
 Start-TestWindow -Tray
 Save-WindowImage reopened
 # Existing keyboard traversal, then direct HH:mm editing using GPUI Kit.
 Send-WindowKey 9; Send-WindowKey 13
 1..5 | ForEach-Object {Send-WindowKey 9}
 Send-WindowKey 13
 Save-WindowImage fixedPlan
 foreach($key in 9,9,48,55,48,49){Send-WindowKey $key}
 Save-WindowImage timeEdited
 1..7 |ForEach-Object {Send-WindowKey 9}
 Send-WindowKey 13
 Save-WindowImage solar
 1..4|ForEach-Object {Send-WindowKey 9}
 Send-WindowKey 13
 Save-WindowImage saved
 $v=Invoke-LumenArcProbe Get
 if(($v.cfg.plans.mode -join '') -ne '12' -or $v.cfg.plans[0].times[0] -ne 421){throw 'Plan editing'}
 Send-WindowClick 852 168
 Save-WindowImage popup
 Send-WindowClick 786 333
 Save-WindowImage hour
 Send-WindowClick 870 333
 Save-WindowImage picked
 Send-WindowClick 818 399
 Save-WindowImage offset
 Send-WindowClick 835 609
 $v=Invoke-LumenArcProbe Get
 if($v.cfg.plans[1].offsets[0] -ne 1){throw 'Mouse step'}
 if($v.cfg.plans[0].times[0] -ne 483){throw "Picker expected 08:03, got $($v.cfg.plans[0].times[0]) minutes"}
 "PASS picker and offset step"
 Send-WindowClick 755 168
 foreach($key in 49,57,48,48){Send-WindowKey $key}
 Save-WindowImage conflict
 Send-WindowClick 835 609
 $v=Invoke-LumenArcProbe Get
 if($v.cfg.plans[0].times[0] -ne 483){throw 'Conflicting time saved'}
 Send-WindowClick 744 609
 Save-WindowImage reset
 Send-WindowClick 835 609
 $v=Invoke-LumenArcProbe Get
 if($v.cfg.plans[0].times[0] -ne 483){throw 'Draft restore'}
 "PASS coordinate and plan validation, restore"
 Close-TestWindow
 Test-TrayHost
 "PASS tray-only login, app icon, two tray opens and GPUI release"
 Start-TestWindow
 Save-WindowImage active
 $scale=[LumenArcWindow]::GetDpiForWindow($window)/96.0
 $null=[LumenArcWindow]::SetWindowPos($window,0,0,0,[int](700*$scale),[int](560*$scale),22)
 Save-WindowImage narrow
 Send-WindowKey 9; Send-WindowKey 13
 Save-WindowImage narrowPlan
 Test-LumenArcWindow
 # End only this test's GPUI child to simulate an abnormal exit.
 if($ui.Path -ne $exe){throw 'Unexpected executable'}
 $ui.Kill()
 if(!$ui.WaitForExit(3000)){throw 'Child exit timeout'}
 Test-TrayHost
 Start-TestWindow -Tray
 Test-LumenArcWindow
 # Visit location before schedule on a fresh process. Keep both drafts
 # alive while crossing pages, then verify the saved values via the host.
 Start-Sleep -Milliseconds 420
 Send-WindowClick 70 193
 Save-WindowImage locationFirst
 Send-WindowClick 528 454
 Send-WindowClick 292 454
 Send-WindowKey 51
 Send-WindowKey 50
 Send-WindowClick 70 151
 Send-WindowClick 818 399
 Send-WindowClick 70 193
 Send-WindowClick 289 525
 $v=Invoke-LumenArcProbe Get
 if($v.cfg.manual[0] -ne 32 -or $v.cfg.manual[1] -ne 151.21){throw 'Lost coordinate draft'}
 Send-WindowClick 70 151
 Send-WindowClick 835 609
 $v=Invoke-LumenArcProbe Get
 if($v.cfg.plans[1].offsets[0] -ne 2 -or $v.cfg.manual[0] -ne 32){throw 'Lost plan draft'}
 "PASS location-first lazy initialization and independent drafts"
 Stop-LumenArcHost
 if(!$ui.WaitForExit(3000) -or !$hostProcess.HasExited){throw 'Host quit cleanup'}
 "PASS direct open, compact render, crash recovery, tray callback and full exit"
 "PASS saved fixed + solar plans and time adjustment"
 "PASS keyboard, coordinates, appearance, singleton, release and reopen"
}finally{
 $null=[LumenArcWindow]::SetThreadDpiAwarenessContext($originalContext)
 try{Close-IsolatedWindow}finally{try{Stop-LumenArcHost}finally{Restore-LumenArcTestDirectory}}
}
