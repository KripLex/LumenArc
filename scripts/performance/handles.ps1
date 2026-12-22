# PowerShell 7. One unique file-backed host per run, no real location requests.
param([string]$Binary,[ValidateRange(1,100)][int]$Rounds=20,[int]$RestSeconds=12)
. "$PSScriptRoot/../common/test-host.ps1" -Suite events
. "$PSScriptRoot/../common/test-artifact.ps1"
if($Binary){$exe=(Resolve-Path -LiteralPath $Binary).Path}
 $caption=if((Get-Item $exe).VersionInfo.ProductName -eq 'Solume'){'Solume · 昼夜'}else{'晨昏线 · LumenArc'}
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class HandleStudy {
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string cls,string title);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr w,int m,int key,int flags);
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr w,out int p);
}
"@
function Measure-HostStage([string]$stage) {
 Start-Sleep -Milliseconds 450
 $hostProcess.Refresh()
 if($hostProcess.HasExited){throw 'Host exited'}
 $row=[pscustomobject]@{Stage=$stage;At=(Get-Date -Format o);Handles=$hostProcess.HandleCount;Threads=$hostProcess.Threads.Count;Commit=$hostProcess.PrivateMemorySize64;CpuMs=$hostProcess.TotalProcessorTime.TotalMilliseconds}
 $row|Export-Csv -Append -NoTypeInformation "$d/stages.csv.tmp"
 "$stage handles=$($row.Handles) threads=$($row.Threads)"
}
function Invoke-MockFix {
 $r=Invoke-LumenArcProbe Locate
 for($i=0;$i -lt 80 -and $r.state.status -eq '正在定位…';$i++){
    Start-Sleep -Milliseconds 40
    $r=Invoke-LumenArcProbe Get
 }
 if($r.state.status -notlike '*定位成功*'){throw 'Mock location failed'}
}
Start-LumenArcHost
try {
 "Results $d"
 $v=Invoke-LumenArcProbe Get
 $tag=([IO.File]::ReadAllText("$d/pipe-name")).Split('.')[-1]
 if(!$tag.StartsWith('test-') -or $hostProcess.Path -ne $exe){throw 'Isolation check'}
 Measure-HostStage start
 foreach($i in 1..$Rounds){$null=Invoke-LumenArcProbe Get}
 Measure-HostStage ipc
 foreach($i in 1..6){
    $null=Invoke-LumenArcProbe Show
    $watch=[Diagnostics.Stopwatch]::StartNew()
    do{
      Start-Sleep -Milliseconds 25
      $w=[HandleStudy]::FindWindow([NullString]::Value,"$caption（隔离测试）$tag")
      if($watch.ElapsedMilliseconds -gt 5000){throw 'Settings not found'}
    }until($w -ne [IntPtr]::Zero)
    $owner=0
    $null=[HandleStudy]::GetWindowThreadProcessId($w,[ref]$owner)
    $ui=Get-Process -Id $owner
    if($owner -eq $hostProcess.Id -or $ui.Path -ne $exe){throw 'Settings isolation mismatch'}
    Start-Sleep -Milliseconds $(if($i%2){180}else{740})
    if(![HandleStudy]::PostMessage($w,16,0,0) -or !$ui.WaitForExit(4000)){throw 'UI did not exit'}
    Measure-HostStage "ui-$i"
 }
 foreach($i in 1..$Rounds){$null=Invoke-LumenArcProbe @{Paint=@(2,[bool]($i%2))}}
 Measure-HostStage manual
 $v.cfg.plans[0].mode=2
 $v.cfg.manual=@(31.23,121.47)
 $v=Invoke-LumenArcProbe @{Save=$v.cfg}
 if($v.msg -ne '已保存'){throw 'Plan save'}
 Measure-HostStage solar
 [IO.File]::WriteAllText("$d/mock-position",'[31.23,121.47]')
 Invoke-MockFix
 Measure-HostStage locate1
 foreach($i in 1..$Rounds){Invoke-MockFix}
 Measure-HostStage "locate$($Rounds+1)"
 Start-Sleep -Seconds $RestSeconds
 Measure-HostStage settled
 Publish-LumenArcTestArtifact "$d/stages.csv"
 $data=Import-Csv "$d/stages.csv"
 if([int]$data[-1].Handles -gt [int]$data[0].Handles+10){throw 'Investigate retained handles'}
 "PASS $((Get-FileHash $exe).Hash)"
}finally{try{Stop-LumenArcHost}finally{Restore-LumenArcTestDirectory}}
