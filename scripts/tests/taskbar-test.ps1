param([string]$Binary)
. "$PSScriptRoot/../common/test-host.ps1" -Suite ui
if($Binary){$exe=(Resolve-Path -LiteralPath $Binary).Path}
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class TaskbarProbe {
 [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr h,int n);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string cls,string title);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr w,int msg,int wp,int lp);
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr w,out int p);
}
"@
function Test-ExplorerButton([bool]$Visible) {
 $taskbar=[TaskbarProbe]::FindWindow('Shell_TrayWnd',[NullString]::Value)
 if(!$taskbar){throw 'Explorer taskbar is not available'}
 $root=[Windows.Automation.AutomationElement]::FromHandle($taskbar)
 $buttons=[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty,[Windows.Automation.ControlType]::Button)
 $success=0
 for($i=0;$i -lt 25;$i++) {
   $found=$false
   foreach($b in $root.FindAll([Windows.Automation.TreeScope]::Descendants,$buttons)) {
     if($b.Current.AutomationId -eq $appId){$found=$true;break}
   }
   if($found -eq $Visible){$success++}else{$success=0}
   if($success -ge 3){return}
   Start-Sleep -Milliseconds 120
 }
 throw "Unexpected Explorer taskbar visibility. Expected $Visible"
}
# Explorer groups by executable path. Use a unique copy, even if the real app is running.
New-Item -ItemType Directory -Path $d -Force | Out-Null
Copy-Item -LiteralPath $exe -Destination "$d/lumenarc.exe"
$exe=Join-Path $d 'lumenarc.exe'
$appId="Appid: $exe"
Start-LumenArcHost
try {
 $tag=([IO.File]::ReadAllText("$d/pipe-name")).Split('.')[-1]
 if(!$tag.StartsWith('test-')){throw 'Isolation check failed'}
 $title="晨昏线 · LumenArc（隔离测试）$tag"
 $hostWindow=[TaskbarProbe]::FindWindow("LumenArc.Host.$tag","LumenArc.Host.$tag")
 $hostOwner=0
 $null=[TaskbarProbe]::GetWindowThreadProcessId($hostWindow,[ref]$hostOwner)
 if(!$hostWindow -or $hostOwner -ne $hostProcess.Id -or [TaskbarProbe]::IsWindowVisible($hostWindow)){throw 'Host must stay hidden'}
 foreach($i in 1..2) {
   Test-ExplorerButton $false
   if([TaskbarProbe]::FindWindow("LumenArc.Taskbar.$tag",[NullString]::Value) -ne [IntPtr]::Zero){throw 'Legacy window exists'}
   if(!(Invoke-LumenArcProbe Get).tray){throw 'Missing tray icon'}
   if(![TaskbarProbe]::PostMessage($hostWindow,32769,1,514)){throw 'Tray callback failed'}
   $timer=[Diagnostics.Stopwatch]::StartNew()
   do{
    Start-Sleep -Milliseconds 50
    $w=[TaskbarProbe]::FindWindow([NullString]::Value,$title)
    if ($timer.ElapsedMilliseconds -gt 4000){throw 'UI did not appear'}
   }until($w -ne [IntPtr]::Zero)
   $owner=0
   $null=[TaskbarProbe]::GetWindowThreadProcessId($w,[ref]$owner)
   $ui=Get-Process -Id $owner
   if($ui.Path -ne $exe -or $ui.Id -eq $hostProcess.Id){throw 'UI PID mismatch'}
   $null=[TaskbarProbe]::ShowWindowAsync($w,4)
   Test-ExplorerButton $true
   if(![TaskbarProbe]::PostMessage($w,16,0,0) -or !$ui.WaitForExit(3000)){throw 'UI did not exit'}
   Start-Sleep -Milliseconds 500
   Test-ExplorerButton $false
   "PASS tray open $i, foreground button visible, button gone after close"
 }
 if(!(Invoke-LumenArcProbe Get).tray){throw 'Tray lost after close'}
 "PASS tray registered, background taskbar absent"
}finally{try{Stop-LumenArcHost}finally{Restore-LumenArcTestDirectory}}
