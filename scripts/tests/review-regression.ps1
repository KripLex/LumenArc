param([string]$Binary)
. "$PSScriptRoot/../common/test-host.ps1" -Suite events
if($Binary){$exe=(Resolve-Path -LiteralPath $Binary).Path}
$null=New-Item -ItemType Directory -Path $d -Force
"Test path $d"
function Write-Sample($Name,$Data){[IO.File]::WriteAllText((Join-Path $d $Name),[string]$Data)}
function Read-Idle {
    foreach($i in 1..60){
        $v=Invoke-LumenArcProbe Get
        if(!$v.display.busy -and $v.display.monitors.Count -eq 2){return $v}
        Start-Sleep -Milliseconds 80
    }
    throw 'Display unavailable'
}
function Invoke-DisplayCase($Action){
    $null=Invoke-LumenArcProbe @{Display=$Action}
    Read-Idle
}
try {
    Write-Sample mock-peripherals 1
    Write-Sample mock-ac 1
    Start-LumenArcHost
    $null=Invoke-LumenArcProbe Pause
    $null=Invoke-LumenArcProbe OpenDashboard
    Start-Sleep -Milliseconds 600
    $v=Invoke-LumenArcProbe Get
    if ($v.display.monitors.Count -ne 2){throw "Initial discovery"}
    "Clean dashboard: brightness screens=$($v.power.screens.Count) rate monitors=$($v.display.monitors.Count)"
    $null=Invoke-LumenArcProbe ScanPower
    Start-Sleep -Milliseconds 2000
    $v=Invoke-LumenArcProbe Get
    if ($v.display.monitors.Count -ne 2){throw "Refresh discovery"}
    "After overview refresh: brightness screens=$($v.power.screens.Count) rate monitors=$($v.display.monitors.Count)"
    $v=Invoke-DisplayCase 'Scan'
    "After direct display scan: brightness screens=$($v.power.screens.Count) rate monitors=$($v.display.monitors.Count)"
    Write-Sample mock-refresh-keep 1
    $null=Invoke-DisplayCase @{Apply=@('mock-0',120000,60000)}
    Rename-Item -LiteralPath "$d/mock-refresh-keep" -NewName 'previous-choice'
    $null=Invoke-DisplayCase @{Forget='mock-0'}
    $rule=@{plan=@{mode=3;times=@(420,1140);offsets=@(0,0)};rates=@(@(60000,60000),@(60000,60000))}
    $v=Invoke-DisplayCase @{Save=@('mock-0',$rule)}
    if ($v.display.monitors[0].rule.plan.mode -ne 3){throw "Missing plan"}
    "Before cancelled restore: mode=$($v.display.monitors[0].rule.plan.mode) Hz=$($v.display.monitors[0].mhz/1000) original=$($v.display.monitors[0].original)"
    $v=Invoke-DisplayCase @{Restore='mock-0'}
    if ($v.display.monitors[0].rule.plan.mode -ne 3 -or $v.display.monitors[0].mhz -ne 60000){throw "Restore cancellation changed plan"}
    "After cancelled restore: mode=$($v.display.monitors[0].rule.plan.mode) Hz=$($v.display.monitors[0].mhz/1000) status=$($v.display.status)"
    $null=Invoke-DisplayCase @{Save=@('mock-0',$rule)}
    Write-Sample mock-refresh-keep 1
    $null=Invoke-DisplayCase @{Apply=@('mock-0',60000,120000)}
    $null=Invoke-DisplayCase @{Save=@('mock-0',$rule)}
    $p=@{plan=@{mode=1;times=@(420,1140);offsets=@(0,0)};hz=@(500,500)}
    $null=Invoke-LumenArcProbe @{Peripheral=@(0,@{Plan=@(0,$p)})}
    $v=Invoke-LumenArcProbe @{Peripheral=@(0,@{Enable=1})}
    "Before shutdown: paused=$($v.state.paused) keyboard=$($v.peripherals[0].readings[0].rates[0]) display=$($v.display.monitors[0].mhz)"
    Stop-LumenArcHost
    Start-LumenArcHost
    $v=Read-Idle
    "Control restart: paused=$($v.state.paused) keyboard=$($v.peripherals[0].readings[0].rates[0]) display=$($v.display.monitors[0].mhz)"
    Stop-LumenArcHost
    Write-Sample state.json '{'
    Start-LumenArcHost
    $v=Read-Idle
    if (!$v.state.paused -or $v.peripherals[0].readings[0].rates[0] -ne 1000 -or $v.display.monitors[0].mhz -ne 120000){throw "Unpaused after damage"}
    "Broken state restart: paused=$($v.state.paused) keyboard=$($v.peripherals[0].readings[0].rates[0]) display=$($v.display.monitors[0].mhz) msg=$($v.msg)"
    $null=Invoke-LumenArcProbe @{AutoUpdate=$true}
    $null=New-Item -ItemType Directory "$d/mock-fail-save-updates"
    $null=Invoke-LumenArcProbe CheckUpdate
    Start-Sleep -Milliseconds 200
    $v=Invoke-LumenArcProbe Get
    "Failed update cache write: checked=$($v.updates.checked) persisted=$((Get-Content "$d/updates.json" -Raw|ConvertFrom-Json).checked) storage_error=$($v.storage_error)"
    if (!$v.storage_error -or !$v.updates.storage_error){throw "Missing storage warning"}
    Rename-Item -LiteralPath "$d/mock-fail-save-updates" -NewName "unblocked"
    $null=Invoke-LumenArcProbe Resume
    $v=Read-Idle
    if ($v.display.monitors[0].mhz -ne 60000 -or $v.peripherals[0].readings[0].rates[0] -ne 500){throw "Explicit resume failed"}
    Write-Sample mock-0 120000
    $v=Invoke-DisplayCase 'Scan'
    "Display scan after external change: display=$($v.display.monitors[0].mhz)"
    $null=Invoke-LumenArcProbe ScanPower
    Start-Sleep -Milliseconds 2300
    $v=Read-Idle
    if ($v.display.monitors[0].mhz -ne 120000){throw "Passive refresh changed rate"}
    "Overview refresh after external change: display=$($v.display.monitors[0].mhz)"
    $null=Invoke-LumenArcProbe Pause
    foreach($i in 1..4){
        $v=Invoke-LumenArcProbe Get
        $null=Invoke-LumenArcProbe @{Paint=@(0,(!$v.actual[0]))}
    }
    Stop-LumenArcHost
    $count=(Get-Content "$d/activity.json" -Raw | ConvertFrom-Json).Count
    $lock=[IO.File]::Open("$d/activity.json",'Open','Read','None')
    try { Start-LumenArcHost; $v=Invoke-LumenArcProbe Get; "Journal locked at startup: before=$count error=$($v.activity_error)" }
    finally { $lock.Dispose() }
    $v=Invoke-LumenArcProbe @{Paint=@(0,(!$v.actual[0]))}
    $after=(Get-Content "$d/activity.json" -Raw | ConvertFrom-Json).Count
    if ($after -ne ($count+1) -or $v.activity_error){throw "Journal lost"}
    "PASS Journal after unlock and one event: after=$after error=$($v.activity_error)"
} finally {
    try {if($hostProcess){Stop-LumenArcHost}} finally { Restore-LumenArcTestDirectory }
}
