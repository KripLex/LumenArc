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
foreach($scenario in 'late','held','blocked','duplicate','profile') {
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
        if($scenario -in 'late','held','blocked'){
            $code=(Get-Content "$demo/adapter.py" -Raw).Replace('        readings = [{}, {}]', '        if Path("switch").exists(): LINK.write_text("receiver"); Path("switch").unlink()' + "`n" + '        readings = [{}, {}]')
            if($scenario -eq 'blocked'){
                # Fail only the compensating save, after the disable reached disk.
                $code=$code.Replace('        if Path("switch").exists():', '        if Path("block").exists(): Path("../../mock-fail-save-peripherals").mkdir(); Path("block").unlink()' + "`n" + '        if Path("switch").exists(): Path("block").touch();')
            }
            Set-Content "$demo/adapter.py" $code
        }
        [IO.File]::WriteAllText("$d/mock-peripherals","1")
        Start-LumenArcHost
        $view=Wait-ReviewState {param($v,$c) $c.manifest.device.id -eq 'demo.dual' -and !$c.trusted}
        $fingerprint=$view.adapters.cards[2].hash
        $null=Invoke-ReviewAction Run
        $null=Wait-ReviewState {param($v,$c) !$c.pending -and $c.status.connected}
        $null=Invoke-ReviewAction AllowWrite
        $null=Wait-ReviewState {param($v,$c) !$c.pending -and $c.write -and $c.status.connected}
        Enable-ReviewRule 2000
        $v=Wait-ReviewState {param($v,$c) !$c.pending -and $c.status.polling_rate -eq 2000}
        $original=Get-Content "$demo/device.toml" -Raw
        if($scenario -in 'late','held','blocked'){
            $from=2000
            if($scenario -eq 'held'){
                $null=Invoke-ReviewAction @{Control=@{Apply=@(1,125)}}
                $v=Wait-ReviewState {param($v,$c) !$c.pending -and $c.status.polling_rate -eq 125 -and $v.peripherals[2].hold[0] -eq 125}
                $from=125
            }
            $prior=(Get-Content "$d/peripherals.json" -Raw|ConvertFrom-Json).profiles.'demo.dual'|ConvertTo-Json -Depth 10 -Compress
            Set-Content "$demo/switch" '1'
            $null=Invoke-LumenArcProbe @{Adapter=@($fingerprint,@{RestoreChecked=@(0,1,$from)})}
            $v=Wait-ReviewState {param($v,$c) !$c.pending -and $c.error -like '*未执行*'}
            if($scenario -eq 'blocked'){
                $grant=(Get-Content "$d/adapter-access.json" -Raw|ConvertFrom-Json).'demo.dual'
                if(!$v.storage_error -or !$grant.recovery[0].enabled -or $grant.pending){throw 'F2 compensation not recoverable'}
                Stop-LumenArcHost
                Move-Item "$d/mock-fail-save-peripherals" "$d/cleared"
                Move-Item "$demo/link.txt" "$d/old-link"
                Start-LumenArcHost
                $v=Wait-ReviewState {param($v,$c) $c.write -and !$c.pending -and $c.status.polling_rate -eq 2000}
                if((Get-Content "$d/adapter-access.json" -Raw|ConvertFrom-Json).'demo.dual'.recovery){throw 'F2 recovery not cleared'}
                'PASS durable compensation after restart'
            }
            $p=(Get-Content "$d/peripherals.json" -Raw|ConvertFrom-Json).profiles.'demo.dual'[0]
            $rates=(Get-Content "$demo/simulated-state.json" -Raw|ConvertFrom-Json).rates
            $current=(Get-Content "$d/peripherals.json" -Raw|ConvertFrom-Json).profiles.'demo.dual'|ConvertTo-Json -Depth 10 -Compress
            if($current -ne $prior){throw 'F2 changed profile or manual hold'}
            if(!$p.enabled -or !$v.peripherals[2].armed -or ($rates -join ',') -ne "$from,500"){throw 'F2 late rejection lost plan or changed rates'}
            "late enabled=$($p.enabled) status=$($v.adapters.cards[2].error) simulated=$(Get-Content "$demo/simulated-state.json" -Raw)"
        } elseif($scenario -eq 'duplicate'){
            Copy-Item $demo "$d/devices/dupe" -Recurse
            Add-Content "$demo/device.toml" '# changed'
            $null=Invoke-LumenArcProbe RefreshPeripherals
            $v=Wait-ReviewState {param($v,$c) $v.adapters.warning -like '*重复*'}
            "duplicate warning=$($v.adapters.warning) saved=$(Get-Content "$d/adapter-access.json" -Raw)"
            Move-Item "$d/devices/dupe" "$d/removed"
            [IO.File]::WriteAllText("$demo/device.toml",$original)
            $null=Invoke-LumenArcProbe RefreshPeripherals
            $v=Wait-ReviewState {param($v,$c) $c.hash -eq $fingerprint -and !$c.pending}
            if($v.adapters.cards[2].trusted -or $v.adapters.cards[2].write -or $v.peripherals[2].armed -or
               (Get-Content "$d/adapter-access.json" -Raw|ConvertFrom-Json).'demo.dual'){throw 'F4 conflicting grant revived'}
            "restored trusted=$($v.adapters.cards[2].trusted) write=$($v.adapters.cards[2].write) armed=$($v.peripherals[2].armed)"
        } else {
            $prior=(Get-Content "$d/peripherals.json" -Raw|ConvertFrom-Json).profiles.'demo.dual'|ConvertTo-Json -Depth 10 -Compress
            [IO.File]::WriteAllText("$demo/device.toml",$original.Replace(', 2000',''))
            $null=Invoke-LumenArcProbe RefreshPeripherals
            $v=Wait-ReviewState {param($v,$c) $c.hash -and $c.hash -ne $fingerprint -and !$c.trusted}
            $rule=@{plan=@{mode=1;times=@(420,1140);offsets=@(0,0)};hz=@(500,500)}
            $v=Invoke-LumenArcProbe @{Adapter=@($v.adapters.cards[0].hash,@{Control=@{Plan=@(0,$rule)}})}
            $p=(Get-Content "$d/peripherals.json" -Raw|ConvertFrom-Json).profiles.'demo.dual'[0]
            $current=(Get-Content "$d/peripherals.json" -Raw|ConvertFrom-Json).profiles.'demo.dual'|ConvertTo-Json -Depth 10 -Compress
            if($current -ne $prior){throw 'F6 saved history mutated'}
            if($v.msg -notlike '*已保存*' -or $p.rule.plan.mode -ne 1 -or ($p.rule.hz -join ',') -ne '2000,2000'){throw 'F6 untrusted replacement changed saved rule'}
            [IO.File]::WriteAllText("$demo/device.toml",$original)
            $null=Invoke-LumenArcProbe RefreshPeripherals
            $restored=Wait-ReviewState {param($v,$c) $c.hash -eq $fingerprint -and !$c.pending}
            if($restored.adapters.cards[2].trusted -or $restored.peripherals[2].armed -or
               ($restored.peripherals[2].rule.hz -join ',') -ne '2000,2000'){throw 'F6 restore failed'}
            "untrusted replacement saved by unrelated edit=$($v.msg) mode=$($p.rule.plan.mode) hz=$($p.rule.hz -join ',')"
        }
    } catch {
        $failures += "CHECK FAILED $scenario $($_.Exception.Message) $($_.ScriptStackTrace)"
    } finally {
        try {if($hostProcess){Stop-LumenArcHost}} finally {Restore-LumenArcTestDirectory}
    }
}

if($failures.Count){throw ($failures -join [Environment]::NewLine)}
