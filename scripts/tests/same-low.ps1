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
foreach($scenario in 'low') {
    . "$project/scripts/common/test-host.ps1" -Suite events
    $exe=$binary
    $d=(New-Item -ItemType Directory -Path "$base/$scenario").FullName
    Set-LumenArcTestDirectory $d
    $script:hostProcess=$null
    try {
        if(!$d.StartsWith("$base\") -or $env:LUMENARC_TEST_DIR -ne $d -or $env:SOLUME_TEST_DIR -ne $d){throw 'Isolation failed'}
        [IO.File]::WriteAllText("$d/mock-ac","1")
        [IO.File]::WriteAllText("$d/mock-screen-in",'15')
        Start-LumenArcHost
        $null=Invoke-LumenArcProbe OpenDashboard
        $v=Wait-ReviewPower {param($r) $r.power.screens.Count -eq 2 -and !$r.display.busy}
        if($scenario -eq 'low'){
            "displayed=$($v.power.brightness[0]) verified_before=$($v.power.verified_low.'screen-in')"
            [IO.File]::WriteAllText("$d/mock-screen-in","5")
            $null=Invoke-LumenArcProbe @{TestLow=@('screen-in',$v.power.discovery,5)}
            $v=Wait-ReviewPower {param($r) $r.power.brightness[0] -eq 5 -and $r.power.verified_low.'screen-in' -contains 5}
            $unexpected=$v.power.originals[0].Count
            "TestLow current=5 originals=$($v.power.originals[0] -join ',') verified=$($v.power.verified_low.'screen-in')"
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
        $backup=$v.power.originals[0] -join ','
        [IO.File]::WriteAllText("$d/mock-screen-in","5")
        $null=Invoke-LumenArcProbe @{TestLow=@('screen-in',$v.power.discovery,5)}
        $v=Wait-ReviewPower {param($r) $r.power.brightness[0] -eq 5}
        if(!$backup -or $backup -ne ($v.power.originals[0] -join ',')){throw 'F3 existing backup changed'}
        $reply=Invoke-LumenArcProbe @{RestoreChecked=@(0,$v.power.revision[0])}
        $v=Wait-ReviewPower {param($r) !$r.power.pending[0] -and !$r.power.originals[0].Count -and !$r.cfg.power.enabled[0]}


        if($unexpected -or $actual -ne 50 -or $v.power.brightness[0] -ne 50){throw "F3 same-value backup=$unexpected restored=$($v.power.brightness[0])"}
        "$scenario before_enable=$actual scheduled=65 after_restore=$($v.power.brightness[0]) stored_originals=$($v.power.originals[0].Count) status=$($v.power.status[0] -join '/')"
    } catch {
        throw "CHECK FAILED $scenario $($_.Exception.Message) $($_.ScriptStackTrace)"
    } finally {
        try { if($hostProcess){Stop-LumenArcHost} } finally { Restore-LumenArcTestDirectory }
    }
}
