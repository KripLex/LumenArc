# Real, isolated settings windows and a real 120-second settling interval.
param([string]$Binary)
. "$PSScriptRoot/../common/test-host.ps1" -Suite events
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
function Read-Events($name){
    Get-Content "$d/host.jsonl" | ConvertFrom-Json | Where-Object event -eq $name
}
function Assert-Count($name,$count){
    $actual=@(Read-Events $name).Count
    if($actual -ne $count){throw "$name expected $count, found $actual"}
}
Start-LumenArcHost
try {
 "Results $d"
 $v=Invoke-LumenArcProbe Get
 $tag=([IO.File]::ReadAllText("$d/pipe-name")).Split('.')[-1]
 if(!$tag.StartsWith('test-') -or $hostProcess.Path -ne $exe){throw 'Isolation check'}
 foreach($i in 1..8){$null=Invoke-LumenArcProbe OpenDashboard}
 Start-Sleep -Seconds 1
 Assert-Count power_after 1
 $null=Invoke-LumenArcProbe ScanPower
 Start-Sleep -Seconds 1
 Assert-Count power_after 2
 foreach($i in 1..2){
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
    Start-Sleep -Milliseconds 350
    Assert-Count ui_closed $i
    Assert-Count power_after 2
 }
 $closed=@(Read-Events ui_closed)[-1]
 "Two closes recorded, waiting for the last one to settle"
 Start-Sleep -Seconds 122
 Assert-Count ui_settled_120s 1
 $late=Read-Events ui_settled_120s
 if($late.request -ne $closed.request -or $late.at_ms-$closed.at_ms -lt 119900){throw 'Invalid settling interval'}
 $null=Invoke-LumenArcProbe OpenDashboard
 Start-Sleep -Seconds 1
 Assert-Count power_before 3
 Assert-Count power_after 3
 $fixture=@{connected=$true;skipped_rows=0;'host.jsonl'=@(Get-Content "$d/host.jsonl"|ConvertFrom-Json)}
 $fixture.version=$fixture['host.jsonl'][0].version -join '.'
 $fixture|ConvertTo-Json -Depth 12|Set-Content "$d/dashboard.json"
 $report=& "$PSScriptRoot/../report.ps1" -Path "$d/dashboard.json" -Details
 $summary=$report|Where-Object Process -eq host
 if($summary.PowerScanPairs -ne 3 -or $summary.UiSettled120sPairs -ne 1){throw 'Missing report pairs'}
 $report|Where-Object Event -in power_after,ui_settled_120s|Format-Table Event,Request,Delta,ThreadDelta,PrivateWsDeltaBytes,CommitDeltaBytes
}finally{
 try{Stop-LumenArcHost}finally{Restore-LumenArcTestDirectory}
}
