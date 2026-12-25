# Test injected worker failures without geolocation, a permission dialog or a clock change.
param([string]$Binary)
. "$PSScriptRoot/../common/test-host.ps1" -Suite events
if($Binary){$exe=(Resolve-Path -LiteralPath $Binary).Path}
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
  # Both targets form one batch. A no-op must not restart the settling timer.
  $null=Invoke-LumenArcProbe @{Paint=@(2,$false)}
  $null=Invoke-LumenArcProbe @{Paint=@(2,$true)}
  $null=Invoke-LumenArcProbe @{Paint=@(2,$true)}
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
  for($i=0;$i -lt 140;$i++){
    $themes=@(Get-Content "$d/host.jsonl" | ConvertFrom-Json | Where-Object event -like 'theme_*')
    if($themes.event -contains 'theme_settled_60s'){break}
    Start-Sleep -Milliseconds 500
  }
  if(($themes.event -join ',') -ne 'theme_before,theme_after,theme_before,theme_after,theme_settled,theme_settled_60s' -or
     ($themes.request -join ',') -ne '1,1,2,2,2,2' -or
     $themes[4].at_ms-$themes[3].at_ms -lt 9900 -or
     $themes[4].at_ms-$themes[3].at_ms -gt 15000 -or
     $themes[5].at_ms-$themes[3].at_ms -lt 59900 -or
     $themes[5].at_ms-$themes[3].at_ms -gt 65000){throw 'Incorrect theme sampling or settling'}
  "PASS theme pairing, no-op and coalesced settling"
  [IO.File]::WriteAllText("$d/fail-0",'1')
  $v=Invoke-LumenArcProbe @{Paint=@(0,$false)}
  if(!$v.errors[0]){throw 'Expected failed write'}
  $v.cfg.sampling=$false
  $v=Invoke-LumenArcProbe @{Save=$v.cfg}
  if($v.cfg.sampling){throw 'Could not disable sampling'}
  $null=Invoke-LumenArcProbe @{Paint=@(1,$false)}
  $v.cfg.sampling=$true
  $v=Invoke-LumenArcProbe @{Save=$v.cfg}
  if(!$v.cfg.sampling){throw 'Could not resume sampling'}
  Start-Sleep -Milliseconds 10500
  $null=Invoke-LumenArcProbe Get
  $extra=@(Get-Content "$d/host.jsonl" | ConvertFrom-Json | Where-Object event -like 'theme_*' | Select-Object -Skip 6)
  if(($extra.event -join ',') -ne 'theme_before,theme_failed' -or
     ($extra.request -join ',') -ne '3,3'){throw 'Invalid failure pair or stale sample after resume'}
  "PASS failed theme write, disabled sampling and cancellation"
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
  if(@($summary|Where-Object Event -like 'location_*').Count -ne 7 -or $hostSummary.SettledPairs -ne 1){throw 'Bad pairs'}
  $pairs=@($summary|Where-Object Event -like 'theme_*')
  if($hostSummary.ThemeAttempts -ne 3 -or $hostSummary.ThemeErrors -ne 1 -or $hostSummary.ThemeSettledPairs -ne 1 -or
     $hostSummary.ThemeSettled60sPairs -ne 1 -or $pairs.Count -ne 5 -or
     $hostSummary.LastThemeSettled60sDelta -ne ($themes[5].handles-$themes[2].handles) -or
     $pairs[3].Event -ne 'theme_settled_60s' -or $pairs[2].Before -ne $themes[2].handles -or
     $pairs[2].Delta -ne ($themes[4].handles-$themes[2].handles)){throw 'Incorrect theme report'}
  if($pairs[3].PID -ne $data[0].pid -or $pairs[3].Created100ns -ne $data[0].created_100ns){throw 'Missing process identity'}
  $data[0].private_ws=2MB
  $data[1].private_ws=$null
  $fixture['host.jsonl']=@($data[0],$data[1])
  $fixture|ConvertTo-Json -Depth 12|Set-Content "$d/memory.json"
  $mem=& "$PSScriptRoot/../report.ps1" -Path "$d/memory.json" | Where-Object Process -eq 'host'
  if($mem.PrivateSamples -ne 1 -or $mem.AvgPrivateMiB -ne 2){throw 'Missing private WS counted as zero'}
  $data[0].private_ws=$null
  $fixture|ConvertTo-Json -Depth 12|Set-Content "$d/memory.json"
  $mem=& "$PSScriptRoot/../report.ps1" -Path "$d/memory.json" | Where-Object Process -eq 'host'
  if($mem.PrivateSamples -ne 0 -or $null -ne $mem.MaxPrivateMiB -or $null -ne $mem.AvgPrivateMiB){throw 'Unknown memory should be blank'}
  "PASS per-request offline analysis and unavailable memory"
}finally{try{Stop-LumenArcHost}finally{Restore-LumenArcTestDirectory}}
