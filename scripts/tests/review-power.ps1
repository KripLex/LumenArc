#Requires -Version 7.4
# File-backed power and update handoff probes. Does not replace a binary.
param([string]$Project="$PSScriptRoot\../..")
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
foreach($scenario in 'cancel','low','history') {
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
        if($scenario -eq 'history'){
            $null=New-Item -ItemType Directory "$d/mock-fail-save-activity"
            $v=Invoke-LumenArcProbe @{Paint=@(0,$false)}
            "HISTORY actual=$($v.actual[0]) activity_error=$($v.activity_error) storage_error=$($v.storage_error)"
            $tag=([IO.File]::ReadAllText("$d/pipe-name")).Split('.')[-1]
            if(!$tag.StartsWith('test-')){throw 'Unexpected IPC scope'}
            $guard=[Threading.Mutex]::new($false,"Local\Solume.Updater.$tag")
            try {
                $v=Invoke-LumenArcProbe @{UpdateExit=$exe}
                if($v.msg -notlike '*尚未保存*' -or $hostProcess.HasExited){throw 'Lost history'}
                Move-Item -LiteralPath "$d/mock-fail-save-activity" -Destination "$d/removed-blocker"
                $v=Invoke-LumenArcProbe @{UpdateExit=$exe}
                if($v.msg -ne '已准备更新' -or !(Test-Path "$d/activity.json")){throw 'History retry failed'}
                "HISTORY handoff=$($v.msg) host_exited=$($hostProcess.WaitForExit(3000)) saved=$(Test-Path "$d/activity.json")"
            } finally { $guard.Dispose() }
            continue
        }
        if($scenario -eq 'cancel'){
            $null=Invoke-LumenArcProbe @{StepBrightness=@('screen-in',$v.power.discovery,$false)}
            $v=Wait-ReviewPower {param($r) ($r.power.status[0] -join '/') -like '*撤销试用*'}
            "CANCEL original_after_rejection=$($v.power.originals[0] -join ',') actual=$($v.power.brightness[0])"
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
        if($scenario -eq 'low'){
            $null=Invoke-LumenArcProbe @{ForgetLow=@('screen-in',$v.power.discovery)}
            $v=Wait-ReviewPower {param($r) $r.power.verified_low.'screen-in'.Count -eq 0}
            "LOW before_restore_verified=$($v.power.verified_low.'screen-in'.Count) confirm_low=$($v.safety.confirm_low) simulated_acceptance=$(Test-Path "$d/mock-brightness-keep")"
        }
        $reply=Invoke-LumenArcProbe @{RestoreChecked=@(0,$v.power.revision[0])}
        if($scenario -eq 'low'){
            $v=Wait-ReviewPower {param($r) $r.power.pending[0] -and ($r.power.status[0] -join '/') -like '*撤销试用*'}
            if($v.power.brightness[0] -ne 65 -or !$v.power.originals[0].Count){throw 'Low rollback lost'}
            [IO.File]::WriteAllText("$d/mock-brightness-keep",'1')
            $null=Invoke-LumenArcProbe @{RestoreChecked=@(0,$v.power.revision[0])}
        }
        $v=Wait-ReviewPower {param($r) !$r.power.pending[0] -and !$r.power.originals[0].Count -and !$r.cfg.power.enabled[0]}
        if($v.power.brightness[0] -ne $actual){throw 'Wrong restored baseline'}
        "$scenario before_enable=$actual scheduled=65 after_restore=$($v.power.brightness[0]) stored_originals=$($v.power.originals[0].Count) status=$($v.power.status[0] -join '/')"
    } catch {
        throw "CHECK FAILED $scenario $($_.Exception.Message) $($_.ScriptStackTrace)"
    } finally {
        try { if($hostProcess){Stop-LumenArcHost} } finally { Restore-LumenArcTestDirectory }
    }
}
