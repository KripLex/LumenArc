# Exercises the real host/IPC/worker against files in an isolated test directory.
param([string]$Binary)
. "$PSScriptRoot/../common/test-host.ps1" -Suite events
if ($Binary) { $exe = (Resolve-Path -LiteralPath $Binary).Path }
function Wait-PowerResult([scriptblock]$Check, [string]$Name) {
    for ($i = 0; $i -lt 24; $i++) {
        $view = Invoke-LumenArcProbe Get
        if (& $Check $view) { return $view }
        Start-Sleep -Milliseconds 100
    }
    throw "Timeout waiting for $Name. $($view.power | ConvertTo-Json -Depth 6)"
}
function Read-MockValue([string]$Name) {
    $file = Join-Path $d "mock-$Name"
    if (Test-Path -LiteralPath $file) { return [int][IO.File]::ReadAllText($file) }
    return -1
}
function Write-MockValue([string]$Name,[int]$Value) {
    [IO.File]::WriteAllText((Join-Path $d "mock-$Name"), [string]$Value)
}
Start-LumenArcHost
try {
    $null = Invoke-LumenArcProbe ScanPower
    $v = Wait-PowerResult { param($r) $r.power.screens.Count -eq 2 } 'discovery'
    if ($v.cfg.power.enabled -contains $true -or (Test-Path "$d/mock-screen-in")) {throw 'Unexpected initial write'}
    $cfg = $v.cfg
    $cfg.power.enabled = @($true,$true,$true)
    $cfg.power.unified = $false
    $cfg.power.screens = @{'screen-in'=@(80,80,41,41);'screen-out'=@(58,58,30,30)}
    $cfg.power.seconds[0] = @(300,300,120,120)
    $cfg.power.modes = @('Performance','Performance','Efficiency','Efficiency')
    $null = Invoke-LumenArcProbe @{Save=$cfg}
    $v = Wait-PowerResult { param($r) $r.power.originals[0].Count -eq 2 -and $r.power.originals[1].Count -eq 6 -and $r.power.originals[2].Count -eq 2 } 'backups'
    $key = 'timeout-' + ('0'*32) + '-0-'
    if ((Read-MockValue screen-in) -ne 80 -or (Read-MockValue screen-out) -ne 58 -or
        (Read-MockValue mode-true) -ne 2 -or (Read-MockValue mode-false) -ne 0 -or
        (Read-MockValue ($key+'true')) -ne 300 -or (Read-MockValue ($key+'false')) -ne 120) {throw 'Wrong profiles'}
    $history = Get-Content "$d/activity.json" -Raw | ConvertFrom-Json
    foreach ($kind in 'Screen','Timeout','Mode') {
        if (!($history | Where-Object { $_.target.PSObject.Properties.Name -contains $kind -and !$_.failed })) { throw "Journal missing $kind" }
    }
    # The page still shows 80. Both steps must start at the current hardware value.
    Write-MockValue screen-in 44
    foreach ($step in 1,2) {
        $null = Invoke-LumenArcProbe @{StepBrightness=@('screen-in',$v.power.discovery,$true)}
    }
    $v = Wait-PowerResult { param($r) $r.power.brightness[0] -eq 54 -and $r.power.held[0] } 'temporary manual brightness'
    $null = Invoke-LumenArcProbe @{StepBrightness=@('screen-in',($v.power.discovery + 1),$false)}
    $null = Invoke-LumenArcProbe ScanPower
    $null = Wait-PowerResult { param($r) $r.power.discovery -gt $v.power.discovery } 'stale request rejected'
    if ((Read-MockValue screen-in) -ne 54) {throw 'Manual brightness or generation guard failed'}
    Write-MockValue screen-in 49
    $null = Invoke-LumenArcProbe ScanPower
    $null = Wait-PowerResult { param($r) ($r.power.status[0] -join '') -match '手动保持' } 'hold'
    # An edit to the external display must not clear the built-in panel hold.
    $cfg.power.screens.'screen-out' = @(61,61,30,30)
    $null = Invoke-LumenArcProbe @{Save=$cfg}
    $null = Wait-PowerResult { (Read-MockValue screen-out) -eq 61 } 'independent screen edit'
    if ((Read-MockValue screen-in) -ne 49) {throw 'Another screen lost its override'}
    Write-MockValue ac 0
    $null = Invoke-LumenArcProbe ScanPower
    $null = Wait-PowerResult { param($r) !$r.power.ac -and (Read-MockValue screen-in) -eq 41 } 'unplug'
    Write-MockValue offline 1
    $null = Invoke-LumenArcProbe ScanPower
    $null = Wait-PowerResult {param($r) $r.state.power.seen.'screen-out'.offline} 'disconnect observed'
    Write-MockValue screen-out 70
    Write-MockValue offline 0
    $null = Invoke-LumenArcProbe ScanPower
    $null = Wait-PowerResult {param($r) (Read-MockValue screen-out) -eq 30 -and !$r.state.power.seen.'screen-out'.held} 'power-on brightness discarded'
    Write-MockValue screen-out 43
    $null = Invoke-LumenArcProbe ScanPower
    $null = Wait-PowerResult {param($r) $r.state.power.seen.'screen-out'.held} 'explicit override'
    Write-MockValue offline 1
    $null = Invoke-LumenArcProbe ScanPower
    $null = Wait-PowerResult {param($r) $r.state.power.seen.'screen-out'.offline} 'held screen offline'
    Write-MockValue screen-out 70
    Write-MockValue offline 0
    $null = Invoke-LumenArcProbe ScanPower
    $null = Wait-PowerResult {param($r) (Read-MockValue screen-out) -eq 43 -and $r.state.power.seen.'screen-out'.held} 'held screen reconnected'
    Write-MockValue offline 1
    $null = Invoke-LumenArcProbe @{RestorePower=0}
    $null = Wait-PowerResult { param($r) !$r.cfg.power.enabled[0] -and $r.power.originals[0].Count -eq 1 } 'partial recovery'
    if ((Read-MockValue screen-in) -ne 70) {throw 'Lost initial brightness'}
    Stop-LumenArcHost
    Start-LumenArcHost
    Write-MockValue offline 0
    $null = Invoke-LumenArcProbe @{RestorePower=0}
    $null = Wait-PowerResult { param($r) (Read-MockValue screen-out) -eq 70 -and $r.power.originals[0].Count -eq 0 } 'retry after restart'
    $history=Get-Content "$d/activity.json" -Raw | ConvertFrom-Json
    foreach($source in 'Manual','External','Restore','Supply') {
        if($history.source -notcontains $source){throw "Missing persisted event source $source"}
    }
    'PASS activity types, manual brightness hold, stale scan and journal restart'
    # Stored indices already match on retry, but Windows still has to apply them.
    # Block the runtime save as well. Retry intent must survive solely in the backup.
    $null=New-Item -ItemType Directory -Path "$d/mock-fail-save-state"
    Write-MockValue activation-fail 1
    foreach ($attempt in 1,2) {
        $null = Invoke-LumenArcProbe @{RestorePower=1}
        $null = Wait-PowerResult { param($r) $r.power.faults[1] -and $r.power.originals[1].Count -gt 0 -and ($r.power.status[1] -join '') -match '应用失败' } "activation failure $attempt"
        $history=Get-Content "$d/activity.json" -Raw | ConvertFrom-Json
        if(!($history | Where-Object {$_.failed -and $_.target.Timeout -and $_.source -eq 'Restore'})){throw 'Failed activation reported as success'}
        $snapshot=Get-Content "$d/power-originals.json" -Raw | ConvertFrom-Json
        if ($snapshot.($key+'true').applied -ne $false) {throw 'Missing pending activation in recovery record'}
        if ($attempt -eq 1) {
            if (!(Invoke-LumenArcProbe Get).storage_error) {throw 'Expected state save failure'}
            Stop-LumenArcHost
            Rename-Item -LiteralPath "$d/mock-fail-save-state" -NewName 'simulated-write-failure'
            Start-LumenArcHost
        }
    }
    Write-MockValue activation-fail 0
    foreach ($g in 1,2) {
        $null = Invoke-LumenArcProbe @{RestorePower=$g}
        $null = Wait-PowerResult { param($r) !$r.cfg.power.enabled[$g] -and !$r.power.originals[$g].Count } "group $g"
    }
    $v = Invoke-LumenArcProbe Resume
    if ($v.cfg.power.enabled -contains $true -or $v.cfg.power.screens.'screen-in'[0] -ne 80 -or
        (Read-MockValue mode-true) -ne 1 -or (Read-MockValue ($key+'true')) -ne 900) {throw 'Restore did not preserve rules or originals'}
    'PASS reconnect and retry after combined activation and state-write failures'
    # An automatic fix moves the previous solar event by seconds, not past the hold.
    [IO.File]::WriteAllText("$d/mock-position",'[30,90]')
    $null=Invoke-LumenArcProbe Locate
    $v=Wait-PowerResult {param($r) $r.state.geo -and $r.state.cache} 'first location'
    $v.cfg.power.enabled[0]=$true
    $v.cfg.power.unified=$true
    $v.cfg.power.brightness=@(80,80,80,80)
    $v.cfg.power.plans[0].mode=2
    $null=Invoke-LumenArcProbe @{Save=$v.cfg}
    $null=Wait-PowerResult {param($r) $r.power.originals[0].Count -eq 2 -and (Read-MockValue screen-in) -eq 80} 'solar plan'
    Write-MockValue screen-in 51
    $null=Invoke-LumenArcProbe ScanPower
    $v=Wait-PowerResult {param($r) $r.state.power.seen.'screen-in'.held} 'solar hold'
    $previous=$v.state.power.seen.'screen-in'.previous
    Stop-LumenArcHost
    $state=Get-Content "$d/state.json" -Raw|ConvertFrom-Json
    $state.attempt=[DateTimeOffset]::UtcNow.AddHours(-25).ToUnixTimeSeconds()
    [IO.File]::WriteAllText("$d/state.json",($state|ConvertTo-Json -Depth 15))
    [IO.File]::WriteAllText("$d/mock-position",'[30,90.01]')
    Start-LumenArcHost
    $v=Wait-PowerResult {param($r) $r.state.cache[0][1] -eq 90.01 -and $r.state.power.seen.'screen-in'.previous -ne $previous} 'solar location refresh'
    if (!$v.state.power.seen.'screen-in'.held -or (Read-MockValue screen-in) -ne 51) {throw 'Location refresh released manual hold'}
    'PASS automatic solar refresh with manual hold'
    # Missing file while running and while restarted; no recapture or false success.
    Rename-Item -LiteralPath "$d/power-originals.json" -NewName 'saved-originals.json'
    $null=Invoke-LumenArcProbe ScanPower
    $null=Wait-PowerResult {param($r) ($r.power.status[0] -join '') -match '备份缺失'} 'missing backup'
    Stop-LumenArcHost
    Rename-Item -LiteralPath "$d/state.json" -NewName 'saved-runtime.json'
    Start-LumenArcHost
    $null=Wait-PowerResult {param($r) ($r.power.status[0] -join '') -match '备份缺失'} 'missing backup after restart without state'
    $null=Invoke-LumenArcProbe @{RestorePower=0}
    $null=Wait-PowerResult {param($r) !$r.cfg.power.enabled[0] -and ($r.power.status[0] -join '') -match '备份缺失'} 'blocked restore'
    if ((Test-Path "$d/power-originals.json") -or (Read-MockValue screen-in) -ne 51) {throw 'Recaptured or modified brightness without originals'}
    Rename-Item -LiteralPath "$d/saved-originals.json" -NewName 'power-originals.json'
    $null=Invoke-LumenArcProbe ScanPower
    $null=Wait-PowerResult {param($r) $r.power.originals[0].Count -eq 2} 'backup returned'
    $null=Invoke-LumenArcProbe @{RestorePower=0}
    $null=Wait-PowerResult {param($r) !$r.power.originals[0].Count -and (Read-MockValue screen-in) -eq 70} 'real original restored'
    'PASS missing backup guard and recovery'
    # A malformed snapshot must block automatic writes without overwriting it.
    Stop-LumenArcHost
    [IO.File]::WriteAllText("$d/power-originals.json",'{')
    Start-LumenArcHost
    $v=Invoke-LumenArcProbe Get
    $v.cfg.power.enabled[0]=$true
    $null=Invoke-LumenArcProbe @{Save=$v.cfg}
    $null=Invoke-LumenArcProbe ScanPower
    $null=Wait-PowerResult { param($r) $r.cfg.power.enabled[0] -and ($r.power.status[0] -join '') -match '原始设置文件无法读取' } 'damaged originals'
    if ((Read-MockValue screen-in) -ne 70 -or [IO.File]::ReadAllText("$d/power-originals.json") -ne '{') {throw 'Corrupt backup allowed a write'}
    'PASS display and power discovery, overrides, interrupted activation, persistence and recovery'
} finally {
    try { Stop-LumenArcHost } finally { Restore-LumenArcTestDirectory }
}
