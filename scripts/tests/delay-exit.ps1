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
    & "$PSScriptRoot/build-delay.ps1" -Project $project -Destination $exe -TestRoot $d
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

    $worker.StandardInput.Write(($plan|ConvertTo-Json -Compress))
    $worker.StandardInput.Close()
    if(!$worker.WaitForExit(45000)){throw 'worker timeout'}
    Start-Sleep -Seconds 5
    $left=@(Get-Process -Name LumenArc -ErrorAction SilentlyContinue | Where-Object {$_.Path -eq $exe})
    "stdout=$($worker.StandardOutput.ReadToEnd()) unchanged=$((Get-FileHash $exe).Hash -eq $oldHash)"
    if(!$worker.ExitCode -or $hostProcess.HasExited -or $left.Count -ne 1 -or $left[0].Id -ne $hostProcess.Id -or
        (Get-FileHash $exe).Hash -ne $oldHash -or !(Invoke-LumenArcProbe Get).started){throw 'F1 abandoned handoff stopped host'}
    if((Get-Content "$d/lumenarc.log" -Raw) -notlike '*更新交接未确认*'){throw 'Delay did not exercise prepared handoff'}
    # Read the complete prepare response, then disconnect without committing.
    Move-Item "$d/mock-delay-exit" "$d/cleared"
    $guard=[Threading.Mutex]::new($false,"Local\Solume.Updater.$tag")
    $pipe=[IO.Pipes.NamedPipeClientStream]::new('.',(Get-Content "$d/pipe-name" -Raw),[IO.Pipes.PipeDirection]::InOut)
    try {
        $pipe.Connect(2000)
        $frame=[Text.Encoding]::UTF8.GetBytes((@{UpdateExit=$exe}|ConvertTo-Json -Compress))
        $pipe.Write([BitConverter]::GetBytes([int]$frame.Length),0,4)
        $pipe.Write($frame,0,$frame.Length)
        $length=[byte[]]::new(4)
        $pipe.ReadExactly($length,0,4)
        $body=[byte[]]::new([BitConverter]::ToInt32($length,0))
        $pipe.ReadExactly($body,0,$body.Length)
        if(([Text.Encoding]::UTF8.GetString($body)|ConvertFrom-Json).msg -ne '已准备更新'){throw 'F1 missing prepare'}
    } finally { $pipe.Dispose(); $guard.Dispose() }
    if(!(Invoke-LumenArcProbe Get).started -or $hostProcess.HasExited){throw 'F1 disconnect before commit stopped host'}
    'PASS disconnect after prepare preserved host'
    "Fixture $d"
    "HANDOFF exit=$($worker.ExitCode) oldExited=$($hostProcess.HasExited) hosts=$($left.Count) error=$(Get-Content "$d/test-worker-error.txt" -Raw) result=$(Test-Path "$d/update-result.txt")"
    Get-Content "$d/lumenarc.log" -Tail 5
} finally {
    try { if($hostProcess -and !$hostProcess.HasExited){Stop-LumenArcHost}
          elseif(@(Get-Process -Name LumenArc -ErrorAction SilentlyContinue | Where-Object {$_.Path -eq $exe}).Count){$null=Invoke-LumenArcProbe Quit}
    } finally {Restore-LumenArcTestDirectory}
}
