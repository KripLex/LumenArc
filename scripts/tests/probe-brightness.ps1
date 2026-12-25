#Requires -Version 7.4
# File-backed power and update handoff probes. Does not replace a binary.
param([string]$Project="$PSScriptRoot/../..")
$ErrorActionPreference='Stop'
$project=(Resolve-Path -LiteralPath $Project).Path
$binary=(Resolve-Path "$project/target/debug/lumenarc.exe").Path
$base=(New-Item -ItemType Directory -Path "$project/target/power-$([guid]::NewGuid())").FullName
"Isolated fixtures: $base"
function Wait-ReviewPower([scriptblock]$Condition) {
    for($i=0;$i -lt 60;$i++) {
        Start-Sleep -Milliseconds 95
        $view=Invoke-LumenArcProbe Get
        if(& $Condition $view){return $view}
    }
    throw "Timed out waiting for $Condition"
}
foreach($scenario in 'cancel') {
    . "$project/scripts/common/test-host.ps1" -Suite events
    $exe=$binary
    $d=(New-Item -ItemType Directory -Path "$base/$scenario").FullName
    Set-LumenArcTestDirectory $d
    $script:hostProcess=$null
    try {
        if(!$d.StartsWith("$base\") -or $env:LUMENARC_TEST_DIR -ne $d -or $env:SOLUME_TEST_DIR -ne $d){throw 'Isolation failed'}
        [IO.File]::WriteAllText("$d/mock-ac","1")
        [IO.File]::WriteAllText("$d/mock-screen-in",$(if($scenario -eq 'low'){'5'}else{'15'}))
        Start-LumenArcHost
        $null=Invoke-LumenArcProbe OpenDashboard
        $v=Wait-ReviewPower {param($r) $r.power.screens.Count -eq 2 -and !$r.display.busy}
        if($scenario -eq 'cancel'){
            $null=New-Item -ItemType Directory "$d/mock-fail-save-brightness-verified"
            $null=Invoke-LumenArcProbe @{StepBrightness=@('screen-in',$v.power.discovery,$false)}
            $v=Wait-ReviewPower {param($r) ($r.power.status[0] -join '/') -like '*亮度验证失败*'}
            if($v.power.originals[0].Count -or $v.power.brightness[0] -ne 15){throw 'R4 retained backup before start'}
            "PRECHECK original_after_start_failure=$($v.power.originals[0] -join ',') actual=$($v.power.brightness[0])"
            [IO.File]::WriteAllText("$d/mock-screen-in","50")
            $null=Invoke-LumenArcProbe ScanPower
            $v=Wait-ReviewPower {param($r) $r.power.brightness[0] -eq 50}
        }
        $actual=$v.power.brightness[0]
        $cfg=$v.cfg
        $cfg.power.enabled[0]=$true
        $cfg.power.brightness=@(65,65,65,65)
        $null=Invoke-LumenArcProbe @{Save=$cfg}
        $v=Wait-ReviewPower {param($r) $r.power.brightness[0] -eq 65}
        $reply=Invoke-LumenArcProbe @{RestoreChecked=@(0,$v.power.revision[0])}
        $v=Wait-ReviewPower {param($r) !$r.power.pending[0] -and !$r.power.originals[0].Count -and !$r.cfg.power.enabled[0]}

        if($actual -ne 50 -or $v.power.brightness[0] -ne 50){throw 'R4 wrong restoration baseline'}
        "$scenario before_enable=$actual scheduled=65 after_restore=$($v.power.brightness[0]) stored_originals=$($v.power.originals[0].Count) status=$($v.power.status[0] -join '/')"
    } catch {
        throw "CHECK FAILED $scenario $($_.Exception.Message) $($_.ScriptStackTrace)"
    } finally {
        try { if($hostProcess){Stop-LumenArcHost} } finally { Restore-LumenArcTestDirectory }
    }
}
