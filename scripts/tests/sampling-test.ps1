# Test injected worker failures without geolocation, a permission dialog or a clock change.
. "$PSScriptRoot/../common/test-host.ps1" -Suite events
function Wait-LocationResult([string]$Expected) {
  $watch=[Diagnostics.Stopwatch]::StartNew()
  do {
    Start-Sleep -Milliseconds 60
    $v=Invoke-LumenArcProbe Get
    if($watch.ElapsedMilliseconds -gt 4000){throw 'Stuck worker'}
  }while($v.state.status -eq '正在定位…')
  if($v.state.status -notlike "*$Expected*"){throw "Unexpected status $($v.state.status)"}
  return $v
}
Start-LumenArcHost
try {
  "Results $d"
  $v=Invoke-LumenArcProbe Get
  if(!$v.sample.threads -or !$v.sample.handles){throw 'Missing thread/handle counters'}
  [IO.File]::WriteAllText("$d/mock-position",'[32.6712,121.4356]')
  $null=Invoke-LumenArcProbe Locate
  $v=Wait-LocationResult '定位成功'
  [IO.File]::WriteAllText("$d/mock-worker-error",'1')
  $null=Invoke-LumenArcProbe Locate
  $v=Wait-LocationResult '定位进程异常'
  if($v.state.cache[0][0] -ne 32.6712){throw 'Lost cache'}
  [IO.File]::Move("$d/mock-worker-error","$d/error-off")
  [IO.File]::WriteAllText("$d/mock-stall",'1')
  $null=Invoke-LumenArcProbe Locate
  $null=Invoke-LumenArcProbe Locate
  $v=Wait-LocationResult '定位超时'
  $null=Invoke-LumenArcProbe Locate
  $v=Invoke-LumenArcProbe Clear
  Start-Sleep -Milliseconds 650
  $v=Invoke-LumenArcProbe Get
  if($v.state.cache -or $v.state.geo -or $v.state.status -ne '缓存已清除'){throw 'Stale location'}
  [IO.File]::Move("$d/mock-stall","$d/stall-off")
  $null=Invoke-LumenArcProbe Locate
  $v=Wait-LocationResult '定位成功'
  if(!$v.state.geo -or $v.state.cache[0][0] -ne 32.6712){throw 'Retry failed'}
  $pending=Get-Content "$d/host.jsonl"|ForEach-Object {$_|ConvertFrom-Json}
  if(@($pending|Where-Object event -eq location_begin).Count -ne 5){throw 'Duplicate location not coalesced'}
  if(@($pending|Where-Object event -eq location_timeout).Count -ne 1){throw 'Timeout missing'}
  "PASS worker crash, timeout, coalescing, cancellation, retry"
  [IO.File]::WriteAllText("$d/mock-stall",'1')
  $null=Invoke-LumenArcProbe Locate
  Stop-LumenArcHost
  $data=Get-Content "$d/host.jsonl"|ForEach-Object {$_|ConvertFrom-Json}
  if($data[0].event -ne 'host_start' -or $data[-1].event -ne 'host_exit'){throw 'Missing process lifecycle'}
  foreach($event in 'location_ok','location_error','location_timeout','location_cancelled'){
    if(!($data|Where-Object event -eq $event)){throw "Missing $event"}
  }
  if(@($data|Where-Object event -eq location_cancelled).Count -ne 2){throw 'Worker left on quit'}
  if(Select-String -Path "$d/*.jsonl","$d/lumenarc.log" -Pattern '32\.6712|121\.4356' -Quiet){throw 'Coordinate disclosure'}
  if(!(Select-String -Path "$d/lumenarc.log" -Pattern '后台正常退出' -Quiet)){throw 'No exit log'}
  "PASS exit during fix, lifecycle records, no coordinates"
  $fixture=[ordered]@{version=($data[0].version -join '.');connected=$false;skipped_rows=0;'host.jsonl'=$data}
  $fixture|ConvertTo-Json -Depth 12|Set-Content "$d/report.json"
  $summary= & "$PSScriptRoot/../report.ps1" -Path "$d/report.json" -Details
  $hostSummary=$summary|Where-Object Process -eq 'host'
  if($hostSummary.LocationAttempts -ne 6 -or $hostSummary.LocationErrors -ne 2 -or $hostSummary.EndState -ne 'close recorded'){throw 'Bad event summary'}
  if(@($summary|Where-Object Event -like 'location_*').Count -ne 6){throw 'Bad pairs'}
  "PASS per-request offline analysis"
}finally{try{Stop-LumenArcHost}finally{Restore-LumenArcTestDirectory}}
