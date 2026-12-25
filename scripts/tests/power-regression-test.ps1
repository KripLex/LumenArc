#Requires -Version 7.4
# End-to-end regressions for the second display and power review.
param([string]$Binary, [switch]$Idle)
. "$PSScriptRoot/../common/test-host.ps1" -Suite events
if ($Binary) { $exe = (Resolve-Path -LiteralPath $Binary).Path }
function Set-MockData($Name,$Value) {
    [IO.File]::WriteAllText("$d/$Name",[string]$Value)
}
function Wait-Result([scriptblock]$Check,[string]$Name) {
    foreach ($attempt in 1..40) {
        $v = Invoke-LumenArcProbe Get
        if (& $Check $v) {return $v}
        Start-Sleep -Milliseconds 70
    }
    throw "Failed $Name. $($v.power|ConvertTo-Json -Depth 6)"
}
function Read-Snapshot { Get-Content -LiteralPath "$d/power-originals.json" -Raw | ConvertFrom-Json }
function Read-Display { [int][IO.File]::ReadAllText("$d/mock-screen-out") }
function Read-TimeoutCount($value) {
    @(Get-ChildItem -LiteralPath $d -Filter 'mock-timeout-*' |
        Where-Object { $_.Name -ne 'mock-timeout-delay-ms' -and (Read-LumenArcMockValue $_.FullName) -eq "$value" }).Count
}
function Invoke-Rescan {
    $before = (Invoke-LumenArcProbe Get).power.discovery
    $null = Invoke-LumenArcProbe ScanPower
    Wait-Result {param($r) $r.power.discovery -gt $before} 'rescan'
}
Start-LumenArcHost
try {
    "Artifacts $d"
    $cfg = (Invoke-Rescan).cfg
    $cfg.sampling = $false
    $cfg.power.enabled = @($false,$true,$false)
    foreach ($i in 0..2) { $cfg.power.seconds[$i] = @(300,300,300,300) }
    # Give Quit time to reach the host during the six individual writes.
    foreach ($completed in 0,1,3,5) {
        Set-MockData mock-timeout-delay-ms 0
        $null = Invoke-LumenArcProbe @{Save=$cfg}
        $null = Wait-Result {param($r) $r.power.originals[1].Count -eq 6 -and (Read-TimeoutCount 300) -eq 6} 'before quit'
        Set-MockData mock-timeout-delay-ms 65
        $null = Invoke-LumenArcProbe @{RestorePower=1}
        $deadline = [datetime]::UtcNow.AddSeconds(3)
        while ((Read-TimeoutCount 900) -lt $completed) {
            if ([datetime]::UtcNow -gt $deadline) {throw 'Mock writes did not start'}
            Start-Sleep -Milliseconds 10
        }
        Stop-LumenArcHost
        if ((Read-TimeoutCount 900) -ne 6 -or (Test-Path "$d/power-restore-1.pending")) {throw 'Incomplete shutdown'}
        Start-LumenArcHost
        $v = Invoke-Rescan
        if ($v.cfg.power.enabled[1] -or $v.power.originals[1].Count -or $v.power.pending[1]) {throw 'Residual restore state'}
    }
    Set-MockData mock-timeout-delay-ms 0
    $null = Invoke-LumenArcProbe @{Save=$cfg}
    $null = Wait-Result {param($r) $r.power.originals[1].Count -eq 6} 'slow restore setup'
    Set-MockData mock-timeout-delay-ms 1800
    $null = Invoke-LumenArcProbe @{RestorePower=1}
    Stop-LumenArcHost
    if (!(Test-Path "$d/power-restore-1.pending")) {throw 'Lost recovery marker'}
    Set-MockData mock-timeout-delay-ms 0
    Start-LumenArcHost
    $v = Invoke-Rescan
    if (!$v.power.pending[1] -or !$v.power.faults[1] -or $v.cfg.power.enabled[1]) {throw 'No recovery warning'}
    $null = Invoke-LumenArcProbe @{RestorePower=1}
    $null = Wait-Result {param($r) !$r.power.originals[1].Count -and !$r.power.pending[1] -and (Read-TimeoutCount 900) -eq 6} 'retry'
    'PASS 1 shutdown at four write positions, slow driver timeout, restart warning and retry'

    # One pending index only, so other writes cannot incidentally activate it.
    $key = 'timeout-'+('0'*32)+'-0-true'
    $cfg.power.seconds[0] = @(300,300,900,900)
    foreach ($i in 1,2) { $cfg.power.seconds[$i] = @(900,900,900,900) }
    $null = Invoke-LumenArcProbe @{Save=$cfg}
    $null = Wait-Result {param($r) $r.state.power.seen.$key.actual -eq 300} 'activation setup'
    Set-MockData "mock-$key" 600
    if (!(Invoke-Rescan).state.power.seen.$key.held) {throw 'No hold'}
    $null = New-Item -ItemType Directory -Path "$d/mock-fail-save-state"
    Set-MockData mock-activation-fail 1
    $null = Invoke-LumenArcProbe Resume
    $null = Wait-Result {param($r) $r.power.faults[1] -and $r.storage_error -and !(Read-Snapshot).$key.applied} 'combined failure'
    Stop-LumenArcHost
    Rename-Item -LiteralPath "$d/mock-fail-save-state" -NewName 'unblocked'
    Start-LumenArcHost
    $v = Invoke-Rescan
    if (!$v.power.faults[1] -or $v.state.power.seen.$key.held -or (Read-Snapshot).$key.applied) {throw 'Stale hold masked failure'}
    Set-MockData mock-activation-fail 0
    $v = Invoke-Rescan
    if ($v.power.faults[1] -or !(Read-Snapshot).$key.applied) {throw 'Activation not retried'}
    Set-MockData "mock-$key" 600
    $null = Invoke-Rescan
    Set-MockData mock-activation-fail 1
    $null = Invoke-LumenArcProbe Resume
    $null = Wait-Result {param($r) $r.power.faults[1]} 'second fault'
    Set-MockData "mock-$key" 720
    Set-MockData mock-activation-fail 0
    $v = Invoke-Rescan
    if (!$v.state.power.seen.$key.held -or [IO.File]::ReadAllText("$d/mock-$key") -ne '720' -or !(Read-Snapshot).$key.applied) {throw 'Lost newer manual value'}
    $null = Invoke-LumenArcProbe @{RestorePower=1}
    $v = Wait-Result {param($r) !$r.power.originals[1].Count} 'clear timeouts'
    'PASS 2 stale hold and pending activation, newer manual change preserved'

    $cfg=$v.cfg
    $cfg.power.enabled[0]=$true
    $cfg.power.brightness=@(80,80,42,42)
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    $v=Wait-Result {param($r) $r.power.originals[0].Count -eq 2} 'snapshot'
    $rev=$v.power.revision[0]
    $original=[IO.File]::ReadAllText("$d/power-originals.json")
    $records=Read-Snapshot
    $records.'screen-out'.raw=10
    Set-MockData power-originals.json ($records|ConvertTo-Json -Compress -Depth 10)
    $v=Invoke-Rescan
    if (!$v.power.faults[0] -or $v.power.originals[0].Count) {throw 'Inconsistent data shown for confirmation'}
    $null=Invoke-LumenArcProbe @{RestorePower=0}
    $v=Invoke-Rescan
    if ((Read-Display) -ne 80 -or !$v.power.faults[0] -or (Read-Snapshot).'screen-out'.raw -ne 10) {throw 'Damaged record used or removed'}
    $records.'screen-out'.display='10%'
    Set-MockData power-originals.json ($records|ConvertTo-Json -Compress -Depth 10)
    $reply=Invoke-LumenArcProbe @{RestoreChecked=@(0,$rev)}
    if ($reply.msg -notmatch '清单已变化') {throw 'Stale confirmation was not rejected'}
    $v=Wait-Result {param($r) $r.power.originals[0].Count -eq 2 -and $r.power.revision[0] -ne $rev} 'rescan after rejection'
    if (!$v.power.pending[0]) {throw 'Lost pre-existing interrupted restore marker'}
    if ((Read-Display) -ne 80) {throw 'Stale preview applied'}
    Set-MockData power-originals.json $original
    $v=Invoke-Rescan
    $null=Invoke-LumenArcProbe @{RestoreChecked=@(0,$v.power.revision[0])}
    $null=Wait-Result {param($r) !$r.power.originals[0].Count -and (Read-Display) -eq 70 -and !$r.power.pending[0]} 'checked recovery'
    'PASS 3 inconsistent backup and stale confirmation blocked, valid backup restored'

    $cfg.power.unified=$false
    $cfg.power.screens=@{'screen-in'=@(80,80,42,42);'screen-out'=@(63,63,45,45)}
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    $null=Wait-Result {param($r) $r.state.power.seen.'screen-out'.actual -eq 63} 'per-screen setup'
    Set-MockData mock-screen-out 43
    $null=Invoke-Rescan
    Set-MockData mock-offline 1
    $v=Invoke-Rescan
    $cfg.power.screens.Remove('screen-out')
    $null=Invoke-LumenArcProbe @{SaveScreens=@($cfg,$v.power.discovery)}
    $v=Wait-Result {param($r) !$r.state.power.seen.'screen-out'} 'forget hold'
    if ($v.power.originals[0].Count -ne 2) {throw 'Original discarded'}
    Set-MockData mock-screen-out 52
    Set-MockData mock-offline 0
    $v=Invoke-Rescan
    if ((Read-Display) -ne 52) {throw 'Unmanaged monitor changed'}
    $cfg.power.screens['screen-out']=@(63,63,45,45)
    $null=Invoke-LumenArcProbe @{SaveScreens=@($cfg,$v.power.discovery)}
    $null=Wait-Result {param($r) (Read-Display) -eq 63 -and !$r.state.power.seen.'screen-out'.held} 'add again'
    'PASS 4 removed hold discarded and backup retained'

    foreach ($failure in 'mock-read-fail','mock-enumeration-fail') {
        Set-MockData $failure 1
        if ($failure -eq 'mock-enumeration-fail') { Set-MockData mock-offline 1 }
        $v=Invoke-Rescan
        if ($v.state.power.seen.'screen-out'.offline -or (!$v.power.incomplete -and $v.power.unreadable -notcontains 'screen-out')) {throw 'False disconnect'}
        Set-MockData mock-screen-out 52
        Set-MockData $failure 0
        Set-MockData mock-offline 0
        $v=Invoke-Rescan
        if ((Read-Display) -ne 52 -or !$v.state.power.seen.'screen-out'.held) {throw 'Lost manual adjustment'}
        $null=Invoke-LumenArcProbe Resume
        $null=Wait-Result {param($r) (Read-Display) -eq 63} 'resume'
    }
    'PASS 5 transient brightness read and incomplete enumeration preserve manual value'

    Set-MockData high-contrast 1
    Set-MockData mock-ac 0
    $v=Invoke-Rescan
    if (!$v.high -or $v.state.paused -or (Read-Display) -ne 45) {throw 'Unexpected high contrast behavior'}
    $null=Invoke-LumenArcProbe Pause
    Set-MockData mock-ac 1
    $v=Invoke-Rescan
    if (!$v.high -or !$v.state.paused -or (Read-Display) -ne 45) {throw 'Global pause ignored'}
    $null=Invoke-LumenArcProbe Resume
    $null=Wait-Result {param($r) (Read-Display) -eq 63} 'resume after contrast'
    'PASS 7 high contrast and global pause are independent'
    if ($Idle) {
        $cfg.power.enabled=@($false,$false,$true)
        $cfg.power.modes=@('Balanced','Balanced','Balanced','Balanced')
        $null=Invoke-LumenArcProbe @{Save=$cfg}
        $null=Wait-Result {param($r) $r.state.power.seen.'mode-true' -and !$r.state.power.seen.'screen-in'} 'idle setup'
        $stamp=(Get-Item "$d/state.json").LastWriteTimeUtc
        foreach ($period in 1,2) {
            Start-Sleep -Seconds 31
            if ((Get-Item "$d/state.json").LastWriteTimeUtc -ne $stamp) {throw 'Unexpected idle write'}
        }
        Set-MockData mock-mode-true 2
        $v=Invoke-Rescan
        if (!$v.state.power.seen.'mode-true'.held -or (Get-Item "$d/state.json").LastWriteTimeUtc -eq $stamp) {throw 'Missed durable change'}
        'PASS 8 two idle periods without writes, real change persisted'
    }
} finally {
    try { Stop-LumenArcHost } finally { Restore-LumenArcTestDirectory }
}
