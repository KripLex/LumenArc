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
foreach($scenario in 'history') {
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
            "HISTORY actual=$($v.actual[0]) activity_error=$($v.activity_error) storage_error=$($v.storage_error)"
            $tag=([IO.File]::ReadAllText("$d/pipe-name")).Split('.')[-1]
            if(!$tag.StartsWith('test-')){throw 'Unexpected IPC scope'}
            $guard=[Threading.Mutex]::new($false,"Local\Solume.Updater.$tag")
            try {
                [IO.File]::WriteAllText("$d/AppsUseLightTheme","0")
                $v=Invoke-LumenArcProbe @{UpdateExit=$exe}
                if($v.msg -notlike '*尚未保存*' -or !$v.activity_error -or $hostProcess.HasExited){throw 'R5 lost late event'}
                Move-Item -LiteralPath "$d/mock-fail-save-activity" -Destination "$d/cleared"
                $v=Invoke-LumenArcProbe @{UpdateExit=$exe}
                if($v.msg -ne '已准备更新' -or !$hostProcess.WaitForExit(5000) -or @(Get-Content "$d/activity.json" -Raw|ConvertFrom-Json).Count -ne 1){throw 'R5 history retry failed'}
                "LATE_HISTORY msg=$($v.msg) activity_error=$($v.activity_error) actual=$($v.actual[0]) exited=$($hostProcess.WaitForExit(3000)) saved=$(Test-Path "$d/activity.json")"
            } finally { $guard.Dispose() }
            continue
        }
    } catch {
        throw "CHECK FAILED $scenario $($_.Exception.Message) $($_.ScriptStackTrace)"
    } finally {
        try { if($hostProcess){Stop-LumenArcHost} } finally { Restore-LumenArcTestDirectory }
    }
}
