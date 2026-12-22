# Run with pwsh -NoProfile -File ./idle.ps1
param([ValidateRange(1,259200)][int]$Seconds=600,[string]$Exe=([IO.Path]::GetFullPath("$PSScriptRoot/../../target/release/lumenarc.exe")))
$ErrorActionPreference='Stop'
. "$PSScriptRoot/../common/test-directory.ps1"
. "$PSScriptRoot/../common/test-artifact.ps1"
$d=Join-Path (Resolve-Path "$PSScriptRoot/../..").Path ("target\idle-"+[guid]::NewGuid())
New-Item -ItemType Directory -Path $d | Out-Null
Set-LumenArcTestDirectory $d
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class LumenArcMemory {
 [DllImport("kernel32.dll",SetLastError=true)]
 static extern bool K32GetProcessMemoryInfo(IntPtr process, [In,Out] long[] info, int size);
 public static long PrivateWS(IntPtr handle) {
   // x64 PROCESS_MEMORY_COUNTERS_EX2, private working set at byte 80.
   var counters=new long[12]; counters[0]=96;
   if(IntPtr.Size!=8 || !K32GetProcessMemoryInfo(handle,counters,96))
     throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
   return counters[10];
 }
}
"@
function Send-IdleCommand([string]$json) {
 $proc=[Diagnostics.ProcessStartInfo]::new($Exe)
 $proc.UseShellExecute=$false
 $proc.CreateNoWindow=$true
 $proc.ArgumentList.Add('--probe')
 $proc.ArgumentList.Add($json)
 $p=[Diagnostics.Process]::Start($proc)
 if(!$p.WaitForExit(5000) -or $p.ExitCode){throw "Probe failed"}
 Get-Content "$d/probe.json" -Raw|ConvertFrom-Json
}
$h=Start-Process -FilePath $Exe -ArgumentList '--background' -WindowStyle Hidden -PassThru
try {
 $v=Send-IdleCommand '"Get"'
 $v.cfg.manual=@(31.23,121.47)
 $v.cfg.plans[0].mode=1
 $v.cfg.plans[1].mode=2
 $m=(Get-Date).Hour*60
 $v.cfg.plans[0].times=@((($m+120)%1440),(($m+840)%1440))
 $v=Send-IdleCommand (ConvertTo-Json @{Save=$v.cfg} -Depth 10 -Compress)
 if($v.msg -ne '已保存'){throw "Config failed"}
 $hash=(Get-FileHash $Exe).Hash
 Start-Sleep -Seconds 2
 $h.Refresh()
 $before=$h.TotalProcessorTime
 $start=Get-Date
 $sw=[Diagnostics.Stopwatch]::StartNew()
 $next=0
 "Start $start PID $($h.Id) $hash $d"
 do {
   $delay=1000*$next-$sw.ElapsedMilliseconds
   if ($delay -gt 0) {Start-Sleep -Milliseconds $delay}
   $h.Refresh()
   if($h.HasExited){throw 'Host exited early'}
   $private=[LumenArcMemory]::PrivateWS($h.Handle)
   if($private -le 0){throw 'No private WS counter'}
   $elapsed=$sw.Elapsed.TotalSeconds
   $cpu=($h.TotalProcessorTime-$before).TotalSeconds
   $row=[pscustomobject]@{
    Elapsed=$elapsed;CpuSeconds=$cpu;PrivateWS=$private;Commit=$h.PrivateMemorySize64
    TotalWS=$h.WorkingSet64;Handles=$h.HandleCount;Threads=$h.Threads.Count
   }
   $row|Export-Csv -Append -NoTypeInformation "$d/samples.csv.tmp"
   if ($next%60 -eq 0 -or $next -eq $Seconds) {$row | ConvertTo-Json -Compress}
   $next=[math]::Min($next+5,$Seconds)
 } while ($elapsed -lt $Seconds)
 Publish-LumenArcTestArtifact "$d/samples.csv"
 $data=Import-Csv "$d/samples.csv"
 $summary=[ordered]@{Start=$start.ToString('o');Sha256=$hash;Elapsed=$elapsed;Count=$data.Count;CpuPercentSingleCore=100*$cpu/$elapsed}
 foreach($field in 'PrivateWS','Commit','TotalWS','Handles','Threads'){
   $summary[$field]=$data|Measure-Object -Property $field -Minimum -Maximum -Average|Select-Object Minimum,Maximum,Average
 }
 $summary|ConvertTo-Json |Tee-Object -FilePath "$d/summary.json.tmp"
 Publish-LumenArcTestArtifact "$d/summary.json"
 if($summary.CpuPercentSingleCore -ge 0.1 -or $summary.PrivateWS.Maximum -gt 15MB){throw 'Idle budget exceeded'}
} finally {
 try {if(!$h.HasExited){Send-IdleCommand '"Quit"'|Out-Null; if(!$h.WaitForExit(5000)){throw 'Quit timeout'}}}
 finally {Restore-LumenArcTestDirectory}
}
