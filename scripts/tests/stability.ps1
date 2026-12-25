param([string]$Binary)
. "$PSScriptRoot/../common/test-host.ps1" -Suite events
if($Binary){$exe=(Resolve-Path -LiteralPath $Binary).Path}
# Keep every change in the test host's disposable directory.
Start-LumenArcHost
try {
  $v=Invoke-LumenArcProbe Get
  if(!$v.started -or !$v.cfg.sampling -or ($v.cfg.PSObject.Properties.Name -contains 'tray_only') -or $v.storage_error){throw 'New defaults'}
  $sample=Get-Content "$d/host.jsonl" -First 1|ConvertFrom-Json
  if(!$sample.private_ws -or $sample.pid -ne $hostProcess.Id -or !$sample.handles){throw 'Host counters'}
  [IO.File]::WriteAllText("$d/fail-0",'1')
  $v=Invoke-LumenArcProbe @{Paint=@(0,$false)}
  if(!$v.errors[0] -or $v.retry[0] -ne $false -or $v.state.switched[0]){throw 'Failed paint history'}
  [IO.File]::Move("$d/fail-0","$d/failed-once")
  $v=Invoke-LumenArcProbe @{Retry=0}
  if($v.errors[0] -or $v.actual[0] -or !$v.state.switched[0][1] -or !$v.state.switched[0][2]){throw 'Retry'}
  $stamp=$v.state.switched[0][1]
  $v=Invoke-LumenArcProbe @{Paint=@(0,$false)}
  if($v.state.switched[0][1] -ne $stamp){throw 'No-op changed history'}
  [IO.File]::WriteAllText("$d/watch-offline",'1')
  if((Invoke-LumenArcProbe Check).watching){throw 'Watcher offline'}
  [IO.File]::Move("$d/watch-offline","$d/watch-restored")
  if(!(Invoke-LumenArcProbe Check).watching){throw 'Watcher restored'}
  "PASS per-target retry, timestamps, sampling and health"
  # Block a temporary file without touching the real filesystem ACLs.
  [IO.Directory]::CreateDirectory("$d/mock-fail-save-state")|Out-Null
  $v=Invoke-LumenArcProbe Pause
  if(!$v.storage_error){throw 'Missing persistence warning'}
  [IO.Directory]::Move("$d/mock-fail-save-state","$d/mock-blocker")
  $v=Invoke-LumenArcProbe Check
  if($v.storage_error -or !(Get-Content "$d/state.json" -Raw|ConvertFrom-Json).paused){throw 'State recovery'}
  $v=Invoke-LumenArcProbe Resume
  $plan=$v.cfg
  $plan.plans[0].mode=1
  $plan.plans[1].mode=2
  $plan.manual=@(31.23,121.47)
  $plan.auto=$true
  $plan.sampling=$false
  $v=Invoke-LumenArcProbe @{Import=$plan}
  if($v.cfg.auto -or !$v.cfg.sampling -or !$v.next[0] -or !$v.next[1] -or (Test-Path "$d/mock-run") -or !(Test-Path "$d/before-import.toml")){throw 'Import policy'}
  $hash=(Get-FileHash "$d/config.toml").Hash
  $plan.manual=@(91,12)
  $v=Invoke-LumenArcProbe @{Import=$plan}
  if($v.msg -notlike '*失败*' -or (Get-FileHash "$d/config.toml").Hash -ne $hash){throw 'Invalid import replaced config'}
  "PASS write failure recovery, import validation and local preferences"
  Stop-LumenArcHost
  [IO.File]::WriteAllText("$d/host.jsonl",('x'*524288))
  Start-LumenArcHost
  $v=Invoke-LumenArcProbe Get
  if(!(Test-Path "$d/host.previous.jsonl") -or (Get-Item "$d/host.jsonl").Length -gt 524288){throw 'Sample rotation'}
  $v.cfg.sampling=$false
  $v=Invoke-LumenArcProbe @{Save=$v.cfg}
  $v=Invoke-LumenArcProbe ClearSamples
  Stop-LumenArcHost
  [IO.File]::WriteAllText("$d/state.json",'{')
  Start-LumenArcHost
  $v=Invoke-LumenArcProbe Get
  if($v.cfg.sampling -or (Test-Path "$d/host.jsonl") -or ($v.cfg.plans.mode -join '') -ne '00'){throw 'Corrupt state changed sampling preference'}
  "PASS rotation, opt-out persists across restart and corrupt state recovery"
  "PASS $d"
}finally{try{Stop-LumenArcHost}finally{Restore-LumenArcTestDirectory}}
