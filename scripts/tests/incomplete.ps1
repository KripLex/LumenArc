#Requires -Version 7.4
# Review probes, Windows only. Build the debug binary first and supply Python 3.
param([Parameter(Mandatory)][string]$Python,[string]$Project="$PSScriptRoot/../..")
$ErrorActionPreference='Stop'
$project=(Resolve-Path -LiteralPath $Project).Path
$Python=(Resolve-Path -LiteralPath $Python).Path
$binary=(Resolve-Path "$project/target/debug/lumenarc.exe").Path
$base=(New-Item -ItemType Directory -Path "$project/target/cases-$([guid]::NewGuid())").FullName
"Isolated fixtures: $base"
function Wait-ReviewState([scriptblock]$Condition) {
    for($n=0;$n -lt 90;$n++) {
        Start-Sleep -Milliseconds 110
        $view=Invoke-LumenArcProbe Get
        $card=$view.adapters.cards[2]
        if(& $Condition $view $card){return $view}
    }
    throw "Timed out waiting for $Condition"
}
function Invoke-ReviewAction($Action) {
    $result=Invoke-LumenArcProbe @{Adapter=@($fingerprint,$Action)}
    if($result.msg -match '无效|不可|失败|异常|请先|等待|变化|拒绝|不支持|只读'){throw $result.msg}
    $result
}
function Enable-ReviewRule([int]$Hz) {
    $rule=@{plan=@{mode=1;times=@(420,1140);offsets=@(0,0)};hz=@($Hz,$Hz)}
    $null=Invoke-ReviewAction @{Control=@{Plan=@(0,$rule)}}
    $null=Invoke-ReviewAction @{Control=@{Enable=1}}
}
$failures=@()
foreach($scenario in 'defer') {
    . "$project/scripts/common/test-host.ps1" -Suite events
    $exe=$binary
    $d=(New-Item -ItemType Directory -Path "$base/$scenario").FullName
    Set-LumenArcTestDirectory $d
    $script:hostProcess=$null
    try {
        if (!$d.StartsWith("$base\") -or $env:LUMENARC_TEST_DIR -ne $d -or $env:SOLUME_TEST_DIR -ne $d){throw 'Isolation failed'}
        [IO.File]::WriteAllText("$d/mock-ac","1")
        $null=New-Item -ItemType Directory "$d/devices"
        Copy-Item -LiteralPath "$project/docs/adapters/v2-demo" -Destination "$d/devices" -Recurse
        $demo="$d/devices/v2-demo"
        (Get-Content "$demo/device.toml" -Raw).Replace('C:\Python312\python.exe',$Python) | Set-Content "$demo/device.toml"
        if($scenario -eq 'defer') {
            $insert=@'
        with open("attempts.txt", "a") as out:
            print(request["to"], __import__("time").time(), file=out)
        return {"success":False,"deferred":True}
'@
            (Get-Content "$demo/adapter.py" -Raw).Replace('        rate = request["to"]',$insert) | Set-Content "$demo/adapter.py"
        }
        Start-LumenArcHost
        $view=Wait-ReviewState {param($v,$c) $c.manifest.device.id -eq 'demo.dual' -and !$c.trusted}
        $fingerprint=$view.adapters.cards[2].hash
        $null=Invoke-ReviewAction Run
        $null=Wait-ReviewState {param($v,$c) !$c.pending -and $c.status.connected}
        $null=Invoke-ReviewAction AllowWrite
        $null=Wait-ReviewState {param($v,$c) !$c.pending -and $c.write -and $c.status.connected}
        Enable-ReviewRule 2000
        $null=Wait-ReviewState {param($v,$c) !$c.pending -and (Test-Path "$demo/attempts.txt")}
        $timer=[Diagnostics.Stopwatch]::StartNew()
        foreach($i in 1..16){$null=New-Item -ItemType Directory "$d/devices/empty$i"}
        $null=Invoke-LumenArcProbe RefreshPeripherals
        $null=Wait-ReviewState {param($v,$c) $v.adapters.warning -like '*超过*'}
        Move-Item "$d/devices/empty16" "$d/removed"
        $null=Invoke-LumenArcProbe RefreshPeripherals
        $v=Wait-ReviewState {param($v,$c) $c.write -and !$c.pending -and $v.peripherals[2].readings[0].session -eq 1}
        $null=Wait-ReviewState {param($v,$c) !$c.pending -and @(Get-Content "$demo/attempts.txt").Count -ge 2}
        $attempts=@(Get-Content "$demo/attempts.txt")
        $gap=[double]($attempts[1].Split(' ')[1]) - [double]($attempts[0].Split(' ')[1])
        if($attempts.Count -ne 2 -or $gap -lt 5){throw "F5 invalid backoff $gap seconds"}
        $null=Invoke-LumenArcProbe Pause
        "attempts=$(@(Get-Content "$demo/attempts.txt").Count) elapsed=$($timer.ElapsedMilliseconds) session=$($v.peripherals[2].readings[0].session) hz=$(Get-Content "$demo/attempts.txt")"
    } catch {
        $failures += "CHECK FAILED $scenario $($_.Exception.Message) $($_.ScriptStackTrace)"
    } finally {
        try {if($hostProcess){Stop-LumenArcHost}} finally {Restore-LumenArcTestDirectory}
    }
}

if($failures.Count){throw ($failures -join [Environment]::NewLine)}
