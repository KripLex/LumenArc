#Requires -Version 7.4
param([string]$Project="$PSScriptRoot/../..")
$project=(Resolve-Path -LiteralPath $Project).Path
. "$project/scripts/common/test-host.ps1" -Suite smoke
$d=(New-Item -ItemType Directory "$project/target/handoff-$([guid]::NewGuid())").FullName
Set-LumenArcTestDirectory $d
$script:hostProcess=$null
try {
    $stage=(New-Item -ItemType Directory "$d/app/.lumenarc-update-123-456" -Force).FullName
    $exe="$d\app\LumenArc.exe"
    Copy-Item "$project/target/debug/lumenarc.exe" $exe
    Copy-Item $exe "$stage/updater.exe"
    # Invalid, inert portable payload. A working recovery path would reject
    # it before replacement and restart the old simulated host.
    [IO.File]::WriteAllText("$stage/LumenArc.exe","test")
    $oldHash=(Get-FileHash $exe).Hash
    $plan=@{file='LumenArc.exe';version='0.10.2';installed=$false;payload_hash=(Get-FileHash "$stage/LumenArc.exe").Hash.ToLowerInvariant();app_hash=('0'*64)}
    Start-LumenArcHost
    $v=Invoke-LumenArcProbe Get
    $tag=(Get-Content "$d/pipe-name" -Raw).Split('.')[-1]
    if(!$tag.StartsWith('test-') -or !$v.started){throw 'Isolation failure'}
    $info=[Diagnostics.ProcessStartInfo]::new("$stage/updater.exe",'--update-worker')
    $info.UseShellExecute=$false
    $info.CreateNoWindow=$true
    $info.RedirectStandardInput=$true
    $info.RedirectStandardOutput=$true
    [IO.File]::WriteAllText("$d/mock-slow-command","1")
    $slow=[Diagnostics.ProcessStartInfo]::new($exe)
    $slow.UseShellExecute=$false
    $slow.CreateNoWindow=$true
    $slow.ArgumentList.Add('--probe')
    $slow.ArgumentList.Add((ConvertTo-Json -InputObject @{Save=$v.cfg} -Compress -Depth 10))
    $clients=foreach($i in 1..3){[Diagnostics.Process]::Start($slow)}
    Start-Sleep -Milliseconds 100
    $worker=[Diagnostics.Process]::Start($info)

    $worker.StandardInput.Write(($plan|ConvertTo-Json -Compress))
    $worker.StandardInput.Close()
    if(!$worker.WaitForExit(45000)){throw 'worker timeout'}
    foreach($client in $clients){$null=$client.WaitForExit(12000)}
    Move-Item "$d/mock-slow-command" "$d/slow-done"
    Start-Sleep -Seconds 4
    $left=@(Get-Process -Name LumenArc -ErrorAction SilentlyContinue | Where-Object {$_.Path -eq $exe})
    "stdout=$($worker.StandardOutput.ReadToEnd())"
    if(!$worker.ExitCode -or $hostProcess.HasExited -or $left.Count -ne 1 -or $left[0].Id -ne $hostProcess.Id -or
        (Get-FileHash $exe).Hash -ne $oldHash -or !(Invoke-LumenArcProbe Get).started){throw 'F1 abandoned handoff stopped host'}
    "Fixture $d"
    "HANDOFF exit=$($worker.ExitCode) oldExited=$($hostProcess.HasExited) hosts=$($left.Count) error=$(Get-Content "$d/test-worker-error.txt" -Raw) result=$(Test-Path "$d/update-result.txt")"
    Get-Content "$d/lumenarc.log" -Tail 15
} finally {
    try { if($hostProcess -and !$hostProcess.HasExited){Stop-LumenArcHost}
          elseif(@(Get-Process -Name LumenArc -ErrorAction SilentlyContinue | Where-Object {$_.Path -eq $exe}).Count){$null=Invoke-LumenArcProbe Quit}
    } finally {Restore-LumenArcTestDirectory}
}
