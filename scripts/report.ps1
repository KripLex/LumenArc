# Offline summary for LumenArc and legacy Solume reports. No network or writes.
param([Parameter(Mandatory)][string]$Path,[switch]$Details)
$ErrorActionPreference='Stop'
$f=Get-Item -LiteralPath $Path
if($f.Length -gt 16MB){throw 'Expected an exported LumenArc report'}
$report=Get-Content -Raw -LiteralPath $f.FullName|ConvertFrom-Json
if($null -eq $report.skipped_rows -or !$report.version){throw 'Not a LumenArc diagnostic report'}
$product=if($report.version -match '^0\.[67]\.'){'Solume'}else{'LumenArc'}
"$product $($report.version) | connected=$($report.connected) | skipped rows=$($report.skipped_rows)"
if ($report.sample_error) {
  if ($null -eq $report.ui_sample_error) {
    'Sampling error recorded (legacy report)'
  } else {
    "Sampling error | host=$($report.host_sample_error) | ui=$($report.ui_sample_error)"
  }
}
function Get-SampleTime($row){
  [DateTimeOffset]::FromUnixTimeSeconds($row.at).ToLocalTime().ToString('s')
}
function Get-KindChange($a,$b){
  if(!$a.resources.kinds -or !$b.resources.kinds){return $null}
  $changes=foreach($name in 'events','sections','semaphores','mutexes','processes','threads','other'){
    $n=[long]$b.resources.kinds.$name-[long]$a.resources.kinds.$name
    if($n){"$name $($n.ToString('+0;-0;0'))"}
  }
  $changes -join ', '
}
foreach($kind in 'host','ui'){
  $rows=@($report."$kind.previous.jsonl") + @($report."$kind.jsonl") | Where-Object {$_ -and $_.created_100ns}
  foreach($group in ($rows|Group-Object -Property pid,created_100ns)){
    # Preserve append order even when the wall clock moves backwards.
    $data=@($group.Group)
    $first=$data[0];$last=$data[-1]
    $cpuTicks=0.0;$seconds=0.0;$gaps=0
    $previous=$null
    $baselines=@{}
    $pairs=foreach($row in $data){
      if(!$row.event -or $row.event -in 'legacy','host_start','ui_open','periodic','enabled'){
        if($row.event -eq 'enabled'){$previous=$null}
        if($previous){
          $dt=[long]$row.at-[long]$previous.at
          $dc=[long]$row.cpu_100ns-[long]$previous.cpu_100ns
          if($dt -lt 295 -or $dt -gt 330 -or $dc -lt 0){$gaps++}else{
             $seconds+=$dt;$cpuTicks+=$dc
          }
        }
        $previous=$row
      }
      if($null -eq $row.request){continue}
      # Request numbers for each event family are independent within a process.
      $key=($row.event -split '_',2)[0]+':'+$row.request
      if($row.event -in 'location_begin','theme_before','power_before','ui_closed'){$baselines[$key]=$row;continue}
      $before=$baselines[$key]
      if(!$before){continue}
      [pscustomobject]@{Role=$kind;PID=$row.pid;Created100ns=$row.created_100ns;Request=$row.request;At=Get-SampleTime $row;Event=$row.event
        ScanSource=$row.scan.source
        DeviceChanges=$row.scan.device_changes
        DisplayChanges=$row.scan.display_changes
        Before=$before.handles;After=$row.handles;Delta=([long]$row.handles-[long]$before.handles)
        ThreadDelta=if($null -ne $row.resources.threads -and $null -ne $before.resources.threads){[long]$row.resources.threads-[long]$before.resources.threads}
        PrivateWsDeltaBytes=if($null -ne $row.private_ws -and $null -ne $before.private_ws){[long]$row.private_ws-[long]$before.private_ws}
        CommitDeltaBytes=if($null -ne $row.commit -and $null -ne $before.commit){[long]$row.commit-[long]$before.commit}
        Changes=Get-KindChange $before $row}
    }
    $ws=$data|Where-Object {$null -ne $_.private_ws}|Measure-Object private_ws -Maximum -Average
    $counts=$data|Measure-Object handles -Maximum -Minimum
    $periodic=@($data|Where-Object {$_.event -eq 'periodic' -or !$_.event -or $_.event -eq 'legacy'})
    $threadCounts=@($data|ForEach-Object {if($null -ne $_.resources.threads){$_.resources.threads}})
    $settled=@($pairs|Where-Object Event -eq 'location_settled')
    $powerPairs=@($pairs|Where-Object Event -eq 'power_after')
    $ui120=@($pairs|Where-Object Event -eq 'ui_settled_120s')
    $ui180=@($pairs|Where-Object Event -eq 'ui_settled_180s')
    $ui300=@($pairs|Where-Object Event -eq 'ui_settled_300s')
    $themeSettled=@($pairs|Where-Object Event -eq 'theme_settled')
    $theme60=@($pairs|Where-Object Event -eq 'theme_settled_60s')
    $status=if($last.event -in 'ui_close','host_exit'){'close recorded'}elseif(!$last.event -or $last.event -eq 'legacy'){'legacy'}else{'no closing sample'}
    [pscustomobject]@{
      Process=$kind;PID=$first.pid;Version=($first.version -join '.')
      First=Get-SampleTime $first;Last=Get-SampleTime $last
      EndState=$status;Samples=$data.Count;PeriodicSamples=$periodic.Count;ExcludedIntervals=$gaps
      PrivateSamples=$ws.Count
      AvgPrivateMiB=if($ws.Count){[math]::Round($ws.Average/1MB,2)}
      MaxPrivateMiB=if($ws.Count){[math]::Round($ws.Maximum/1MB,2)}
      FirstHandles=$first.handles;LastHandles=$last.handles;MaxHandles=$counts.Maximum
      PeriodicHandleDelta=if($periodic.Count -ge 2){[long]$periodic[-1].handles-[long]$periodic[0].handles}
      KindChanges=Get-KindChange $first $last
      MaxThreads=if($threadCounts.Count){($threadCounts|Measure-Object -Maximum).Maximum}
      LastUSER=$last.resources.user;LastGDI=$last.resources.gdi
      PowerScanPairs=$powerPairs.Count
      PowerScanSources=(@($powerPairs|Where-Object ScanSource|Group-Object ScanSource|Sort-Object Name|ForEach-Object {"$($_.Name)=$($_.Count)"}) -join ', ')
      LastPowerScanDelta=if($powerPairs.Count){$powerPairs[-1].Delta}
      UiSettled120sPairs=$ui120.Count
      LastUiSettled120sDelta=if($ui120.Count){$ui120[-1].Delta}
      UiSettled180sPairs=$ui180.Count
      LastUiSettled180sDelta=if($ui180.Count){$ui180[-1].Delta}
      UiSettled300sPairs=$ui300.Count
      LastUiSettled300sDelta=if($ui300.Count){$ui300[-1].Delta}
      ThemeAttempts=@($data|Where-Object event -eq 'theme_before').Count
      ThemeErrors=@($data|Where-Object event -eq 'theme_failed').Count
      ThemeSettledPairs=$themeSettled.Count
      LastThemeSettledDelta=if($themeSettled.Count){$themeSettled[-1].Delta}
      ThemeSettled60sPairs=$theme60.Count
      LastThemeSettled60sDelta=if($theme60.Count){$theme60[-1].Delta}
      LocationAttempts=@($data|Where-Object event -eq 'location_begin').Count
      LocationErrors=@($data|Where-Object {$_.event -in 'location_denied','location_error','location_failed','location_timeout'}).Count
      SettledPairs=$settled.Count
      LastSettledDelta=if($settled.Count){$settled[-1].Delta}
      SingleCorePercent=if($seconds){[math]::Round($cpuTicks/100000/$seconds,5)}
    }
    if($Details){$pairs}
  }
}
