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
foreach($scenario in 'stale','defer','grant','revoke','readonly') {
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
            'stale' {
                Enable-ReviewRule 2000
                $v=Wait-ReviewState {param($v,$c) !$c.pending -and $c.status.polling_rate -eq 2000}
                $command=@{Adapter=@($fingerprint,@{RestoreChecked=@(0,1,2000)})}
                'receiver' | Set-Content "$demo/link.txt"
                $reply=Invoke-LumenArcProbe $command
                $after=Wait-ReviewState {param($v,$c) !$c.pending -and $c.error -like '*未执行*'}
                $rates=(Get-Content "$demo/simulated-state.json" -Raw|ConvertFrom-Json).rates
                if(($rates -join ',') -ne '2000,500'){throw 'R2 stale restore changed hardware'}
                $disk=(Get-Content "$d/peripherals.json" -Raw|ConvertFrom-Json).profiles.'demo.dual'[0]
                if(!$disk.enabled -or $after.adapters.cards[2].pending -or $after.adapters.cards[2].error -notlike '*未执行*'){throw 'R2 stale confirmation changed plan'}
                "STALE old_enabled=$($v.peripherals[2].armed) msg=[$($reply.msg)] disk_enabled=$($disk.enabled) result=$($after.adapters.cards[2].error) rates=$((Get-Content "$demo/simulated-state.json" -Raw|ConvertFrom-Json).rates -join ',')"
            }
            'defer' {
                Enable-ReviewRule 2000
                $null=Wait-ReviewState {param($v,$c) !$c.pending -and (Test-Path "$demo/attempts.txt")}
                $timer=[Diagnostics.Stopwatch]::StartNew()
                foreach($i in 1..4){
                    Start-Sleep -Milliseconds 360
                    $null=Invoke-LumenArcProbe ScanPower
                }
                Start-Sleep -Milliseconds 450
                $null=Invoke-LumenArcProbe Pause
                if(@(Get-Content "$demo/attempts.txt").Count -ne 1){throw 'R3 retry on rescan'}
                "RESCAN commands=$(@(Get-Content "$demo/attempts.txt").Count) elapsed_ms=$($timer.ElapsedMilliseconds) interval=5s"
            }
            'grant' {
                $null=New-Item -ItemType Directory "$d/devices/broken"
                $original=Get-Content "$demo/device.toml" -Raw
                Add-Content "$demo/device.toml" '# revised'
                $null=Invoke-LumenArcProbe RefreshPeripherals
                $changed=Wait-ReviewState {param($v,$c) $c.hash -ne $fingerprint -and !$c.trusted}
                [IO.File]::WriteAllText("$demo/device.toml",$original)
                $null=Invoke-LumenArcProbe RefreshPeripherals
                $v=Wait-ReviewState {param($v,$c) $c.hash -eq $fingerprint -and !$c.pending}
                if($v.adapters.cards[2].trusted -or $v.adapters.cards[2].write){throw 'R7 stale grant revived'}
                "GRANT changed=$($changed.adapters.cards[2].trusted) restored_trusted=$($v.adapters.cards[2].trusted) write=$($v.adapters.cards[2].write) warning=$($v.adapters.warning)"
            }
            {$_ -in 'revoke','readonly'} {
                Enable-ReviewRule 2000
                $null=Wait-ReviewState {param($v,$c) !$c.pending -and $c.status.polling_rate -eq 2000}
                $null=New-Item -ItemType Directory "$d/mock-fail-save-peripherals"
                $op=if($scenario -eq 'revoke'){'Revoke'}else{'ReadOnly'}
                $reply=Invoke-LumenArcProbe @{Adapter=@($fingerprint,$op)}
                $saved=Get-Content "$d/adapter-access.json" -Raw | ConvertFrom-Json
                $card=$reply.adapters.cards[2]
                if($card.write -or $card.enabled -or $reply.peripherals[2].armed -or $saved.'demo.dual'.write -or
                   $card.trusted -ne ($op -eq 'ReadOnly') -or $reply.msg -notmatch '已撤销|已改为只读' -or $reply.msg -notlike '*未保存*'){throw "R8 misleading $op"}
                Move-Item -LiteralPath "$d/mock-fail-save-peripherals" -Destination "$d/cleared"
                $null=Wait-ReviewState {param($v,$c)
                    $slots=(Get-Content "$d/peripherals.json" -Raw|ConvertFrom-Json).profiles.'demo.dual'
                    $slots.Count -eq 2 -and !$slots[0].enabled -and !$slots[1].enabled
                }
                "REVOKE msg=$($reply.msg) trusted=$($reply.adapters.cards[2].trusted) armed=$($reply.peripherals[2].armed) connected=$($reply.adapters.cards[2].status.connected) diskGrant=$(Get-Content "$d/adapter-access.json" -Raw)"
            }
        }
    } catch {
        $failures += "CHECK FAILED $scenario $($_.Exception.Message) $($_.ScriptStackTrace)"
    } finally {
        try {if($hostProcess){Stop-LumenArcHost}} finally {Restore-LumenArcTestDirectory}
    }
}

if($failures.Count){throw ($failures -join [Environment]::NewLine)}
