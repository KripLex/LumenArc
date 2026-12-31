param([string]$Binary,[string]$UpdateNext,[switch]$OnlineUpdate,[switch]$Adapters,[switch]$Peripherals,[switch]$RefreshRate,[switch]$SupplyOnly,[switch]$Safety,[switch]$Support,[switch]$Reconnect,[switch]$P2,[switch]$P3,[switch]$Recovery,[switch]$Power,[switch]$Dashboard,[switch]$DisplayChanges,[switch]$Interaction,[switch]$Uninstall)
$binaryPath=if ($Binary) { (Resolve-Path -LiteralPath $Binary -ErrorAction Stop).Path }
. "$PSScriptRoot/../common/test-host.ps1" -Suite ui
. "$PSScriptRoot/../common/test-artifact.ps1"
if ($binaryPath) { $exe=$binaryPath }
# Only post keys to this isolated UI. Never inject input into the global queue.
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class LumenArcWindow {
 [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr w,int attr,out int val,int size);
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
 public struct Point {public int x,y;}
 [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr w,ref Point point);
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
# Geometry is reported in logical pixels by the running isolated GPUI frame.
# Never invoke actions directly: exercise real hit testing and focus.
function Get-TestControl([string]$Name) {
 $timer=[Diagnostics.Stopwatch]::StartNew()
 do {
   Test-LumenArcWindow
   try {
     $frame=Get-Content -LiteralPath "$d/ui-layout.json" -Raw |ConvertFrom-Json -AsHashtable
     if($frame[0] -eq $ui.Id -and $frame[1].Contains($Name)){return $frame[1][$Name]}
   } catch [IO.IOException] {}
   Start-Sleep -Milliseconds 50
 } while($timer.ElapsedMilliseconds -lt 3000)
 throw "Missing GPUI control '$Name' in $d/ui-layout.json"
}
function Send-ControlClick([string]$Name,[double]$XRatio=0.5,[double]$YRatio=0.5){
 $x,$y,$width,$height=Get-TestControl $Name
 $client=New-Object LumenArcWindow+Rect
 $null=[LumenArcWindow]::GetClientRect($window,[ref]$client)
 $scale=[LumenArcWindow]::GetDpiForWindow($window)/96.0
 $py=$y+$height*$YRatio
 # Wheel coordinates are physical screen pixels. Keep the pointer in the
 # content pane and re-read layout after each scroll (including long lists).
 $bottom=$client.height/$scale
 if($Name -in '移除','全部移除','统一亮度','启用计划'){$bottom-=75}
 if($py -lt 0 -or $py -ge $bottom){
   $pt=New-Object LumenArcWindow+Point
   $pt.x=[int]($client.width*0.7)
   $pt.y=[int]($client.height*0.5)
   if(![LumenArcWindow]::ClientToScreen($window,[ref]$pt)){throw 'Cannot locate content pane'}
   $loc=($pt.y -shl 16) -bor ($pt.x -band 65535)
   for($attempt=0;$attempt -lt 40;$attempt++){
     $delta=if($py -lt 0){120}elseif($py -ge $bottom){-120}else{break}
     Test-LumenArcWindow
     if(![LumenArcWindow]::PostMessage($window,522,($delta -shl 16),$loc)){throw 'Content scroll failed'}
     Start-Sleep -Milliseconds 95
     $x,$y,$width,$height=Get-TestControl $Name
     $py=$y+$height*$YRatio
   }
 }
 $px=$x+$width*$XRatio
 if($px -lt 0 -or $py -lt 0 -or $px*$scale -ge $client.width -or $py -ge $bottom){throw "Control '$Name' outside viewport at $px,$py"}
 Send-WindowClick $px $py
}
function Save-WindowImage($Name){
 Start-Sleep -Milliseconds 380
 Test-LumenArcWindow
 $ui.Refresh()
 [pscustomobject]@{
    View=$Name;PrivateWS=[LumenArcWindow]::PrivateWS($ui.Handle);Commit=$ui.PrivateMemorySize64
    TotalWS=$ui.WorkingSet64;Threads=$ui.Threads.Count;Handles=$ui.HandleCount
 }|Export-Csv -NoTypeInformation -Append "$d/views.csv.tmp"
 $rect=New-Object LumenArcWindow+Rect
 $null=[LumenArcWindow]::GetClientRect($window,[ref]$rect)
 $bitmap=[Drawing.Bitmap]::new($rect.width,$rect.height)
 $graphics=[Drawing.Graphics]::FromImage($bitmap)
 $dc=$graphics.GetHdc()
 try {$ok=[LumenArcWindow]::PrintWindow($window,$dc,3)}
 finally {$graphics.ReleaseHdc($dc);$graphics.Dispose()}
 try {
  if(!$ok -or $bitmap.GetPixel(10,10).B -eq 0){throw "Empty frame $Name"}
  $bitmap.Save("$d/$Name.png.tmp",[Drawing.Imaging.ImageFormat]::Png)
  Publish-LumenArcTestArtifact "$d/$Name.png"
 } finally {$bitmap.Dispose()}
}
function Wait-Backdrop([int]$Expected) {
 Test-LumenArcWindow
 $timer=[Diagnostics.Stopwatch]::StartNew()
 do {
   [int]$actual=0
   if ([LumenArcWindow]::DwmGetWindowAttribute($window,38,[ref]$actual,4) -ne 0) {throw 'Cannot read DWM backdrop'}
   if ($actual -eq $Expected) {return $timer.ElapsedMilliseconds}
   Start-Sleep -Milliseconds 20
 } while ($timer.ElapsedMilliseconds -lt 1500)
 throw "Expected backdrop $Expected, got $actual while idle"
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
function Start-TestWindow([switch]$Tray,[int]$Section=-1) {
 [IO.File]::WriteAllText("$d/capture-layout",'1')
 if($Section -ge 0){$Tray=$true}
 $tag=([IO.File]::ReadAllText("$d/pipe-name")).Split('.')[-1]
 $title="晨昏线 · LumenArc（隔离测试）$tag"
 $timer=[Diagnostics.Stopwatch]::StartNew()
 if($Tray){
    Test-TrayHost
    $hostWindow=[LumenArcWindow]::FindWindow("LumenArc.Host.$tag","LumenArc.Host.$tag")
    if ($Section -ge 0) {
       $null=Invoke-LumenArcProbe @{ShowSection=$Section}
    } elseif(![LumenArcWindow]::PostMessage($hostWindow,32769,1,514)){throw 'Tray click callback'}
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
if($UpdateNext){
  $new=(Get-Item $UpdateNext).VersionInfo.ProductVersion
  if([version]$new -le [version](Get-Item $exe).VersionInfo.ProductVersion){throw 'Need a newer test build'}
  $app=(New-Item -ItemType Directory "$d/app" -Force).FullName
  $release=(New-Item -ItemType Directory "$d/mock-release").FullName
  Copy-Item $exe "$app/LumenArc.exe"
  $exe="$app\LumenArc.exe"
  if($OnlineUpdate){
    [IO.File]::WriteAllText("$d/test-online-update",'1')
    [IO.File]::WriteAllText("$d/test-interrupt-download",'1')
    [IO.File]::WriteAllText("$d/test-download-timeout",'1')
  }else{Copy-Item $UpdateNext "$release/LumenArc.exe"}
  $expected=(Get-FileHash $UpdateNext).Hash
  if(!$OnlineUpdate){"$expected  LumenArc.exe" | Set-Content "$release/SHA256SUMS.txt"}
  @{automatic=$false;latest=$new;checked=1797856416;checking=$false;failed=$false} | ConvertTo-Json | Set-Content "$d/updates.json"
}
if($Adapters){
  $root=(New-Item -ItemType Directory "$d/devices" -Force).FullName
  Copy-Item "$PSScriptRoot/../../docs/adapters/mouse-demo" $root -Recurse
  & rustc --edition 2024 "$root/mouse-demo/adapter.rs" -o "$root/mouse-demo/adapter.exe"
  if($LASTEXITCODE){throw 'Mock adapter build failed'}
}
if($Peripherals){
  $null=New-Item -ItemType Directory -Path $d -Force
  [IO.File]::WriteAllText("$d/mock-peripherals","1")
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
 if($Uninstall){
   # Compile the production script against this isolated host's actual mutexes.
   $tag=([IO.File]::ReadAllText("$d/pipe-name")).Split('.')[-1]
   if($tag -notmatch '^test-[0-9a-f]{16}$'){throw 'Invalid test instance'}
   Stop-LumenArcHost
   $root=(Resolve-Path "$PSScriptRoot/../..").Path
   $compiler="$root/target/inno-tools/compiler/ISCC.exe"
   $id="LumenArcCheck-$([guid]::NewGuid())"
   $key="HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\${id}_is1"
   $stage=(New-Item -ItemType Directory "$d/stage").FullName
   $app="$d\安装 目录"
   $portable=$exe
   $version=(Get-Item $exe).VersionInfo.ProductVersion
   Copy-Item $exe "$stage/LumenArc.exe"
   Copy-Item "$root/dist/LumenArc.ico" $stage
   foreach($name in 'LICENSE','NOTICE','LICENSE-LUCIDE','LumenArc-source.zip'){
     [IO.File]::WriteAllText("$stage/$name",'isolated fixture')
   }
   $iss=[IO.File]::ReadAllText("$root/scripts/release/LumenArc.iss")
   $iss=$iss.Replace('AppId=KripLex.LumenArc',"AppId=$id").Replace('Software\Microsoft\Windows\CurrentVersion\Run',"Software\$id")
   $iss=$iss.Replace('.false',".$tag").Replace('{userprograms}',"$d\Menu").Replace('{userdesktop}',"$d\Desktop")
   $defaultApp="$d\Default"
   $iss=$iss.Replace('{localappdata}\Programs\LumenArc',$defaultApp)
   if(!$iss.Contains("AppId=$id") -or !$iss.Contains("DefaultDirName=$defaultApp") -or !$iss.Contains("DisableDirPage=auto") -or
      !$iss.Contains("Local\Solume.Host.$tag") -or !$iss.Contains('#define RunKey "Software\'+$id+'"') -or
      $iss -match '\{userdesktop\}|\{userprograms\}|\{localappdata\}|\.false' -or (Test-Path $key)){throw 'Isolation check failed'}
   [IO.File]::WriteAllText("$stage/check.iss",$iss.Replace('lzma2/max','zip/1'))
   & $compiler --no-signing --no-ide-signtools --quiet-progress "--define=AppVersion=$version" "--output-dir=$d" --output-filename=check "$stage/check.iss"
   if($LASTEXITCODE){throw 'Test compilation failed'}
   function Invoke-TestSetup($path,$name){
     $options='/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /LOG="'+$d+'\'+$name+'.log"'
     if($name -like 'install-*'){$options+=' /DIR="'+$app+'"'}
     $p=Start-Process -FilePath $path -ArgumentList $options -WindowStyle Hidden -Wait -PassThru
     $p.ExitCode
   }
   $exe="$app\LumenArc.exe"
   $remove="$app\unins000.exe"
   try {
     foreach($case in 'tray','panel','draft','portable'){
       if((Invoke-TestSetup "$d/check.exe" "install-$case") -ne 0 -or !(Test-Path $key) -or
          (Get-FileHash $exe).Hash -ne (Get-FileHash $portable).Hash){throw 'Test setup failed'}
       if($case -eq 'tray'){
         if((Invoke-TestSetup "$d/check.exe" upgrade) -ne 0 -or (Test-Path $defaultApp) -or
             (Get-ItemProperty $key).InstallLocation.TrimEnd('\') -ne $app){throw 'Upgrade lost selected directory'}
         'PASS custom installation path and in-place upgrade'
       }
       if($case -eq 'portable'){$exe=$portable}
       Start-LumenArcHost
       Test-TrayHost
       if($case -in 'panel','draft'){
         Start-TestWindow
         Start-Sleep -Milliseconds 650
       }
       if($case -eq 'draft'){
         Send-ControlClick nav-颜色模式
         Send-ControlClick mode-0-1
         # Cancel the app's unsaved-draft prompt while silent uninstall waits.
         $p=Start-Process $remove -ArgumentList '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -PassThru -WindowStyle Hidden
         Start-Sleep -Milliseconds 1700
         Save-WindowImage uninstallDraft
         Send-WindowKey 27
         if(!$p.WaitForExit(30000) -or !$p.ExitCode -or $ui.HasExited -or $hostProcess.HasExited -or !(Test-Path $exe)){throw 'Draft was discarded'}
         Send-ControlClick 还原
         'PASS draft cancellation preserves the UI and installation'
       }
       $code=Invoke-TestSetup $remove "uninstall-$case"
       if($case -eq 'portable'){
         if(!$code -or $hostProcess.HasExited -or !(Test-Path $key)){throw 'Portable copy was affected'}
         Stop-LumenArcHost
         $exe="$app\LumenArc.exe"
         $code=Invoke-TestSetup $remove cleanup
       }
       if($code -or !$hostProcess.WaitForExit(3000) -or ($ui -and !$ui.HasExited) -or (Test-Path $key) -or (Test-Path $exe) -or !(Test-Path "$d/config.toml")){throw "Uninstall failed: $case ($code)"}
       "PASS uninstall $case"
     }
   } finally {
     Close-IsolatedWindow
     Stop-LumenArcHost
     if((Test-Path $key) -and (Test-Path $remove)){$null=Invoke-TestSetup $remove cleanup}
   }
   return
 }
 if($UpdateNext){
   Start-TestWindow
   Start-Sleep -Milliseconds 650
   Send-ControlClick nav-设置
   Save-WindowImage update
   Send-ControlClick 立即更新
   Save-WindowImage update-confirm
   Send-WindowKey 27
   if(Get-ChildItem $app -Force -Filter '.lumenarc-update-*'){throw 'Updating without confirmation'}
   Send-ControlClick 立即更新
   Send-WindowKey 13
   if($OnlineUpdate){
     function Wait-UpdateLog([string]$Pattern){
       $timer=[Diagnostics.Stopwatch]::StartNew()
       while(!(Select-String "$d/lumenarc.log" -Quiet -Pattern $Pattern)){
         if($ui.HasExited -or $timer.Elapsed.TotalSeconds -gt 90){throw "Missing update event $Pattern"}
         Start-Sleep -Milliseconds 60
       }
     }
     Wait-UpdateLog '未完成：更新包下载失败'
     Save-WindowImage update-failed
     if(@(Select-String "$d/lumenarc.log" -Pattern 'LumenArc.exe 第.*失败.*12002').Count -ne 4 -or
        (Get-ChildItem $app -Force -Filter '.lumenarc-update-*') -or
        (Get-FileHash $exe).Hash -ne (Get-FileHash $binaryPath).Hash){throw 'Retry limit or cleanup'}
     Remove-Item -LiteralPath "$d/test-download-timeout"
     Send-ControlClick 重新下载
     Send-WindowKey 13
     Wait-UpdateLog '测试：已接收部分更新包'
     Save-WindowImage update-progress
     Wait-UpdateLog '模拟中断'
     Save-WindowImage update-retry
   }
   if(!$ui.WaitForExit(120000)){Save-WindowImage handoff-error;throw 'Update handoff timed out'}
   for($i=0;$i -lt 750 -and !(Test-Path "$d/update-result.txt");$i++){Start-Sleep -Milliseconds 100}
   Start-Sleep -Seconds 1
   if((Get-Content "$d/update-result.txt" -Raw) -ne '更新成功' -or (Get-FileHash $exe).Hash -ne $expected){throw 'Update failed'}
   $tag=([IO.File]::ReadAllText("$d/pipe-name")).Split('.')[-1]
   $newOwner=0
   $null=[LumenArcWindow]::GetWindowThreadProcessId([LumenArcWindow]::FindWindow("LumenArc.Host.$tag","LumenArc.Host.$tag"),[ref]$newOwner)
   if(!$newOwner -or $newOwner -eq $hostProcess.Id -or (Get-Process -Id $newOwner).Path -ne $exe){throw 'Expected a new isolated host'}
   $hostProcess=Get-Process -Id $newOwner
   Test-TrayHost
   if(!(Invoke-LumenArcProbe Get).started){throw 'Missing new host'}
   if($OnlineUpdate){
     $log=Get-Content "$d/lumenarc.log" -Raw
     if($log -notmatch '模拟中断' -or $log -notmatch 'HTTP (206|200) 请求起点=[1-9]' -or $log -match 'https://'){throw 'Missing retry or signed URL in log'}
     'PASS online interrupted download and retry'
   }
   'PASS settings update, cancel, confirm, restart and tray'
   return
 }
 if ($Interaction) {
   function Start-QueuedRefresh {
     # Hold the isolated host briefly so the next UI action overlaps the reply.
     $cfg=(Invoke-LumenArcProbe Get).cfg
     [IO.File]::WriteAllText("$d/mock-slow-command",'1')
     $info=[Diagnostics.ProcessStartInfo]::new($exe)
     $info.UseShellExecute=$false
     $info.CreateNoWindow=$true
     $info.ArgumentList.Add('--probe')
     $info.ArgumentList.Add((ConvertTo-Json -InputObject @{Save=$cfg} -Compress -Depth 14))
     $script:queued=[Diagnostics.Process]::Start($info)
     Start-Sleep -Milliseconds 900
     Send-WindowKey 116
   }
   function Wait-QueuedRefresh {
     if(!$queued.WaitForExit(5000) -or $queued.ExitCode -notin 0,2){throw 'Slow command failed'}
     [IO.File]::Move("$d/mock-slow-command","$d/normal-$([guid]::NewGuid())")
     Start-Sleep -Milliseconds 750
   }
   Start-TestWindow
   Start-Sleep -Milliseconds 900
   1..8 | ForEach-Object {Send-WindowKey 9}
   foreach($paused in $true,$false){
     Send-WindowKey 13
     Start-Sleep -Milliseconds 450
     if((Invoke-LumenArcProbe Get).state.paused -ne $paused){throw 'Pause toggle lost focus'}
   }
   'PASS F04 Enter toggles pause twice'
   Send-ControlClick nav-颜色模式
   Send-ControlClick mode-0-1
   Send-ControlClick time-0 0.89
   # Default 07:00. Change hour, switch columns, change minute, confirm.
   foreach($key in 27,13,9,40,37,40,39,13){Send-WindowKey $key}
   Save-WindowImage clockResult
   # Closing the owner with an open picker must restore the trigger, not a hidden column.
   Send-ControlClick time-0 0.89
   Test-LumenArcWindow
   $null=[LumenArcWindow]::PostMessage($window,16,0,0)
   Start-Sleep -Milliseconds 400
   Send-WindowKey 9
   Send-WindowKey 9
   Save-WindowImage confirmCancel
   # Cancel, reopen by keyboard, step the minute, then dismiss only the picker.
   foreach($key in 13,13,39,40,27){Send-WindowKey $key}
   Send-ControlClick 保存计划
   if((Invoke-LumenArcProbe Get).cfg.plans[0].times[0] -ne 482){throw 'Clock edit or modal Tab loop failed'}
   'PASS F02 B01 saved 08:02 after modal cancellation and keyboard reopen'
   Send-ControlClick nav-显示参数
   Send-ControlClick 屏幕刷新率
   Start-Sleep -Milliseconds 650
   $seq=(Invoke-LumenArcProbe Get).receipt.id[0]
   Start-QueuedRefresh
   1..4 | ForEach-Object {Send-WindowKey 116}
   Wait-QueuedRefresh
   if((Invoke-LumenArcProbe Get).receipt.id[0] -ne ($seq+1)){throw 'Repeated display scans'}
   'PASS F05 five F5 presses issued one scan'
   Send-ControlClick nav-设置
   [IO.File]::WriteAllText("$d/mock-slow-transfer",'1')
   Start-QueuedRefresh
   Send-ControlClick 导出配置
   Wait-QueuedRefresh
   Start-Sleep -Milliseconds 1250
   if(!(Test-Path "$d/LumenArc-backup.toml")){throw 'Missing export'}
   $null=Invoke-LumenArcProbe Pause
   Start-Sleep -Milliseconds 5600
   Save-WindowImage afterTransfer
   Send-ControlClick 恢复自动化
   if((Invoke-LumenArcProbe Get).state.paused){throw 'Polling stalled after export'}
   'PASS F01 exported, observed external pause and resumed'
   Send-ControlClick nav-位置
   [IO.File]::WriteAllText("$d/mock-permission",'1')
   [IO.File]::WriteAllText("$d/mock-position",'[44.5,123.1]')
   Start-QueuedRefresh
   Send-ControlClick '使用 Windows 定位'
   Wait-QueuedRefresh
   Start-Sleep -Milliseconds 2400
   $v=Invoke-LumenArcProbe Get
   if(!$v.state.geo -or !$v.state.cache -or $v.state.cache[0][0] -ne 44.5){throw 'Refresh cancelled new permission'}
   'PASS F03 new permission survives earlier refresh'
   Close-TestWindow
   $null=Invoke-LumenArcProbe Clear
   Start-TestWindow
   Start-Sleep -Milliseconds 900
   Send-ControlClick nav-位置
   Send-ControlClick '使用 Windows 定位'
   Send-WindowKey 116
   Start-Sleep -Milliseconds 4200
   $v=Invoke-LumenArcProbe Get
   if(!$v.state.geo -or !$v.state.cache){throw 'Later refresh cancelled permission'}
   'PASS F03 pending permission survives later refresh'
   Close-TestWindow
   return
 }
 if ($Safety) {
   function Get-SafetySnapshot {
     Start-Sleep -Milliseconds 700
     Invoke-LumenArcProbe Get
   }
   $null=Invoke-LumenArcProbe ReviewSafety
   $v=Get-SafetySnapshot
   if(!$v.safety.confirm_low -or !$v.safety.verified_only -or $v.safety.seconds -ne 15){throw 'Safety defaults'}
   $null=Invoke-LumenArcProbe @{Safety=@{seconds=30;confirm_low=$true;verified_only=$true}}
   $null=Invoke-LumenArcProbe @{Safety=@{seconds=0;confirm_low=$false;verified_only=$false}}
   $v=Get-SafetySnapshot
   if($v.safety.seconds -ne 30){throw 'Timeout validation'}
   $null=Invoke-LumenArcProbe @{TestLow=@('screen-in',$v.power.discovery,5)}
   $v=Get-SafetySnapshot
   if([IO.File]::ReadAllText("$d/mock-screen-in") -ne '70' -or $v.power.verified_low.'screen-in' -contains 5){throw 'Low level rollback'}
   [IO.File]::WriteAllText("$d/mock-brightness-keep",'1')
   $null=Invoke-LumenArcProbe @{TestLow=@('screen-in',$v.power.discovery,5)}
   $v=Get-SafetySnapshot
   if($v.power.verified_low.'screen-in' -notcontains 5 -or $v.power.verified_low.'screen-out' -contains 5){throw 'Independent low level verification'}
   Remove-Item -LiteralPath "$d/mock-brightness-keep"
   $null=Invoke-LumenArcProbe @{RestorePower=0}
   $v=Get-SafetySnapshot
   if($v.power.brightness[0] -ne 70){throw 'Original brightness backup'}
   Stop-LumenArcHost
   Start-LumenArcHost
   $null=Invoke-LumenArcProbe ReviewSafety
   $v=Get-SafetySnapshot
   if($v.safety.seconds -ne 30 -or $v.power.verified_low.'screen-in' -notcontains 5){throw 'Restart lost verification'}
   $cfg=$v.cfg
   $cfg.power.brightness=@(5,5,5,5)
   $cfg.power.enabled[0]=$true
   $null=Invoke-LumenArcProbe @{Save=$cfg}
   $v=Get-SafetySnapshot
   if(($v.power.brightness -join ',') -ne '5,70'){throw 'Automatic low level gating'}
   $null=Invoke-LumenArcProbe @{RestorePower=0}
   $v=Get-SafetySnapshot
   $null=Invoke-LumenArcProbe @{ForgetLow=@('screen-in',$v.power.discovery)}
   $v=Get-SafetySnapshot
   if($v.power.verified_low.'screen-in' -contains 5){throw 'Reset verification'}
   Start-TestWindow
   Start-Sleep -Milliseconds 500
   Send-ControlClick nav-设置
   Save-WindowImage safety
   Send-WindowClick 816 445
   $scale=[LumenArcWindow]::GetDpiForWindow($window)/96.0
   $null=[LumenArcWindow]::SetWindowPos($window,0,0,0,[int](920*$scale),[int](1160*$scale),22)
   Start-Sleep -Milliseconds 600
   Save-WindowImage verification
   Close-TestWindow
   'PASS safety defaults, timeout, rollback, backup, per-screen opt-in, restart, gating and reset'
   return
 }
 if ($SupplyOnly) {
   Start-TestWindow
   Start-Sleep -Milliseconds 800
   Send-ControlClick nav-显示参数
   Start-Sleep -Milliseconds 500
   Send-ControlClick 屏幕刷新率
   Start-Sleep -Milliseconds 600
   Send-ControlClick 供电状态
   Save-WindowImage supplyDraft
   $v=Invoke-LumenArcProbe Get
   if($v.cfg.manual -or $v.state.cache){throw 'Unexpected location'}
   Send-ControlClick 保存本页
   Start-Sleep -Milliseconds 650
   Test-LumenArcWindow
   if((Invoke-LumenArcProbe Get).display.monitors[0].rule.plan.mode -ne 3){throw 'Supply plan was not saved'}
   Close-TestWindow
   'PASS supply-only save without location'
   return
 }
 if ($RefreshRate) {
   function Wait-RefreshIdle {
     for($j=0;$j -lt 40;$j++){
       $view=Invoke-LumenArcProbe Get
       if(!$view.display.busy){return $view.display}
       Start-Sleep -Milliseconds 75
     }
     throw 'Refresh worker timeout'
   }
   function Invoke-RefreshAction($command){
     $null=Invoke-LumenArcProbe @{Display=$command}
     Wait-RefreshIdle
   }
   $s=Invoke-RefreshAction 'Scan'
   if($s.monitors.Count -ne 2){throw 'Monitor scan'}
   if(($s.monitors[0].verified -join ',') -ne '120000' -or ($s.monitors[1].verified -join ',') -ne '120000'){throw 'Current rate not verified on scan'}
   $s=Invoke-RefreshAction @{Apply=@('mock-0',120000,60000)}
   if($s.monitors[0].mhz -ne 120000 -or ($s.monitors[0].verified -join ',') -ne '120000'){throw 'Trial timeout'}
   [IO.File]::WriteAllText("$d/mock-refresh-keep","1")
   $s=Invoke-RefreshAction @{Apply=@('mock-0',120000,60000)}
   if($s.monitors[0].mhz -ne 60000 -or $s.monitors[0].verified -notcontains 60000){throw 'Explicit trial confirmation'}
   Remove-Item -LiteralPath "$d/mock-refresh-keep"
   $s=Invoke-RefreshAction @{Apply=@('mock-0',60000,120000)}
   if($s.monitors[0].mhz -ne 120000){throw 'Original rate prompted again'}
   $s=Invoke-RefreshAction @{Apply=@('mock-0',120000,60000)}
   if($s.monitors[0].mhz -ne 60000 -or $s.monitors[1].verified -contains 60000){throw 'Per-screen verification'}
   $rule=@{plan=@{mode=3;times=@(420,1140);offsets=@(0,0)};rates=@(@(120000,120000),@(59940,60000))}
   $s=Invoke-RefreshAction @{Save=@('mock-0',$rule)}
   if($s.monitors[0].rule.plan.mode -ne 0){throw 'Unverified fractional rate'}
   $rule.rates[1][0]=60000
   $s=Invoke-RefreshAction @{Save=@('mock-0',$rule)}
   if($s.monitors[0].mhz -ne 120000){throw 'AC rate'}
   $null=Invoke-LumenArcProbe Pause
   [IO.File]::WriteAllText("$d/mock-ac","0")
   $s=Invoke-RefreshAction 'Scan'
   if($s.monitors[0].mhz -ne 120000){throw 'Paused'}
   $null=Invoke-LumenArcProbe Resume
   $s=Wait-RefreshIdle
   if($s.monitors[0].mhz -ne 60000 -or $s.monitors[1].mhz -ne 120000){throw 'Battery rate'}
   $s=Invoke-RefreshAction @{Apply=@('mock-0',60000,120000)}
   Stop-LumenArcHost
   [IO.File]::WriteAllText("$d/mock-0","60000")
   Start-LumenArcHost
   $s=Wait-RefreshIdle
   if(!$s.monitors[0].held -or $s.monitors[0].mhz -ne 120000){throw 'Hold across restart'}
   [IO.File]::WriteAllText("$d/mock-ac","1")
   $s=Invoke-RefreshAction 'Scan'
   if($s.monitors[0].held){throw 'Supply boundary'}
   Start-TestWindow -Section 1
   Start-Sleep -Milliseconds 650
   Send-ControlClick 屏幕刷新率
   Start-Sleep -Milliseconds 500
   Save-WindowImage refresh
   Send-ControlClick 日出日落
   $null=Get-TestControl 设置位置
   # Include both day/night rows in the no-location screenshot.
   Test-LumenArcWindow
   $scale=[LumenArcWindow]::GetDpiForWindow($window)/96.0
   $null=[LumenArcWindow]::SetWindowPos($window,0,0,0,[int](920*$scale),[int](900*$scale),22)
   Save-WindowImage refresh-no-location
   Send-ControlClick 撤销更改
   Close-TestWindow
   [IO.File]::WriteAllText("$d/mock-ac","0")
   $s=Invoke-RefreshAction 'Scan'
   if($s.monitors[0].mhz -ne 60000){throw 'Unplug'}
   $s=Invoke-RefreshAction @{Restore='mock-0'}
   if($s.monitors[0].mhz -ne 120000 -or $s.monitors[0].rule.plan.mode -ne 0){throw 'Restore'}
   $s=Invoke-RefreshAction @{Forget='mock-0'}
   if(($s.monitors[0].verified -join ',') -ne '120000'){throw 'Verification reset failed'}
   $s=Invoke-RefreshAction @{Apply=@('mock-0',120000,60000)}
   if($s.monitors[0].mhz -ne 120000){throw 'Forgotten rate did not prompt again'}
   'PASS refresh rate, confirmation, verified modes, power source, pause, restart, hold, restore'
   return
 }
 if($Adapters){
   function Get-CommunityMouse { (Invoke-LumenArcProbe Get).adapters.cards | Where-Object {$_.manifest.device.id -eq 'demo.mouse'} }
   Start-TestWindow -Section 4
   Start-Sleep -Milliseconds 950
   Save-WindowImage adapters
   Send-ControlClick 允许运行
   $null=Get-TestControl accept
   Save-WindowImage adapterConsent
   Send-WindowKey 27
   if((Get-CommunityMouse).trusted){throw 'Grant on cancel'}
   Send-ControlClick 允许运行
   Send-ControlClick accept
   Start-Sleep -Milliseconds 1250
   Save-WindowImage adapterReading
   $a=(Get-CommunityMouse)
   if(!$a.trusted -or $a.write -or $a.status.battery -ne 85){throw 'Adapter consent or status failed'}
   'PASS external adapter: cancel, approve, status and read-only default'
   try{
     $null=Invoke-LumenArcProbe @{Adapter=@($a.hash,'AllowWrite')}
     throw 'Expected rejection for non-UI permission grant'
   }catch{if($_.Exception.Message -notlike 'IPC failure*'){throw}}
   if((Get-CommunityMouse).write){throw 'Unexpected non-UI permission'}
   Send-ControlClick 允许写入
   Save-WindowImage adapterWriteConsent
   Send-ControlClick accept
   Start-Sleep -Milliseconds 850
   Save-WindowImage adapterWrite
   if(!(Get-CommunityMouse).write){throw 'Write grant missing'}
   Send-ControlClick '500'
   Start-Sleep -Milliseconds 850
   if((Get-CommunityMouse).status.polling_rate -ne 500){throw 'External manual rate selection'}
   Send-ControlClick 改为只读
   Start-Sleep -Milliseconds 850
   if((Get-CommunityMouse).write){throw 'Permission downgrade failed'}
   Send-ControlClick 撤销授权
   Start-Sleep -Milliseconds 850
   if((Get-CommunityMouse).trusted){throw 'Revoke failed'}
   'PASS UI-only write consent, manual rate, downgrade and revoke'
   Close-TestWindow
   return
 }
 if ($Peripherals) {
   $rule=@{plan=@{mode=1;times=@(420,1140);offsets=@(0,0)};hz=@(250,250)}
   $v=Invoke-LumenArcProbe @{Peripheral=@(0,@{Plan=@(0,$rule)})}
   if($v.peripherals[0].armed){throw 'New plan incorrectly enabled'}
   $v=Invoke-LumenArcProbe @{Peripheral=@(0,@{Enable=1})}
   if(!$v.peripherals[0].simulated -or $v.peripherals[0].rule.plan.mode -ne 1 -or $v.peripherals[1].rule.plan.mode -ne 0){throw 'Independent plan'}
   $v=Invoke-LumenArcProbe @{Peripheral=@(0,@{Set=125})}
   if(!$v.peripherals[0].hold -or $v.peripherals[0].readings[0].rates[0] -ne 125){throw 'Manual override'}
   $v=Invoke-LumenArcProbe @{Peripheral=@(0,@{Restore=0})}
   if($v.peripherals[0].hold -or $v.peripherals[0].readings[0].rates[0] -ne 250){throw 'MX restore to 250 Hz'}
   $rule.hz=@(2000,2000)
   $v=Invoke-LumenArcProbe @{Peripheral=@(0,@{Plan=@(0,$rule)})}
   $v=Invoke-LumenArcProbe @{Peripheral=@(0,@{Set=8000})}
   if(!$v.peripherals[0].hold -or ($v.peripherals[0].readings[0].rates -join ',') -ne '8000,1000'){throw 'MX USB manual 8000 Hz'}
   $v=Invoke-LumenArcProbe @{Peripheral=@(0,@{Restore=0})}
   if($v.peripherals[0].hold -or ($v.peripherals[0].readings[0].rates -join ',') -ne '2000,1000'){throw 'MX restore 2000 Hz'}
   $rule.hz=@(125,250)
   $v=Invoke-LumenArcProbe @{Peripheral=@(0,@{Plan=@(0,$rule)})}
   $mouseRule=@{plan=@{mode=1;times=@(420,1140);offsets=@(0,0)};hz=@(125,125)}
   $v=Invoke-LumenArcProbe @{Peripheral=@(1,@{Plan=@(0,$mouseRule)})}
   $v=Invoke-LumenArcProbe @{Peripheral=@(1,@{Enable=1})}
   if(!$v.peripherals[1].simulated -or ($v.peripherals[1].readings[0].rates -join ',') -ne '125,125'){throw 'M6 USB 125 Hz schedule'}
   $v=Invoke-LumenArcProbe @{Peripheral=@(1,@{Set=500})}
   if(!$v.peripherals[1].hold -or ($v.peripherals[1].readings[0].rates -join ',') -ne '500,500'){throw 'M6 override from 125 Hz'}
   $v=Invoke-LumenArcProbe @{Peripheral=@(1,@{Restore=0})}
   if($v.peripherals[1].hold -or ($v.peripherals[1].readings[0].rates -join ',') -ne '125,125'){throw 'M6 restore to 125 Hz'}
   Start-TestWindow -Section 4
   Start-Sleep -Milliseconds 950
   Save-WindowImage peripherals
   Close-TestWindow
   $sample=Get-Content "$d/ui.jsonl" -Tail 1 | ConvertFrom-Json
   if($sample.page -ne 9){throw 'Peripheral page routing'}
   $v=Invoke-LumenArcProbe @{Peripheral=@(0,@{Set=4000})}
   Stop-LumenArcHost
   Start-LumenArcHost
   $v=Invoke-LumenArcProbe Get
   if(!$v.peripherals[0].hold -or $v.peripherals[0].readings[0].rates[0] -ne 4000){throw 'Override lost after restart'}
   if(!$v.peripherals[0].armed -or !$v.peripherals[1].armed -or $v.peripherals[1].readings[0].rates[0] -ne 125){throw 'Automatic reactivation'}
   if((Invoke-LumenArcProbe Get).peripherals[0].rule.plan.mode -ne 1){throw 'Plan persistence'}
   if(((Invoke-LumenArcProbe Get).peripherals[1].rule.hz -join ',') -ne '125,125'){throw 'M6 125 Hz persistence'}
   if(((Invoke-LumenArcProbe Get).peripherals[0].rule.hz -join ',') -ne '125,250'){throw 'MX 125 / 250 Hz persistence'}
   $v=Invoke-LumenArcProbe @{Peripheral=@(0,@{Disable=0})}
   Stop-LumenArcHost
   Start-LumenArcHost
   $v=Invoke-LumenArcProbe Get
   if($v.peripherals[0].armed -or $v.peripherals[0].hold -or !$v.peripherals[1].armed){throw 'Independent disable after restart'}
   'PASS peripheral routing, restart, independent plans, MX 125 / 250 / 2000 / 8000 Hz, M6 USB 125 Hz, override, restore and persistence'
   return
 }
 if ($DisplayChanges) {
   $cfg=(Invoke-LumenArcProbe Get).cfg
   $cfg.sampling=$false
   $cfg.power.enabled[0]=$true
   $cfg.power.unified=$false
   $cfg.power.screens=@{'screen-in'=@(70,70,70,70);'screen-out'=@(33,25,22,15)}
   $t=Get-Date
   $m=$t.Hour*60+$t.Minute
   $cfg.power.plans[0].times=@((($m+1080)%1440),(($m+360)%1440))
   [IO.File]::WriteAllText("$d/mock-offline",'1')
   [IO.File]::WriteAllText("$d/mock-transparency",'1')
   $null=Invoke-LumenArcProbe @{Save=$cfg}
   Start-TestWindow
   Start-Sleep -Milliseconds 750
   if ([Environment]::OSVersion.Version.Build -ge 22621 -and $env:GPUI_DISABLE_DIRECT_COMPOSITION -notin '1','true') {
     $null=Wait-Backdrop 2
     # Notify only the idle overview window. Its normal host poll is five seconds.
     foreach($enabled in 0,1,0,1) {
       [IO.File]::WriteAllText("$d/mock-transparency",[string]$enabled)
       Test-LumenArcWindow
       [IntPtr]$reply=0
       if (![LumenArcWindow]::SendMessageTimeoutW($window,26,0,0,2,1000,[ref]$reply)) {throw 'Settings notification failed'}
       $elapsed=Wait-Backdrop ($enabled+1)
       "PASS transparency=$enabled idle backdrop updated in $elapsed ms"
     }
     # No host notification or navigation. High contrast must be read by
     # the settings window before its five-second overview poll.
     foreach($enabled in 1,0) {
       if ($enabled) { [IO.File]::WriteAllText("$d/high-contrast",'1') }
       else { Rename-Item -LiteralPath "$d/high-contrast" -NewName 'contrast-was-on' }
       Test-LumenArcWindow
       [IntPtr]$reply=0
       if (![LumenArcWindow]::SendMessageTimeoutW($window,26,0,0,2,1000,[ref]$reply)) {throw 'Contrast notification failed'}
       $elapsed=Wait-Backdrop (2-$enabled)
       "PASS high contrast=$enabled idle backdrop updated in $elapsed ms"
     }
   } else { 'SKIP Mica unavailable' }
   Send-ControlClick nav-显示参数
   Start-Sleep -Milliseconds 800
   Save-WindowImage offline
   Send-ControlClick 移除
   Save-WindowImage removed
   $bmp=[Drawing.Bitmap]::new("$d/removed.png")
   try {
     $scale=[LumenArcWindow]::GetDpiForWindow($window)/96.0
     $dot=$bmp.GetPixel([int](220*$scale),[int](611*$scale))
     if ($dot.R -le $dot.G) {throw 'Missing amber unsaved marker after removal'}
   } finally {$bmp.Dispose()}
   [IO.File]::WriteAllText("$d/mock-offline",'0')
   $null=Invoke-LumenArcProbe ScanPower
   Start-Sleep -Milliseconds 1150
   Save-WindowImage returned
   # Change another field to force a save even after cancelling the removal.
   Send-ControlClick 启用计划
   Send-ControlClick 保存本页
   $v=Invoke-LumenArcProbe Get
   if ($v.power.screens.Count -ne 2 -or $v.cfg.power.enabled[0] -or
       ($v.cfg.power.screens.'screen-out' -join ',') -ne '33,25,22,15' -or
       [IO.File]::ReadAllText("$d/mock-screen-out") -ne '33') {throw 'Reconnected screen lost its profile'}
   'PASS reconnect before save retains all four values and commits a separate change'

   # Repeat with the plan now disabled. The restarted host cannot infer
   # whether a screen is offline until the still-open page requests a scan.
   [IO.File]::WriteAllText("$d/mock-offline",'1')
   $null=Invoke-LumenArcProbe ScanPower
   Start-Sleep -Milliseconds 1150
   Send-ControlClick 移除
   Save-WindowImage pendingBeforeRestart
   $bmp=[Drawing.Bitmap]::new("$d/pendingBeforeRestart.png")
   try {
     $dot=$bmp.GetPixel([int](220*$scale),[int](611*$scale))
     if ($dot.R -le $dot.G) {throw 'Missing draft before host restart'}
   } finally {$bmp.Dispose()}
   Test-TrayHost
   if ($hostProcess.Path -ne $exe -or $env:LUMENARC_TEST_DIR -ne $d) {throw 'Wrong test host'}
   $hostProcess.Kill()
   if (!$hostProcess.WaitForExit(3000)) {throw 'Test host did not stop'}
   [IO.File]::WriteAllText("$d/mock-offline",'0')
   Start-LumenArcHost
   Test-TrayHost
   $deadline=[datetime]::UtcNow.AddSeconds(8)
   do {
     Start-Sleep -Milliseconds 120
     $v=Invoke-LumenArcProbe Get
     if ([datetime]::UtcNow -gt $deadline) {throw 'No automatic scan after host restart'}
   } until ($v.power.screens_scanned -and $v.power.screens.Count -eq 2)
   Start-Sleep -Milliseconds 950
   Save-WindowImage onlineAfterRestart
   Send-ControlClick 启用计划
   Send-ControlClick 保存本页
   Start-Sleep -Milliseconds 400
   $v=Invoke-LumenArcProbe Get
   if (!$v.cfg.power.enabled[0] -or ($v.cfg.power.screens.'screen-out' -join ',') -ne '33,25,22,15' -or
       [IO.File]::ReadAllText("$d/mock-screen-out") -ne '33') {throw 'Profile lost after host restart'}
   'PASS automatic discovery after host restart cancels removal before save'

   # Brightness alone populates screens, but does not populate either
   # disabled tab or subscribe the new host to page notifications.
   Test-TrayHost
   if ($hostProcess.Path -ne $exe -or $env:LUMENARC_TEST_DIR -ne $d) {throw 'Wrong test host'}
   $hostProcess.Kill()
   if (!$hostProcess.WaitForExit(3000)) {throw 'Test host did not stop'}
   Start-LumenArcHost
   Test-TrayHost
   $deadline=[datetime]::UtcNow.AddSeconds(8)
   do {
     Start-Sleep -Milliseconds 150
     $v=Invoke-LumenArcProbe Get
     if ([datetime]::UtcNow -gt $deadline) {throw 'Brightness-only restart missed full discovery'}
   } until ($v.power_scan_requested -and $v.power.status[1].Count -eq 6 -and $v.power.status[2].Count -eq 2)
   Close-TestWindow
   # Hold the read-only verification after enumeration. No timeout writes
   # should be necessary to reproduce a slow device or a late connection.
   $cfg=$v.cfg
   $cfg.power.enabled[0]=$false
   $null=Invoke-LumenArcProbe @{Save=$cfg}
   foreach ($case in 'late','disconnect','slow') {
     $late=$case -eq 'late'
     [IO.File]::WriteAllText("$d/mock-offline",'1')
     $delay=@{late='1400';disconnect='10000';slow='5500'}
     [IO.File]::WriteAllText("$d/mock-verify-delay-ms",$delay[$case])
     Start-TestWindow
     Start-Sleep -Milliseconds 850
     Send-ControlClick nav-显示参数
     Start-Sleep -Milliseconds 950
     Send-ControlClick 移除
     Send-ControlClick 保存本页
     $deadline=[datetime]::UtcNow.AddSeconds(6)
     while (!(Test-Path -LiteralPath "$d/mock-verifying")) {
       if ([datetime]::UtcNow -gt $deadline) {throw 'Verification did not start'}
       Start-Sleep -Milliseconds 20
     }
     $v=Invoke-LumenArcProbe Get
     $op=$v.verifying_removal -join ','
     if (!$op -or ($v.verifying_removal[0] -shr 32) -ne $ui.Id) {throw 'No matching in-flight operation'}
     if ($late) {
       [IO.File]::WriteAllText("$d/mock-offline",'0')
       Test-TrayHost
       $tag=([IO.File]::ReadAllText("$d/pipe-name")).Split('.')[-1]
       $h=[LumenArcWindow]::FindWindow("LumenArc.Host.$tag","LumenArc.Host.$tag")
       [IntPtr]$reply=0
       if (![LumenArcWindow]::SendMessageTimeoutW($h,26,0,0,2,1000,[ref]$reply)) {throw 'Settings event failed'}
     } else {
       Start-Sleep -Milliseconds 3100
       Send-WindowClick 719 570
       Save-WindowImage "verifyingRemoval-$case"
       $v=Invoke-LumenArcProbe Get
       if (($v.verifying_removal -join ',') -ne $op -or !$v.cfg.power.screens.'screen-out') {throw 'Premature removal'}
       if ($case -eq 'disconnect') {
         Test-TrayHost
         $tag=([IO.File]::ReadAllText("$d/pipe-name")).Split('.')[-1]
         Stop-LumenArcHost
         Start-Sleep -Milliseconds 3800
         Test-LumenArcWindow
         $null=[LumenArcWindow]::PostMessage($window,16,0,0)
         Save-WindowImage disconnectedClose
         Send-WindowClick 520 382
         Send-WindowClick 840 107
         Start-Sleep -Milliseconds 1600
         $h=[LumenArcWindow]::FindWindow("LumenArc.Host.$tag","LumenArc.Host.$tag")
         $owner=0
         $null=[LumenArcWindow]::GetWindowThreadProcessId($h,[ref]$owner)
         if (!$owner -or (Get-Process -Id $owner).Path -ne $exe) {throw 'Removal blocked reconnect'}
         $hostProcess=Get-Process -Id $owner
         Test-TrayHost
         $v=Invoke-LumenArcProbe Get
         if ($v.verifying_removal -or !$v.cfg.power.screens.'screen-out') {throw 'Removal replayed'}
         Test-LumenArcWindow
         $null=[LumenArcWindow]::PostMessage($window,16,0,0)
         Save-WindowImage reconnectedClose
         Send-WindowClick 601 382
         if (!$ui.WaitForExit(3000)) {throw 'Cannot close after reconnect'}
         Rename-Item -LiteralPath "$d/mock-verifying" -NewName 'finished-disconnect'
         'PASS host exit during verification, reconnect and discard draft'
         continue
       }
     }
     $deadline=[datetime]::UtcNow.AddSeconds(8)
     do {
       Start-Sleep -Milliseconds 100
       $v=Invoke-LumenArcProbe Get
       if ([datetime]::UtcNow -gt $deadline) {throw 'No matching final receipt'}
     } until (!$v.verifying_removal -and ($v.receipt.id -join ',') -eq $op)
     if ($late) {
       if ($v.receipt.message -notmatch '列表已变化' -or ($v.cfg.power.screens.'screen-out' -join ',') -ne '33,25,22,15') {throw 'Late reconnect deleted profile'}
     } elseif ($v.receipt.message -ne '已保存' -or $v.cfg.power.screens.'screen-out') {throw 'Lost delayed save'}
     Start-Sleep -Milliseconds 1350
     Save-WindowImage "verified-$late"
     Close-TestWindow
     Rename-Item -LiteralPath "$d/mock-verifying" -NewName "finished-$late"
     "PASS removal verification, late reconnect=$late"
   }

   'PASS brightness-only restart restores discovery for disabled tabs'
   return
 }
 if ($Dashboard) {
   Start-TestWindow
   Start-Sleep -Milliseconds 900
   Save-WindowImage dashboard
   $v=Invoke-LumenArcProbe Get
   if(!$v.power.screens_scanned -or $v.power.readings -contains $null -or $v.cfg.power.enabled -contains $true){throw 'Missing passive readings'}
   # The entire color row is now a link. Never click a second coordinate
   # before checking the destination; it can be a live theme switch.
   Send-ControlClick overview-颜色模式
   Save-WindowImage overviewColors
   $null=Get-TestControl mode-0-1
   $afterNavigation=Invoke-LumenArcProbe Get
   if (($afterNavigation.actual -join ',') -ne ($v.actual -join ',')){throw 'Navigation changed colors'}
   Send-ControlClick nav-概览
   Send-ControlClick 暂停自动化
   if(!(Invoke-LumenArcProbe Get).state.paused){throw 'Sidebar pause failed'}
   Send-ControlClick 恢复自动化
   if((Invoke-LumenArcProbe Get).state.paused){throw 'Sidebar resume failed'}
   if((Invoke-LumenArcProbe Get).cfg.plans.mode -join '' -ne '00'){throw 'Overview edited a plan'}
   Send-ControlClick nav-颜色模式
   Save-WindowImage colors
   Send-ControlClick mode-0-1
   Save-WindowImage firstFixed
   Send-ControlClick nav-显示参数
   Save-WindowImage bright
   Send-ControlClick nav-待机设置
   Save-WindowImage standby
   Send-ControlClick nav-电源模式
   Save-WindowImage modes
   $v=Invoke-LumenArcProbe Get
   $null=Invoke-LumenArcProbe @{StepBrightness=@('screen-in',$v.power.discovery,$false)}
   Start-Sleep -Milliseconds 400
   if ((Invoke-LumenArcProbe Get).power.brightness[0] -ne 65){throw 'Immediate brightness missing'}
   $null=Invoke-LumenArcProbe @{Paint=@(2,$false)}
   Send-ControlClick nav-概览
   Start-Sleep -Milliseconds 900
   Save-WindowImage changes
   $events=Get-Content "$d/activity.json" -Raw | ConvertFrom-Json
   $brightness=@($events | Where-Object { $_.target.Screen -eq 1 -and $_.before -eq 70 -and $_.after -eq 65 -and $_.source -eq 'Manual' })
   if ($events.Count -ne 3 -or $brightness.Count -ne 1){throw 'Incorrect journal'}
   if ($events[0].at -lt $events[1].at -or $events[1].at -lt $events[2].at){throw 'History order'}
   if (Select-String -Path "$d/activity.json" -Pattern 'screen-in|screen-out|Users|LumenArc'){throw 'Private data in journal'}
   Send-ControlClick nav-颜色模式
   Send-ControlClick paint-0-true
   if(!(Invoke-LumenArcProbe Get).actual[0]){throw 'Immediate app color failed'}
   Send-ControlClick mode-0-2
   Save-WindowImage dual
   Send-ControlClick 还原
   Send-ControlClick nav-概览
   # Fill more than the eight visible rows, including a no-op.
   foreach($light in $true,$false,$true,$false,$true,$false,$true) {
     $null=Invoke-LumenArcProbe @{Paint=@(0,$light)}
   }
   $events=Get-Content "$d/activity.json" -Raw | ConvertFrom-Json
   if ($events.Count -ne 10) {throw 'No-op color was logged or a change disappeared'}
   $scale=[LumenArcWindow]::GetDpiForWindow($window)/96.0
   $null=[LumenArcWindow]::SetWindowPos($window,0,0,0,[int](920*$scale),[int](1080*$scale),22)
   Start-Sleep -Milliseconds 800
   # Compare the end of the list relative to a fixed item in the same
   # scroll pane. Windows can clamp the requested height on high-DPI screens.
   function Get-HistoryExtent([string]$Button) {
     $end=Get-TestControl $Button
     $anchor=Get-TestControl 'overview-显示参数'
     $end[1]-$anchor[1]
   }
   Save-WindowImage recent
   $recent=Get-HistoryExtent '查看更多（余 2 条）'
   Send-ControlClick '查看更多（余 2 条）'
   Save-WindowImage expanded
   $expanded=Get-HistoryExtent '收起'
   Send-ControlClick 收起
   Save-WindowImage collapsed
   $collapsed=Get-HistoryExtent '查看更多（余 2 条）'
   if($expanded-$recent -lt 40 -or [math]::Abs($collapsed-$recent) -gt 2){throw "History expand/collapse failed: $recent $expanded $collapsed"}
   # A failed color write must surface on the page with the retry action.
   $v=Invoke-LumenArcProbe Get
   [IO.File]::WriteAllText("$d/fail-0",'1')
   $null=Invoke-LumenArcProbe @{Paint=@(0,!$v.actual[0])}
   Send-WindowKey 116
   Send-ControlClick status
   $null=Get-TestControl mode-0-1
   Save-WindowImage colorErrorRoute
   Rename-Item -LiteralPath "$d/fail-0" -NewName 'fail-0.off'
   Send-ControlClick 重试
   if((Invoke-LumenArcProbe Get).errors[0]){throw 'Color retry did not clear error'}
   'PASS status opens color error and retry succeeds'
   Close-TestWindow
   'PASS recent eight, expand, collapse, same-color no-op and draft reset'
   'PASS dashboard navigation, passive readings and private activity journal'
   # The legacy combined page was 5. Check cold-start routing and the
   # corresponding diagnostic page ID for each new tray destination.
   $pages=1,6,7,8,9
   foreach($section in 0..4){
     Start-TestWindow -Section $section
     Start-Sleep -Milliseconds 650
     Close-TestWindow
     $sample=Get-Content "$d/ui.jsonl" -Tail 1 | ConvertFrom-Json
     if($sample.event -ne 'ui_close' -or $sample.pid -ne $ui.Id -or $sample.page -ne $pages[$section]){throw "Tray page mismatch $section"}
   }
   'PASS five tray destinations and diagnostic IDs'
   return
 }
 if ($Power) {
   Start-TestWindow
   Start-Sleep -Milliseconds 550
   Send-ControlClick nav-显示参数
   Save-WindowImage brightness
   Send-ControlClick 启用计划
   Send-ControlClick 统一亮度
   Save-WindowImage separateScreens
   Send-ControlClick nav-待机设置
   Save-WindowImage timeouts
   Send-ControlClick nav-电源模式
   Save-WindowImage modes
   Send-ControlClick 启用计划
   Send-ControlClick 保存本页
   $v=Invoke-LumenArcProbe Get
   if(!$v.cfg.power.enabled[2] -or $v.cfg.power.enabled[0]){throw 'Save crossed power sections'}
   Send-ControlClick nav-显示参数
   Send-ControlClick 保存本页
   $v=Invoke-LumenArcProbe Get
   if(!$v.cfg.power.enabled[0] -or $v.cfg.power.unified -or !$v.cfg.power.screens.'screen-in'){throw 'Missing independent screen draft'}
   $null=Invoke-LumenArcProbe @{RestorePower=2}
   $null=Invoke-LumenArcProbe @{RestorePower=0}
   # A refresh of clean sections after an asynchronous restore must not
   # create an enabled draft or require discarding edits on close.
   Start-Sleep -Milliseconds 5500
   Save-WindowImage restoredPower
   Close-TestWindow
   Start-TestWindow
   Start-Sleep -Milliseconds 500
   Send-ControlClick nav-显示参数
   $scale=[LumenArcWindow]::GetDpiForWindow($window)/96.0
   $null=[LumenArcWindow]::SetWindowPos($window,0,0,0,[int](700*$scale),[int](560*$scale),22)
   Save-WindowImage compactPower
   Close-TestWindow
   if((Invoke-LumenArcProbe Get).cfg.power.enabled -contains $true){throw 'Unexpected opt-in'}
   'PASS display and power rendering, independent drafts and saved settings'
   foreach($count in 16,64){
     $cfg=(Invoke-LumenArcProbe Get).cfg
     $cfg.power.enabled[0]=($count -eq 64)
     $cfg.power.unified=$false
     $cfg.power.screens=@{}
     foreach($n in 1..$count){$cfg.power.screens[('old-{0:d3}' -f $n)]=@(75,30,50,20)}
     $v=Invoke-LumenArcProbe @{Import=$cfg}
     if($v.cfg.power.screens.psobject.properties.Name.Count -ne $count){throw 'Import of display history failed'}
     Start-TestWindow
     Start-Sleep -Milliseconds 500
     Send-ControlClick nav-显示参数
     Start-Sleep -Milliseconds 750
     Send-ControlClick 启用计划
     Send-ControlClick 保存本页
     $v=Invoke-LumenArcProbe Get
     if($count -eq 16 -and (!$v.cfg.power.enabled[0] -or $v.cfg.power.screens.psobject.properties.Name.Count -ne 18)){throw 'Unable to add two connected displays'}
     if($count -eq 64 -and ($v.cfg.power.enabled[0] -or $v.cfg.power.screens.psobject.properties.Name.Count -ne 64)){throw 'Unable to disable at capacity'}
     Save-WindowImage "screen-history-$count"
     if($count -eq 64){
       # Collapse the sliders so the management controls are in view.
       Send-ControlClick 统一亮度
       Save-WindowImage offlineManagement
       Send-ControlClick 全部移除
       if((Invoke-LumenArcProbe Get).cfg.power.screens.psobject.properties.Name.Count -ne 64){throw 'Removal leaked from draft'}
       Send-ControlClick 保存本页
       $v=Invoke-LumenArcProbe Get
       if(@($v.cfg.power.screens.psobject.properties).Count -ne 64){throw 'Bulk removal without confirmation'}
       Save-WindowImage confirmBulkRemoval
       Send-ControlClick accept
       Start-Sleep -Milliseconds 450
       $v=Invoke-LumenArcProbe Get
       if(@($v.cfg.power.screens.psobject.properties).Count -ne 0){throw 'Could not clear offline history'}
       if($v.cfg.power.enabled[0]){throw 'Clearing history enabled a rule'}
     }
     Close-TestWindow
   }
   'PASS retained offline screens, new screen enrollment and disable at capacity'
   # High contrast only stops theme changes. Exercise the page header and
   # the global pause override in addition to the renderer's unit test.
   [IO.File]::WriteAllText("$d/high-contrast",'1')
   $null=Invoke-LumenArcProbe ScanPower
   Start-TestWindow
   Start-Sleep -Milliseconds 550
   Save-WindowImage contrastOverview
   Send-ControlClick nav-显示参数
   Save-WindowImage contrastPower
   $null=Invoke-LumenArcProbe Pause
   Send-ControlClick nav-显示参数
   Save-WindowImage pausedPower
   Close-TestWindow
   $null=Invoke-LumenArcProbe Resume
   [IO.File]::WriteAllText("$d/mock-offline",'1')
   $null=Invoke-LumenArcProbe @{RestorePower=0}
   Start-Sleep -Milliseconds 500
   $v=Invoke-LumenArcProbe Get
   if(!$v.power.pending[0] -or !$v.power.faults[0]){throw 'Missing partial restore notice'}
   Start-TestWindow
   Start-Sleep -Milliseconds 550
   Save-WindowImage pendingRestore
   Send-ControlClick nav-显示参数
   Send-ControlClick 屏幕刷新率
   Send-ControlClick nav-概览
   Send-ControlClick status
   $null=Get-TestControl 启用计划
   $null=Get-TestControl 恢复原始设置
   Save-WindowImage pendingBrightness
   'PASS pending brightness overrides previously selected refresh tab'
   Close-TestWindow
   [IO.File]::WriteAllText("$d/mock-offline",'0')
   $null=Invoke-LumenArcProbe @{RestoreChecked=@(0,$v.power.revision[0])}
   Start-Sleep -Milliseconds 500
   $v=Invoke-LumenArcProbe Get
   if($v.power.pending[0] -or $v.power.originals[0].Count){throw 'Stale recovery marker'}
   'PASS high contrast, pause and interrupted restore notification'

   # Hold the worker busy past the first power-page check. Without a second
   # poll, the visible readout would still be stale until the five-second timer.
   $null=Invoke-LumenArcProbe ScanPower
   Start-Sleep -Milliseconds 450
   $v=Invoke-LumenArcProbe Get
   if($v.power.status[0][0] -notmatch '70%'){throw 'Expected restored brightness'}
   Start-TestWindow
   Start-Sleep -Milliseconds 550
   [IO.File]::WriteAllText("$d/mock-timeout-delay-ms",'300')
   [IO.File]::WriteAllText("$d/mock-screen-in",'51')
   $v.cfg.power.enabled[1]=$true
   foreach($i in 0..2){$v.cfg.power.seconds[$i]=@(300,300,300,300)}
   $null=Invoke-LumenArcProbe @{Save=$v.cfg}
   Send-ControlClick nav-显示参数
   Save-WindowImage waitingPower
   if((Invoke-LumenArcProbe Get).power.status[0][0] -notmatch '70%'){throw 'Scan did not overlap slow batch'}
   Start-Sleep -Milliseconds 2100
   Save-WindowImage refreshedPower
   $v=Invoke-LumenArcProbe Get
   if($v.power.status[0][0] -notmatch '51%'){throw 'Missing updated brightness'}
   $before=[Drawing.Bitmap]::new("$d/waitingPower.png")
   $after=[Drawing.Bitmap]::new("$d/refreshedPower.png")
   try {
     $scale=[LumenArcWindow]::GetDpiForWindow($window)/96.0
     $changed=0
     # Measure the rendered percentage for the first mock monitor.
     $x0,$y0,$width,$height=Get-TestControl brightness-0
     $left=[int]($x0*$scale)
     $right=[int](($x0+$width)*$scale)
     $top=[int]($y0*$scale)
     $bottom=[int](($y0+$height)*$scale)
     if($left -ge $right -or $top -ge $bottom){throw 'Missing live brightness reading'}
     foreach($x in $left..$right){
       foreach($y in $top..$bottom){
         if($before.GetPixel($x,$y).ToArgb() -ne $after.GetPixel($x,$y).ToArgb()){$changed++}
       }
     }
     if($changed -lt 20){throw 'Power page failed to refresh delayed device data'}
   }finally{$before.Dispose();$after.Dispose()}
   Close-TestWindow
   'PASS delayed scan updated the on-screen brightness without navigating again'
   return
 }
 if ($Recovery) {
   Start-TestWindow -Tray
   Start-Sleep -Milliseconds 450
   Save-WindowImage firstFrame
   # Save only colors, keep an independent brightness draft across a delayed receipt.
   Send-ControlClick nav-显示参数
   Start-Sleep -Milliseconds 650
   Send-ControlClick 启用计划
   Save-WindowImage independentDraft
   Send-ControlClick nav-颜色模式
   Send-ControlClick mode-0-1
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
     Send-ControlClick 保存计划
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
   Send-ControlClick nav-显示参数
   Start-Sleep -Milliseconds 700
   Save-WindowImage draft
   Send-ControlClick 保存本页
   $v = Invoke-LumenArcProbe Get
   if (($v.cfg.plans.mode -join '') -ne '10' -or !$v.cfg.power.enabled[0]) { throw 'Lost confirmed mode or unrelated draft' }
   'PASS first frame, delayed plan confirmation and independent brightness draft'
   # No Save or Clear while permission is pending. An editor change alone
   # must invalidate the authorization, including the paired-paste path
   # checked with ClipboardItem in the Rust tests.
   [IO.File]::WriteAllText("$d/mock-permission",'1')
   [IO.File]::WriteAllText("$d/mock-position",'[44.5,123.1]')
   Send-ControlClick nav-位置
   Send-ControlClick '使用 Windows 定位'
   Send-ControlClick 纬度 0.25
   foreach ($key in 51,49,9,49,50,49) { Send-WindowKey $key }
   Start-Sleep -Milliseconds 3300
   $v = Invoke-LumenArcProbe Get
   if ($v.state.geo -or $v.state.cache -or $v.cfg.manual) { throw 'Stale location permission applied' }
   Send-WindowKey 13
   $v = Invoke-LumenArcProbe Get
   if (!$v.cfg.manual -or $v.cfg.manual[0] -ne 31 -or $v.cfg.manual[1] -ne 121) {
       throw 'Pending permission lost the unsubmitted coordinate draft'
   }
   'PASS coordinate edits alone cancel stale authorization without losing the draft'
   # A new snapshot must refresh untouched controls, including those on hidden pages.
   Send-ControlClick nav-颜色模式
   $fresh=$v.cfg
   $fresh.plans[0].mode=0
   $fresh.manual=@(35,110)
   $v=Invoke-LumenArcProbe @{Save=$fresh}
   if ($v.msg -ne '已保存') {throw 'Could not prepare a new configuration'}
   Send-WindowKey 116
   Start-Sleep -Milliseconds 800
   Save-WindowImage synchronizedColors
   Send-ControlClick 保存计划
   if ((Invoke-LumenArcProbe Get).cfg.plans[0].mode -ne 0) {throw 'Clean panel replayed the previous plan'}
   Send-ControlClick nav-位置
   Save-WindowImage synchronizedCoordinates
   Close-TestWindow
   'PASS changed snapshot updates clean color and coordinate controls'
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
     Send-ControlClick nav-诊断
     Save-WindowImage uiSampleError
     Send-ControlClick 导出诊断
     Register-LumenArcTestArtifact $file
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
   Send-ControlClick nav-诊断
   Send-ControlClick 导出诊断
   Register-LumenArcTestArtifact $file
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
     # The overview now polls every 500 ms. Keep the isolated host offline
     # until the draft exists, so polling cannot preempt the button test.
     $tag=([IO.File]::ReadAllText("$d/pipe-name")).Split('.')[-1]
     Test-TrayHost
     if(!$tag.StartsWith('test-') -or $hostProcess.Path -ne $exe){throw 'Isolation check'}
     $hostProcess.Kill()
     if(!$hostProcess.WaitForExit(3000)){throw 'Simulated host loss failed'}
     Start-Sleep -Milliseconds 500
     Send-ControlClick nav-位置
     Send-ControlClick 纬度 0.25
     # A fast poll before host termination can preload the previous case's
     # 31,121. Replace both fields even when the offline editor is empty.
     if ($mode -eq 'poll') { Send-WindowKey 35; 1..2 | ForEach-Object { Send-WindowKey 8 } }
     $latitude = if ($mode -eq 'button') {31} else {32}
     foreach ($digit in "$latitude".ToCharArray()) { Send-WindowKey ([int]$digit) }
     Send-WindowKey 9
     if ($mode -eq 'poll') { Send-WindowKey 35; 1..3 | ForEach-Object { Send-WindowKey 8 } }
     foreach ($digit in '121'.ToCharArray()) { Send-WindowKey ([int]$digit) }
     Save-WindowImage "offline-$mode"
     $null=Get-TestControl 重新连接
     if ($mode -eq 'button') {
       Send-ControlClick 重新连接
       Start-Sleep -Milliseconds 950
       $hwnd=[LumenArcWindow]::FindWindow("LumenArc.Host.$tag","LumenArc.Host.$tag")
       $owner=0
       $null=[LumenArcWindow]::GetWindowThreadProcessId($hwnd,[ref]$owner)
       if(!$owner -or (Get-Process -Id $owner).Path -ne $exe){throw 'Reconnect failed'}
       $hostProcess=Get-Process -Id $owner
     } else {
       Start-LumenArcHost
       Start-Sleep -Milliseconds 5400
     }
     Save-WindowImage "online-$mode"
     Send-ControlClick '使用 Windows 定位'
     Send-ControlClick 使用手动坐标
     Start-Sleep -Milliseconds 3250
     $v = Invoke-LumenArcProbe Get
     if (!$v.cfg.manual -or $v.cfg.manual[0] -ne $latitude -or $v.cfg.manual[1] -ne 121 -or $v.state.geo) {
        throw "First connection lost draft or stale permission applied ($mode)"
     }
     "PASS B2 $mode reconnect and B1 manual coordinates supersede pending permission"
     if ($mode -eq 'button') { Close-TestWindow }
   }
   Send-ControlClick '使用 Windows 定位'
   Send-ControlClick 清除缓存
   Start-Sleep -Milliseconds 3250
   $v = Invoke-LumenArcProbe Get
   if ($v.state.geo -or $v.state.cache -or $v.cfg.manual[0] -ne 32 -or $v.state.status -ne '缓存已清除') {
       throw 'Stale permission after clear'
   }
   Send-ControlClick '使用 Windows 定位'
   # Permission and the location worker finish asynchronously.
   $deadline = [datetime]::UtcNow.AddSeconds(8)
   do {
     Start-Sleep -Milliseconds 150
     $v = Invoke-LumenArcProbe Get
   } until ($v.state.cache -or [datetime]::UtcNow -ge $deadline)
   if (!$v.state.geo -or $v.cfg.manual -or !$v.state.cache -or $v.state.cache[0][0] -ne 44.5 -or $v.state.cache[0][1] -ne 123.1) { throw 'Fresh permission ignored' }
   'PASS B1 clear cancels pending permission, new authorization works'
   Close-TestWindow
   return
 }
 Start-TestWindow -Tray
 Save-WindowImage overview
 if($Reconnect){
   Send-ControlClick nav-位置
   Send-ControlClick 纬度 0.25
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
   Send-ControlClick 重新连接
   Start-Sleep -Milliseconds 950
   $hwnd=[LumenArcWindow]::FindWindow("LumenArc.Host.$tag","LumenArc.Host.$tag")
   $owner=0
   $null=[LumenArcWindow]::GetWindowThreadProcessId($hwnd,[ref]$owner)
   if(!$owner -or (Get-Process -Id $owner).Path -ne $exe){throw 'Reconnect failed'}
   $hostProcess=Get-Process -Id $owner
   Save-WindowImage reconnected
   Send-ControlClick 使用手动坐标
   $v=Invoke-LumenArcProbe Get
   if($v.cfg.manual[0] -ne 31 -or $v.cfg.manual[1] -ne 121){throw 'Draft after host loss'}
   Test-TrayHost
   Close-TestWindow
   Test-TrayHost
   "PASS host loss, explicit reconnect, preserved drafts and tray recovery"
   return
 }
 if($Support){
   Send-ControlClick nav-诊断
   Save-WindowImage diagnostics
   [IO.File]::AppendAllText("$d/ui.jsonl","{bad-line-private-coordinate`n")
   Send-ControlClick 导出诊断
   $file="$d/LumenArc-diagnostics.json"
   Register-LumenArcTestArtifact $file
   $raw=Get-Content $file -Raw
   $report=$raw|ConvertFrom-Json
   if(!$report.'host.jsonl'.Count -or !$report.'ui.jsonl'.Count -or $report.skipped_rows -ne 1 -or $raw -match 'bad-line|manual|cache|latitude|longitude'){throw 'Unsafe diagnostic export'}
   if($report.version -ne '0.1.7' -or ($report.'host.previous.jsonl'[0].version -join '.') -ne '0.6.1' -or $report.'ui.previous.jsonl'[0].event -ne 'ui_close' -or $raw -match 'drop-unknown'){throw 'Historical diagnostic export'}
   $summary=& "$PSScriptRoot/../report.ps1" -Path $file -Details
   if(@($summary|Where-Object Process -in 'host','ui').Count -lt 4){throw 'Incomplete offline report'}
   'PASS mixed 0.6.1, 0.7.0 and 0.1.7 diagnostic export and offline analysis'
   Send-ControlClick sampling
   if((Invoke-LumenArcProbe Get).cfg.sampling){throw 'Pause sampling'}
   Save-WindowImage disabled
   Send-ControlClick 清除采样
   Save-WindowImage confirmClear
   Send-WindowKey 27
   if ($ui.WaitForExit(600)) {throw 'Escape closed settings together with the confirmation'}
   Test-LumenArcWindow
   if (!(Get-ChildItem "$d/*.jsonl")) {throw 'Escape cleared samples'}
   Send-ControlClick 清除采样
   Save-WindowImage confirmClearAgain
   Send-ControlClick accept
   if((Get-ChildItem "$d/*.jsonl") -or @(Get-ChildItem "$legacy/*.jsonl").Count -ne 2){throw 'Clear sampling'}
   Send-ControlClick sampling
   if(!(Invoke-LumenArcProbe Get).cfg.sampling){throw 'Resume sampling'}
   if((Test-Path "$d/host.previous.jsonl") -or (Test-Path "$d/ui.previous.jsonl")){throw 'History resurfaced'}
   "PASS export, sample privacy, pause, clear and resume"
   Send-ControlClick nav-设置
   Save-WindowImage preferences
   $scale=[LumenArcWindow]::GetDpiForWindow($window)/96.0
   $null=[LumenArcWindow]::SetWindowPos($window,0,0,0,[int](920*$scale),[int](640*$scale),20)
   Start-Sleep -Milliseconds 240
   [IO.File]::WriteAllText("$d/previous.log","上次运行")
   [IO.File]::AppendAllText("$d/lumenarc.log","当前运行`n")
   Save-WindowImage exportLogs
   Send-ControlClick 导出日志
   $logs=@(Get-ChildItem "$d/LumenArc-*.log")
   if($logs.Count -ne 1){throw 'Missing log export'}
   Register-LumenArcTestArtifact $logs[0].FullName
   $content=[IO.File]::ReadAllText($logs[0].FullName)
   if(!$content.StartsWith("上次运行`n") -or !$content.Contains("当前运行") -or $content.Contains('bad-line-private-coordinate')){throw 'Unexpected log content'}
   'PASS runtime log export'
   Start-Sleep -Milliseconds 200
   Send-ControlClick 导出配置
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
   Send-ControlClick nav-设置
   Send-ControlClick 导入配置
   Save-WindowImage import
   Send-ControlClick accept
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
 Send-ControlClick nav-颜色模式
 Save-WindowImage schedule
 Send-ControlClick nav-位置
 Save-WindowImage location
 Send-ControlClick 纬度 0.25
 foreach($key in 189,51,51,190,56,55,9,49,53,49,190,50,49,9,13){Send-WindowKey $key}
 Save-WindowImage coordinates
 $v=Invoke-LumenArcProbe Get
 if($v.cfg.manual[0] -ne -33.87 -or $v.cfg.manual[1] -ne 151.21){throw 'Coordinates input'}
 Send-ControlClick 纬度 0.95
 Send-ControlClick 纬度 0.25
 Send-WindowKey 57; Send-WindowKey 49
 Send-ControlClick 使用手动坐标
 Save-WindowImage invalidLatitude
 $v=Invoke-LumenArcProbe Get
 if($v.cfg.manual[0] -ne -33.87){throw 'Invalid latitude saved'}
 Send-ControlClick nav-设置
 Save-WindowImage settings
 Send-ControlClick theme-2
 Save-WindowImage dark
 $v=Invoke-LumenArcProbe Get
 if($v.cfg.appearance -ne 2){throw 'Appearance save'}
 # The invalid coordinate is a draft even after switching pages.
 $null=[LumenArcWindow]::PostMessage($window,16,0,0)
 Save-WindowImage unsaved
 Send-WindowKey 27
 Save-WindowImage cancelled
 Send-ControlClick nav-位置
 Save-WindowImage draftAfterCancel
 Send-ControlClick 纬度 0.95
 Send-ControlClick 纬度 0.25
 Send-WindowKey 51
 Send-WindowKey 49
 Save-WindowImage amended
 Send-ControlClick 使用手动坐标
 Save-WindowImage submitted
 if((Invoke-LumenArcProbe Get).cfg.manual[0] -ne 31){throw 'Cancel close lost draft'}
 Close-TestWindow
 if($hostProcess.HasExited){throw 'Host exited with UI'}
 Start-TestWindow -Tray
 Save-WindowImage reopened
 # Exercise direct keyboard entry, then save through the real buttons.
 Send-ControlClick nav-颜色模式
 Send-ControlClick mode-0-1
 Save-WindowImage fixedPlan
 Send-ControlClick time-0 0.15
 foreach($key in 48,55,48,49){Send-WindowKey $key}
 Save-WindowImage timeEdited
 Send-ControlClick mode-1-2
 Save-WindowImage solar
 Send-ControlClick 保存计划
 Save-WindowImage saved
 $v=Invoke-LumenArcProbe Get
 if(($v.cfg.plans.mode -join '') -ne '12' -or $v.cfg.plans[0].times[0] -ne 421){throw 'Plan editing'}
 Send-ControlClick time-0 0.89
 Save-WindowImage popup
 Send-ControlClick digit-0-0-8
 Save-WindowImage hour
 Send-ControlClick digit-0-1-3
 Save-WindowImage picked
 Send-ControlClick 系统日出偏移 0.9 0.25
 Save-WindowImage offset
 Send-ControlClick 保存计划
 $v=Invoke-LumenArcProbe Get
 if($v.cfg.plans[1].offsets[0] -ne 1){throw 'Mouse step'}
 if($v.cfg.plans[0].times[0] -ne 483){throw "Picker expected 08:03, got $($v.cfg.plans[0].times[0]) minutes"}
 "PASS picker and offset step"
 Send-ControlClick time-0 0.15
 foreach($key in 49,57,48,48){Send-WindowKey $key}
 Save-WindowImage conflict
 Send-ControlClick 保存计划
 $v=Invoke-LumenArcProbe Get
 if($v.cfg.plans[0].times[0] -ne 483){throw 'Conflicting time saved'}
 Send-ControlClick 还原
 Save-WindowImage reset
 Send-ControlClick 保存计划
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
 Send-ControlClick nav-颜色模式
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
 Send-ControlClick nav-位置
 Save-WindowImage locationFirst
 Send-ControlClick 纬度 0.95
 Send-ControlClick 纬度 0.25
 Send-WindowKey 51
 Send-WindowKey 50
 Send-ControlClick nav-颜色模式
 Send-ControlClick 系统日出偏移 0.9 0.25
 Send-ControlClick nav-位置
 Send-ControlClick 使用手动坐标
 $v=Invoke-LumenArcProbe Get
 if($v.cfg.manual[0] -ne 32 -or $v.cfg.manual[1] -ne 151.21){throw 'Lost coordinate draft'}
 Send-ControlClick nav-颜色模式
 Send-ControlClick 保存计划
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
 try{Close-IsolatedWindow}finally{try{
 if($UpdateNext -and $hostProcess.HasExited -and (Test-Path "$d/update-result.txt")){Invoke-LumenArcProbe Quit|Out-Null}
 Stop-LumenArcHost}finally{Restore-LumenArcTestDirectory}}
 if(Test-Path -LiteralPath "$d/views.csv.tmp"){Publish-LumenArcTestArtifact "$d/views.csv"}
}
