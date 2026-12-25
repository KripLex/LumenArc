#Requires -Version 7.4
# Review probes, Windows only. Build the debug binary first and supply Python 3.
param([Parameter(Mandatory)][string]$Python,[string]$Project="$PSScriptRoot\../..")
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
function Set-ReviewMode($Mode) {
    [IO.File]::WriteAllText("$demo/link.txt",$Mode)
    $null=Invoke-LumenArcProbe RefreshPeripherals
    $want=if($Mode -eq 'usb'){'usb'}else{'2.4G'}
    Wait-ReviewState {param($v,$c) !$c.pending -and $c.status.connection -eq $want}
}
function Enable-ReviewRule([int]$Hz) {
    $rule=@{plan=@{mode=1;times=@(420,1140);offsets=@(0,0)};hz=@($Hz,$Hz)}
    $null=Invoke-ReviewAction @{Control=@{Plan=@(0,$rule)}}
    $null=Invoke-ReviewAction @{Control=@{Enable=1}}
}
foreach($scenario in 'binding','storage','defer','scan','rates') {
    . "$project/scripts/common/test-host.ps1" -Suite events
    $exe=$binary
    $d=(New-Item -ItemType Directory -Path "$base/$scenario").FullName
    Set-LumenArcTestDirectory $d
    $script:hostProcess=$null
    try {
        if (!$d.StartsWith("$base\") -or $env:LUMENARC_TEST_DIR -ne $d -or $env:SOLUME_TEST_DIR -ne $d){throw 'Isolation failed'}
        [IO.File]::WriteAllText("$d/mock-ac","1")
        if ($scenario -eq 'rates') {
            $rule=@{plan=@{mode=0;times=@(420,1140);offsets=@(0,0)};rates=@(@(120000,120000),@(120000,120000))}
            $profile=@{rule=$rule;verified=@(119745..120000);original=$null;hold=$null}
            @{ 'mock-0'=$profile } | ConvertTo-Json -Depth 10 | Set-Content "$d/refresh.json"
            [IO.File]::WriteAllText("$d/mock-refresh-keep","1")
            Start-LumenArcHost
            $view=Wait-ReviewState {param($v) !$v.display.busy -and $v.display.monitors.Count -eq 2}
            $reply=Invoke-LumenArcProbe @{Display=@{Apply=@('mock-0',120000,144000)}}
            if($reply.msg -notlike '*上限*'){throw 'Rate cap ignored'}
            $count=(Get-Content "$d/refresh.json" -Raw | ConvertFrom-Json).'mock-0'.verified.Count
            Stop-LumenArcHost
            Start-LumenArcHost
            $view=Invoke-LumenArcProbe Get
            if($count -ne 256 -or $view.display.storage_error){throw 'Rate file broken'}
            "RATES before=256 saved=$count storage_error_on_restart=$($view.display.storage_error) status=$($view.display.status)"
            continue
        }
        $null=New-Item -ItemType Directory "$d/devices"
        Copy-Item -LiteralPath "$project/docs/adapters/v2-demo" -Destination "$d/devices" -Recurse
        $demo="$d/devices/v2-demo"
        (Get-Content "$demo/device.toml" -Raw).Replace('C:\Python312\python.exe',$Python) | Set-Content "$demo/device.toml"
        if($scenario -eq 'defer') {
            $insert=@'
        with open("attempts.txt", "a") as out:
            print(request["to"], file=out)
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
        switch($scenario) {
            'binding' {
                $null=Invoke-ReviewAction @{Control=@{Apply=@(1,2000)}}
                $null=Wait-ReviewState {param($v,$c) !$c.pending -and $c.status.polling_rate -eq 2000}
                $view=Set-ReviewMode receiver
                $session=$view.peripherals[2].readings[1].session
                $null=Invoke-ReviewAction @{Control=@{Apply=@($session,125)}}
                $null=Wait-ReviewState {param($v,$c) !$c.pending -and $c.status.polling_rate -eq 125}
                $view=Set-ReviewMode usb
                # Capture exactly the command built by the confirmation button.
                $savedCommand=@{Adapter=@($view.adapters.cards[2].hash,@{RestoreChecked=@(0,$view.peripherals[2].readings[0].session,2000)})}
                $initial=$view.peripherals[2].readings[0].session
                $view=Set-ReviewMode receiver
                $before=$view.peripherals[2].readings[1].rates -join ','
                $reply=Invoke-LumenArcProbe $savedCommand
                if($reply.msg -notlike '*变化*'){throw 'Stale restore accepted'}
                $view=Wait-ReviewState {param($v,$c) !$c.pending -and $c.status.connected}
                if(($view.peripherals[2].readings[1].rates -join ',') -ne $before){throw 'Wrong slot restored'}
                "BINDING confirmation=USB session=$initial accepted=receiver session=$session before=$before after=$($view.peripherals[2].readings[1].rates -join ',')"
            }
            'storage' {
                Enable-ReviewRule 2000
                $null=Wait-ReviewState {param($v,$c) !$c.pending -and $c.status.polling_rate -eq 2000}
                $null=New-Item -ItemType Directory "$d/mock-fail-save-peripherals"
                $reply=Invoke-LumenArcProbe @{Adapter=@($fingerprint,@{RestoreChecked=@(0,1,2000)})}
                $reply=Wait-ReviewState {param($v,$c) !$c.pending -and $c.error -like '*保存失败*'}
                if(!$reply.peripherals[2].armed -or (Get-Content "$demo/simulated-state.json" -Raw|ConvertFrom-Json).rates[0] -ne 2000){throw 'Restore without durable disable'}
                Stop-LumenArcHost
                Start-LumenArcHost
                $view=Wait-ReviewState {param($v,$c) !$c.pending -and $c.status.polling_rate -eq 2000}
                "STORAGE after_restart=$($view.adapters.cards[2].status.polling_rate) enabled=$($view.peripherals[2].armed)"
            }
            'defer' {
                Enable-ReviewRule 2000
                Start-Sleep -Milliseconds 2200
                $null=Invoke-LumenArcProbe Pause
                Start-Sleep -Milliseconds 500
                if(@(Get-Content "$demo/attempts.txt").Count -ne 1){throw 'Unbounded retry'}
                "DEFER interval=5s elapsed=2.2s commands=$(@(Get-Content "$demo/attempts.txt").Count)"
            }
            'scan' {
                for($i=0;$i -lt 16;$i++){ $null=New-Item -ItemType Directory "$d/devices/spare$i" }
                $null=Invoke-LumenArcProbe RefreshPeripherals
                $view=Wait-ReviewState {param($v) $v.adapters.warning -like '*16*'}
                $grants=Get-Content "$d/adapter-access.json" -Raw
                Move-Item -LiteralPath "$d/devices/spare0" -Destination "$d/spare0"
                $null=Invoke-LumenArcProbe RefreshPeripherals
                $view=Wait-ReviewState {param($v,$c) $c.manifest.device.id -eq 'demo.dual'}
                if(!$view.adapters.cards[2].trusted -or !$view.adapters.cards[2].write){throw 'Grant lost'}
                "SCAN overflow_grants=$grants original_fingerprint=$($fingerprint -eq $view.adapters.cards[2].hash) trusted_after_recovery=$($view.adapters.cards[2].trusted)"
            }
        }
    } catch {
        throw "CHECK FAILED $scenario $($_.Exception.Message) $($_.ScriptStackTrace)"
    } finally {
        try {if($hostProcess){Stop-LumenArcHost}} finally {Restore-LumenArcTestDirectory}
    }
}
