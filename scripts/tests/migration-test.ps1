# PowerShell 7. Exercise upgrades using only isolated, file-backed settings.
param([string]$Binary,[string]$LegacyBinary)
. "$PSScriptRoot/../common/test-host.ps1" -Suite migration
if($Binary){$exe=(Resolve-Path -LiteralPath $Binary).Path}
$root=$d
$release=$exe
$legacy="$root/legacy-solume"
$prior='"D:\旧版 应用\Solume.exe" --background'
$testExe="$root/新版本 应用/LumenArc.exe"
$null=New-Item -Path "$root/新版本 应用" -ItemType Directory -Force
Copy-Item -LiteralPath $release -Destination $testExe
$expected='"'+[IO.Path]::GetFullPath($testExe)+'" --background'
$sample='{"at":11,"pid":22,"created_100ns":33,"cpu_100ns":44,"handles":55,"private_ws":66,"commit":77,"total_ws":88,"page":0,"version":[0,6,1]}'
try {
  $d=$legacy
  Set-LumenArcTestDirectory $d
  if($LegacyBinary){
    $exe=(Resolve-Path -LiteralPath $LegacyBinary).Path
    if((Get-FileHash $exe).Hash -ne 'A7BBB0593DAA2AF249524E89DA849D4FE74CE3436638CA3D43BCCBEC82519B16'){throw 'Expected the released Solume 0.7.0 test binary'}
  }
  Start-LumenArcHost
  try {
    $v=Invoke-LumenArcProbe Pause
    $v.cfg.auto=$true
    $v.cfg.manual=@(30.12,120.16)
    $v.cfg.appearance=2
    $v.cfg.plans[0].mode=1
    $v.cfg.plans[0].times=@(394,1227)
    $v.cfg.plans[1].mode=2
    $v.cfg.plans[1].offsets=@(-12,34)
    $v.cfg.sampling=$false
    $v=Invoke-LumenArcProbe @{Save=$v.cfg}
    if(!$v.startup -or $v.msg -ne '已保存'){throw 'Failed to seed legacy plan'}
    if($LegacyBinary){
      $attempt=Start-Process -FilePath $testExe -ArgumentList '--settings' -WindowStyle Hidden -PassThru
      if(!$attempt.WaitForExit(3000) -or $attempt.ExitCode -ne 3 -or $hostProcess.HasExited -or (Test-Path "$d/.solume-migration-v1")){throw 'Concurrent old host'}
      'PASS old host detected before opening the new profile'
    }
  }finally{Stop-LumenArcHost}
  foreach($n in 'host.previous.jsonl','ui.jsonl','ui.previous.jsonl'){Set-Content "$legacy/$n" $sample -Encoding utf8NoBOM}
  Copy-Item "$legacy/config.toml" "$legacy/before-import.toml"
  Set-Content "$legacy/previous.log" old
  if(!$LegacyBinary){Set-Content "$legacy/solume.log" fixture}
  $hashes=Get-ChildItem $legacy -File|Get-FileHash
  $d=$root
  Set-LumenArcTestDirectory $d
  $exe=$testExe
  [IO.File]::WriteAllText("$d/mock-run-solume", $prior)
  Start-LumenArcHost
  try {
    $v=Invoke-LumenArcProbe Get
    if(!$v.state.paused -or $v.cfg.sampling -or $v.cfg.appearance -ne 2 -or $v.cfg.manual[1] -ne 120.16 -or ($v.cfg.plans.mode -join '') -ne '12' -or $v.cfg.plans[0].times[0] -ne 394 -or $v.cfg.plans[1].offsets[1] -ne 34){throw 'Lost settings or state'}
    foreach($n in 'config.toml','host.previous.jsonl','host.jsonl','ui.jsonl','ui.previous.jsonl','previous.log','before-import.toml'){
      if((Get-FileHash "$legacy/$n").Hash -ne (Get-FileHash "$d/$n").Hash){throw "Mismatch $n"}
    }
    if(!(Get-Content -Raw "$d/lumenarc.log").StartsWith((Get-Content -Raw "$legacy/solume.log"))){throw 'Old log not retained'}
    if(!$v.startup -or (Test-Path "$d/mock-run-solume") -or (Get-Content "$d/mock-run" -Raw) -ne $expected){throw 'Startup migration'}
    'PASS plans, manual location, pause, appearance, sampling preference, four histories, logs, backup, quoted login path'
    $null=Invoke-LumenArcProbe ClearSamples
    $v.cfg.appearance=1
    $null=Invoke-LumenArcProbe @{Save=$v.cfg}
  }finally{Stop-LumenArcHost}
  Start-LumenArcHost
  try {
    $v=Invoke-LumenArcProbe Get
    if($v.cfg.appearance -ne 1 -or (Get-ChildItem "$d/*.jsonl") -or !$v.startup){throw 'Repeated migration'}
    foreach($h in $hashes){if($h.Hash -ne (Get-FileHash -LiteralPath $h.Path).Hash){throw 'Legacy file changed'}}
    'PASS second launch preserves edits, cleared samples and original files'
  }finally{Stop-LumenArcHost}
  foreach($case in 'removed','disabled','foreign','conflict','fail-run-write','fail-run-delete','duplicate','off'){
    $d=Join-Path $root $case
    Set-LumenArcTestDirectory $d
    $null=New-Item -ItemType Directory "$d/legacy-solume" -Force
    $config=Get-Content "$legacy/config.toml" -Raw
    if($case -eq 'off'){$config=$config.Replace('auto = true','auto = false')}
    [IO.File]::WriteAllText("$d/legacy-solume/config.toml",$config)
    $old=if($case -eq 'foreign'){'"D:\Other.exe" --background'}else{$prior}
    if($case -notin 'removed','off'){[IO.File]::WriteAllText("$d/mock-run-solume",$old)}
    if($case -eq 'disabled'){Set-Content "$d/mock-disabled-solume" 1}
    if($case -eq 'conflict'){[IO.File]::WriteAllText("$d/mock-run",'"D:\keep.exe" --background')}
    if($case -eq 'duplicate'){[IO.File]::WriteAllText("$d/mock-run",$expected)}
    if($case -like 'fail-*'){Set-Content "$d/$case" 1}
    Start-LumenArcHost
    try {
      $v=Invoke-LumenArcProbe Get
      if($case -eq 'duplicate'){
        if(!$v.startup -or (Test-Path "$d/mock-run-solume")){throw 'Duplicate not resolved'}
      }else{
        if($v.startup -or $v.cfg.auto -ne ($case -ne 'off')){throw "Unexpected preference $case"}
        if($case -eq 'conflict'){
          if((Get-Content "$d/mock-run" -Raw) -ne '"D:\keep.exe" --background'){throw 'Foreign item overwritten'}
        }elseif(Test-Path "$d/mock-run"){throw "Unexpected enable $case"}
        if($case -notin 'removed','off' -and (Get-Content "$d/mock-run-solume" -Raw) -ne $old){throw "Lost old entry $case"}
      }
    }finally{Stop-LumenArcHost}
    if($case -like 'fail-*'){
      [IO.File]::Move("$d/$case","$d/blocker-cleared")
      Start-LumenArcHost
      try {
        if(!(Invoke-LumenArcProbe Get).startup -or (Test-Path "$d/mock-run-solume")){throw 'Failed retry'}
      }finally{Stop-LumenArcHost}
    }
    "PASS login $case"
  }
  "PASS $root"
}finally{Restore-LumenArcTestDirectory}
