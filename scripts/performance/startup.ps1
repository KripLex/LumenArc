# Compare process-cold launches with a warm OS file cache. Never read the user's desktop.
param([string]$Exe=([IO.Path]::GetFullPath("$PSScriptRoot/../../target/release/lumenarc.exe")),
      [ValidateRange(1,30)][int]$Runs=5,[string]$Compare,
      [ValidateRange(0,60)][int]$HoldSeconds=0,[switch]$SolarReopen,[switch]$TrayReopen)
$ErrorActionPreference='Stop'
. "$PSScriptRoot/../common/test-directory.ps1"
. "$PSScriptRoot/../common/test-artifact.ps1"
$folder=Join-Path (Resolve-Path "$PSScriptRoot/../..").Path ("target\startup-"+[guid]::NewGuid())
New-Item -ItemType Directory -Path $folder|Out-Null
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class LaunchMeter {
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string cls,string title);
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr w,out int pid);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr w,int m,int wp,int lp);
 [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr w,int mode);
 [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr w,IntPtr dc,int flags);
 [DllImport("kernel32.dll")] public static extern bool K32GetProcessMemoryInfo(IntPtr h,[In,Out] long[] counters,int len);
 [DllImport("kernel32.dll",SetLastError=true)] static extern bool QueryProcessCycleTime(IntPtr h,out ulong cycles);
 public static ulong Cycles(IntPtr handle) {
   if(!QueryProcessCycleTime(handle,out ulong cycles)) throw new System.ComponentModel.Win32Exception();
   return cycles;
 }
 public static long PrivateBytes(IntPtr h) {
   var c=new long[12]; c[0]=96;
   if(!K32GetProcessMemoryInfo(h,c,96))throw new Exception("memory counter unavailable");
   return c[10];
 }
}
"@
function Set-LumenArcTestPlans([string]$BinaryPath) {
 if (!(Test-Path -LiteralPath "$env:LUMENARC_TEST_DIR/pipe-name")) {throw 'No isolated host'}
 foreach ($request in 'Get','Save') {
   $info=[Diagnostics.ProcessStartInfo]::new($BinaryPath)
   $info.UseShellExecute=$false
   $info.CreateNoWindow=$true
   $info.ArgumentList.Add('--probe')
   if($request -eq 'Get') {
     $info.ArgumentList.Add('"Get"')
   }else{
     $cfg=$v.cfg
     $cfg.plans[0].mode=2
     $cfg.plans[1].mode=2
     $cfg.plans[1].offsets=@(-10,10)
     $cfg.manual=@(31.23,121.47)
     $info.ArgumentList.Add((ConvertTo-Json @{Save=$cfg} -Compress -Depth 10))
   }
   $probe=[Diagnostics.Process]::Start($info)
   try {
     if(!$probe.WaitForExit(5000) -or $probe.ExitCode){throw 'Plan probe failed'}
     $v=Get-Content "$env:LUMENARC_TEST_DIR/probe.json" -Raw | ConvertFrom-Json
   }finally{$probe.Dispose()}
 }
 if($v.msg -ne '已保存' -or ($v.cfg.plans.mode -join '') -ne '22'){throw 'Failed to set test plans'}
}
function Measure-LumenArcLaunch([string]$Binary,[string]$Variant,[int]$Round) {
 $path=(Resolve-Path $Binary).Path
 $legacy=(Get-Item $path).VersionInfo.ProductName -eq 'Solume'
 $brand=if($legacy){'Solume'}else{'LumenArc'}
 $caption=if($legacy){'Solume · 昼夜'}else{'晨昏线 · LumenArc'}
 Set-LumenArcTestDirectory (Join-Path $folder "$Variant-$Round")
 $pipe=Join-Path $env:LUMENARC_TEST_DIR 'pipe-name'
 $tag=$null
 $hostPid=0
 try {
  foreach($kind in 'start','reopen'){
   $child=$null
   $restore=$TrayReopen -and $kind -eq 'reopen'
   if($restore){
     $tray=[LaunchMeter]::FindWindow("$brand.Host.$tag","$brand.Host.$tag")
     $trayOwner=0
     $null=[LaunchMeter]::GetWindowThreadProcessId($tray,[ref]$trayOwner)
     if(!$tray -or !$hostPid -or $trayOwner -ne $hostPid){throw 'Bad tray owner'}
     # WM_APP+1 / WM_LBUTTONUP on this isolated notification window only.
     $watch=[Diagnostics.Stopwatch]::StartNew()
     if(![LaunchMeter]::PostMessage($tray,32769,1,514)){throw 'Tray callback failed'}
   }else{
     $watch=[Diagnostics.Stopwatch]::StartNew()
     $info=[Diagnostics.ProcessStartInfo]::new($path)
     $info.UseShellExecute=$false
     $info.CreateNoWindow=$true
     $info.WindowStyle='Hidden'
     if($kind -eq 'reopen'){$info.ArgumentList.Add('--settings')}
     $child=[Diagnostics.Process]::Start($info)
   }
   if(!$tag){
     do {
       if($watch.ElapsedMilliseconds -gt 10000){throw 'Background timeout'}
       Start-Sleep -Milliseconds 5
       if([IO.File]::Exists($pipe)){
         try{$tag=([IO.File]::ReadAllText($pipe)).Split('.')[-1]}catch{}
       }
     }until($tag -like 'test-*')
     $hostWindow=[LaunchMeter]::FindWindow("$brand.Host.$tag","$brand.Host.$tag")
     $null=[LaunchMeter]::GetWindowThreadProcessId($hostWindow,[ref]$hostPid)
     if(!$hostPid -or (Get-Process -Id $hostPid).Path -ne $path){throw 'Bad host'}
   }
   $title="$caption（隔离测试）$tag"
   do {
     $w=[LaunchMeter]::FindWindow([NullString]::Value,$title)
     if($watch.ElapsedMilliseconds -gt 10000){throw 'Settings timeout'}
     if($w -eq [IntPtr]::Zero){Start-Sleep -Milliseconds 5}
   }until($w -ne [IntPtr]::Zero)
   $ms=$watch.Elapsed.TotalMilliseconds
   $owner=0
   $null=[LaunchMeter]::GetWindowThreadProcessId($w,[ref]$owner)
   $ui=Get-Process -Id $owner
   if($owner -eq $hostPid -or $ui.Path -ne $path){throw 'Bad window'}
   $null=[LaunchMeter]::ShowWindowAsync($w,4)
   $bitmap=[Drawing.Bitmap]::new(460,220)
   $gfx=[Drawing.Graphics]::FromImage($bitmap)
   try{
    do{
     $dc=$gfx.GetHdc()
     try{$ok=[LaunchMeter]::PrintWindow($w,$dc,3)}finally{$gfx.ReleaseHdc($dc)}
     # Require nonblank content and a contrast transition (not just a clear color).
     $painted=$ok -and $bitmap.GetPixel(10,10).B -gt 0 -and $bitmap.GetPixel(10,10).ToArgb() -ne $bitmap.GetPixel(430,180).ToArgb()
     if(!$painted){Start-Sleep -Milliseconds 10}
     if($watch.ElapsedMilliseconds -gt 10000){throw 'First paint timeout'}
    }until($painted)
    $frame=$watch.Elapsed.TotalMilliseconds
   }finally{$gfx.Dispose();$bitmap.Dispose()}
   Start-Sleep -Milliseconds 500
   $ui.Refresh()
   $row=[pscustomobject]@{
     Variant=$Variant;Run=$Round;Mode=$kind;TitleMs=[math]::Round($ms,1);PaintMs=[math]::Round($frame,1)
     UiPrivateWS=[LaunchMeter]::PrivateBytes($ui.Handle);UiCommit=$ui.PrivateMemorySize64;UiThreads=$ui.Threads.Count
     UiCpuMs=$ui.TotalProcessorTime.TotalMilliseconds;UiCycles=[LaunchMeter]::Cycles($ui.Handle)
     HoldSeconds=$HoldSeconds;LaterPrivateWS=$null;LaterCommit=$null;LaterCpuMs=$null
     Solar=[bool]($SolarReopen -and $kind -eq 'reopen')
   }
   if($TrayReopen){$row | Add-Member NoteProperty TrayRestore $restore}
   if($HoldSeconds){
     Start-Sleep -Seconds $HoldSeconds
     $ui.Refresh()
     $row.LaterPrivateWS=[LaunchMeter]::PrivateBytes($ui.Handle)
     $row.LaterCommit=$ui.PrivateMemorySize64
     $row.LaterCpuMs=$ui.TotalProcessorTime.TotalMilliseconds
   }
   $row | Export-Csv -Append -NoTypeInformation "$folder/launch.csv.tmp"
   $row | ConvertTo-Json -Compress
   if(![LaunchMeter]::PostMessage($w,16,0,0) -or !$ui.WaitForExit(4000)){throw 'Window close timeout'}
   $ui.Dispose()
   if($child){$child.Dispose()}
   if($SolarReopen -and $kind -eq 'start'){Set-LumenArcTestPlans $path}
   Start-Sleep -Milliseconds 160
  }
 }finally{
  if($hostPid -and $tag -like 'test-*'){
   $proc=Get-Process -Id $hostPid -ErrorAction SilentlyContinue
   if($proc -and $proc.Path -eq $path){
     $info=[Diagnostics.ProcessStartInfo]::new($path)
     $info.UseShellExecute=$false
     $info.CreateNoWindow=$true
     $info.ArgumentList.Add('--probe')
     $info.ArgumentList.Add('"Quit"')
     $quit=[Diagnostics.Process]::Start($info)
     if(!$quit.WaitForExit(5000) -or !$proc.WaitForExit(5000)){throw 'Host close timeout'}
   }
  }
 }
}
"Results $folder"
try{
 for($i=1;$i -le $Runs;$i++){
  if($Compare -and $i%2 -eq 1){Measure-LumenArcLaunch $Compare 'baseline' $i}
  Measure-LumenArcLaunch $Exe 'current' $i
  if($Compare -and $i%2 -eq 0){Measure-LumenArcLaunch $Compare 'baseline' $i}
 }
 Publish-LumenArcTestArtifact "$folder/launch.csv"
}finally{Restore-LumenArcTestDirectory}
