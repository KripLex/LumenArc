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
    $worker=[Diagnostics.Process]::Start($info)
    $worker.StandardOutput.Dispose()
    $worker.StandardInput.Write(($plan|ConvertTo-Json -Compress))
    $worker.StandardInput.Close()
    if(!$worker.WaitForExit(45000)){throw 'worker timeout'}
    for($i=0;$i -lt 100;$i++){
        if(@(Get-Process -Name LumenArc -ErrorAction SilentlyContinue | Where-Object {$_.Path -eq $exe -and $_.Id -ne $hostProcess.Id}).Count){break}
        Start-Sleep -Milliseconds 100
    }
    $left=@(Get-Process -Name LumenArc -ErrorAction SilentlyContinue | Where-Object {$_.Path -eq $exe})
    if(!$worker.ExitCode -or !$hostProcess.HasExited -or $left.Count -ne 1 -or
       (Get-Content "$d/update-result.txt" -Raw) -ne "更新失败，已保留或恢复旧版本" -or (Get-FileHash $exe).Hash -ne $oldHash -or
       !(Invoke-LumenArcProbe Get).started){throw 'R6 old host missing after broken handoff'}
    "Fixture $d"
    "HANDOFF exit=$($worker.ExitCode) oldExited=$($hostProcess.HasExited) hosts=$($left.Count) error=$(Get-Content "$d/test-worker-error.txt" -Raw) result=$(Test-Path "$d/update-result.txt")"
    Get-Content "$d/lumenarc.log" -Tail 5
} finally {
    try { if($hostProcess -and !$hostProcess.HasExited){Stop-LumenArcHost}
          elseif(@(Get-Process -Name LumenArc -ErrorAction SilentlyContinue | Where-Object {$_.Path -eq $exe}).Count){$null=Invoke-LumenArcProbe Quit}
    } finally {Restore-LumenArcTestDirectory}
}
