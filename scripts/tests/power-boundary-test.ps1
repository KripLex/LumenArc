#Requires -Version 7.4
# Third review. Use isolated mock hardware and the same IPC as the settings window.
param([string]$Binary)
. "$PSScriptRoot/../common/test-host.ps1" -Suite events
if ($Binary) { $exe=(Resolve-Path -LiteralPath $Binary).Path }
$root=$d
function Start-PowerCase($Name) {
    $script:d=Join-Path $root $Name
    Set-LumenArcTestDirectory $script:d
    Start-LumenArcHost
}
function Set-TestData($Name,$Value) { [IO.File]::WriteAllText("$d/$Name",[string]$Value) }
function Get-TestData($Name) { Read-LumenArcMockValue "$d/$Name" }
function Get-Originals { Get-TestData 'power-originals.json' | ConvertFrom-Json }
function Wait-PowerState($Check,$Step) {
    foreach ($attempt in 1..50) {
        $v=Invoke-LumenArcProbe Get
        if (& $Check $v) {return $v}
        Start-Sleep -Milliseconds 60
    }
    throw "Timeout in $Step. $($v.power | ConvertTo-Json -Depth 5)"
}
function Read-CurrentPower {
    $before=(Invoke-LumenArcProbe Get).power.discovery
    $null=Invoke-LumenArcProbe ScanPower
    Wait-PowerState {param($v) $v.power.discovery -gt $before} 'scan'
}
try {
    "Artifacts $root"
    Start-PowerCase 'guard'
    $cfg=(Read-CurrentPower).cfg
    $cfg.power.enabled[0]=$true
    $cfg.power.brightness=@(80,80,80,80)
    Set-TestData mock-offline 1
    $null=New-Item -ItemType Directory -Path "$d/mock-fail-save-power-guard"
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    $null=Wait-PowerState {param($v) $v.power.faults[0] -and ($v.power.status[0] -join '') -match '备份失败'} 'guard failure'
    if ((Test-Path "$d/mock-screen-in") -or !(Get-Originals).'screen-in'.provisional) {throw 'Failed capture committed'}
    $cfg.power.enabled[0]=$false
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    Stop-LumenArcHost
    Rename-Item -LiteralPath "$d/mock-fail-save-power-guard" -NewName 'unblocked'
    Set-TestData mock-screen-in 55
    Start-LumenArcHost
    if ((Read-CurrentPower).power.originals[0].Count) {throw 'Staged record was promoted'}
    $cfg.power.enabled[0]=$true
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    $v=Wait-PowerState {param($v) $v.power.originals[0].Count -eq 1} 'first successful capture'
    if ((Get-Originals).'screen-in'.raw -ne 55) {throw 'Original should be 55%'}
    Stop-LumenArcHost
    # Simulate interruption after updating the manifest but before publishing
    # a second record. The previously committed original must survive.
    $backup=Get-Originals
    $backup | Add-Member -NotePropertyName 'screen-out' -NotePropertyValue @{
        group=0; label='external'; raw=70; display='70%'; range=@(0,100); applied=$true; provisional=$true
    }
    Set-TestData power-originals.json ($backup|ConvertTo-Json -Depth 10)
    Set-TestData power-guard.json '["screen-in","screen-out"]'
    Start-LumenArcHost
    $v=Read-CurrentPower
    if ($v.power.originals[0].Count -ne 1 -or (Get-Originals).'screen-out') {throw 'Bad manifest recovery'}
    $null=Invoke-LumenArcProbe @{RestoreChecked=@(0,$v.power.revision[0])}
    $null=Wait-PowerState {param($v) !$v.power.originals[0].Count -and (Get-TestData mock-screen-in) -eq '55'} 'recaptured brightness'
    Stop-LumenArcHost
    'PASS 1 guard write failure and interrupted publish, restored 55%'

    Start-PowerCase 'restore'
    $cfg=(Read-CurrentPower).cfg
    $cfg.power.enabled[1]=$true
    foreach ($i in 0..2) { $cfg.power.seconds[$i]=@(300,300,300,300) }
    $key='timeout-'+('0'*32)+'-0-true'
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    $v=Wait-PowerState {param($v) $v.power.originals[1].Count -eq 6} 'six backups'
    Set-TestData mock-timeout-delay-ms 140
    $null=Invoke-LumenArcProbe @{RestoreChecked=@(1,$v.power.revision[1])}
    $deadline=[datetime]::UtcNow.AddSeconds(4)
    while ((Read-LumenArcMockValue "$d/mock-$key") -ne '900') {
        if ([datetime]::UtcNow -gt $deadline) {throw 'First write missing'}
        Start-Sleep -Milliseconds 10
    }
    Start-Sleep -Milliseconds 55
    Set-TestData "mock-$key" 720
    # The last DC index was sampled but has not yet been written.
    $last='timeout-'+('0'*32)+'-2-false'
    if ((Get-TestData "mock-$last") -ne '300') {throw 'Missed last index'}
    Set-TestData "mock-$last" 660
    $v=Wait-PowerState {param($v) $v.power.originals[1].Count -eq 2 -and $v.power.pending[1]} 'partial conflict'
    if (!$v.power.faults[1] -or (Get-TestData "mock-$key") -ne '720' -or (Get-Originals).$key.raw -ne 900 -or
        (Get-TestData "mock-$last") -ne '660' -or (Get-Originals).$last.raw -ne 900 -or
        @($v.power.status[1] -match '数值已变化').Count -ne 2) {throw 'Conflict lost'}
    $null=Invoke-LumenArcProbe @{RestoreChecked=@(1,$v.power.revision[1])}
    $null=Wait-PowerState {param($v) !$v.power.pending[1] -and !$v.power.originals[1].Count -and
        (Get-TestData "mock-$key") -eq '900' -and (Get-TestData "mock-$last") -eq '900'} 'retry conflict'
    Stop-LumenArcHost
    'PASS 2 both early and late edits retained, four verified, explicit retry restored 900 s'

    Start-PowerCase 'late-standby-edit'
    $cfg=(Read-CurrentPower).cfg
    $cfg.power.enabled[1]=$true
    foreach ($i in 0..2) { $cfg.power.seconds[$i]=@(300,300,300,300) }
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    $null=Wait-PowerState {param($v) $v.power.originals[1].Count -eq 6} 'initial standby'
    Set-TestData mock-timeout-delay-ms 250
    foreach ($i in 0..2) { $cfg.power.seconds[$i]=@(600,600,600,600) }
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    $deadline=[datetime]::UtcNow.AddSeconds(5)
    while ((Get-TestData "mock-$key") -ne '600') {
        if ([datetime]::UtcNow -gt $deadline) {throw 'Missed initial standby write'}
        Start-Sleep -Milliseconds 20
    }
    # Edit after the final index has entered its simulated I/O delay.
    $penultimate='timeout-'+('0'*32)+'-1-false'
    while ((Get-TestData "mock-$penultimate") -ne '600') {
        if ([datetime]::UtcNow -gt $deadline) {throw 'Missed penultimate standby write'}
        Start-Sleep -Milliseconds 10
    }
    Start-Sleep -Milliseconds 70
    if ((Get-TestData "mock-$last") -ne '300') {throw 'Missed final standby write'}
    Set-TestData "mock-$last" 720
    $v=Read-CurrentPower
    if (!$v.power.held[1] -or (Get-TestData "mock-$last") -ne '720'){throw 'Late standby edit lost'}
    Stop-LumenArcHost
    Start-LumenArcHost
    $v=Read-CurrentPower
    if (!$v.power.held[1] -or (Get-TestData "mock-$last") -ne '720'){throw 'Standby hold lost on restart'}
    Stop-LumenArcHost
    'PASS late manual standby edit survives the batch and restart'

    Start-PowerCase 'manual'
    $cfg=(Read-CurrentPower).cfg
    $cfg.power.enabled[1]=$true
    $cfg.power.seconds[0]=@(300,300,900,900)
    foreach ($i in 1,2) { $cfg.power.seconds[$i]=@(900,900,900,900) }
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    $null=Wait-PowerState {param($v) $v.state.power.seen.$key.actual -eq 300} 'old target'
    $null=New-Item -ItemType Directory -Path "$d/mock-fail-save-state"
    Set-TestData mock-activation-fail 1
    $cfg.power.seconds[0]=@(600,600,900,900)
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    $null=Wait-PowerState {param($v) $v.storage_error -and $v.power.faults[1] -and $v.state.power.seen.$key.actual -eq 600} 'new target'
    Set-TestData "mock-$key" 720
    $v=Read-CurrentPower
    if (!$v.state.power.seen.$key.held -or (Get-Originals).$key.checkpoint.actual -ne 720) {throw 'Missing manual checkpoint'}
    Stop-LumenArcHost
    Rename-Item -LiteralPath "$d/mock-fail-save-state" -NewName 'unblocked'
    Set-TestData mock-activation-fail 0
    Start-LumenArcHost
    $v=Read-CurrentPower
    if (!$v.state.power.seen.$key.held -or (Get-TestData "mock-$key") -ne '720' -or !(Get-Originals).$key.applied) {throw 'Restart overwrote manual value'}
    Set-TestData mock-ac 0
    $v=Read-CurrentPower
    if ($v.state.power.seen.$key.held -or (Get-TestData "mock-$key") -ne '600') {throw 'Hold past supply change'}
    Stop-LumenArcHost
    'PASS 3 changed plan, failed activation and runtime save, retained 720 s until unplug'

    foreach ($scenario in 'direct','locked','persistent') {
        $blocked=$scenario -ne 'direct'
        Start-PowerCase "stale-supply-$scenario"
        $cfg=(Read-CurrentPower).cfg
        $cfg.power.enabled[1]=$true
        $dc='timeout-'+('0'*32)+'-0-false'
        $cfg.power.seconds[0]=@(300,300,300,300)
        $null=Invoke-LumenArcProbe @{Save=$cfg}
        $null=Wait-PowerState {param($v) $v.state.power.seen.$dc.actual -eq 300} 'initial DC timeout'
        if ($blocked) {
            Stop-LumenArcHost
            $guard=[IO.File]::Open("$d/power-guard.json",'Open','Read','None')
            try {
                Start-LumenArcHost
                $v=Read-CurrentPower
                if (!$v.power.faults[1] -or !$v.state.power.startup_sample) {throw 'Missing deferred AC'}
                $stamp=(Get-Item -LiteralPath "$d/state.json").LastWriteTimeUtc
                foreach ($i in 1..8) { $null=Read-CurrentPower }
                if ((Get-Item -LiteralPath "$d/state.json").LastWriteTimeUtc -ne $stamp) {throw 'Repeated AC rewrote state'}
                $null=New-Item -ItemType Directory -Path "$d/mock-fail-save-state"
            } finally { $guard.Dispose() }
            $null=Read-CurrentPower
        } else {
            $null=New-Item -ItemType Directory -Path "$d/mock-fail-save-state"
        }
        Set-TestData mock-ac 0
        $null=Read-CurrentPower
        Set-TestData mock-activation-fail 1
        $cfg.power.seconds[0]=@(300,300,600,600)
        $null=Invoke-LumenArcProbe @{Save=$cfg}
        $null=Wait-PowerState {param($v) $v.storage_error -and $v.power.faults[1] -and $v.state.power.seen.$dc.actual -eq 600} 'DC write'
        Set-TestData "mock-$dc" 720
        $null=Read-CurrentPower
        $cp=(Get-Originals).$dc.checkpoint
        if (!(Get-TestData state.json | ConvertFrom-Json).power.ac -or $cp.ac -or !$cp.held -or $cp.actual -ne 720) {throw 'Expected stale AC snapshot and newer DC checkpoint'}
        Stop-LumenArcHost
        if ($scenario -ne 'persistent') {
            Rename-Item -LiteralPath "$d/mock-fail-save-state" -NewName 'unblocked'
        }
        Set-TestData mock-activation-fail 0
        if ($blocked) {
            $guard=[IO.File]::Open("$d/power-guard.json",'Open','Read','None')
            try {
                Start-LumenArcHost
                $v=Read-CurrentPower
                if (!$v.power.faults[1] -or $v.power.ac) {throw 'Expected blocked DC'}
            } finally { $guard.Dispose() }
        } else { Start-LumenArcHost }
        $v=Read-CurrentPower
        if ($v.state.power.supply_epoch -ne $cp.supply_epoch -or !$v.state.power.seen.$dc.held -or (Get-TestData "mock-$dc") -ne '720' -or !(Get-Originals).$dc.applied) {throw 'Lost newer DC hold'}
        if ($scenario -eq 'persistent') {
            if (!$v.storage_error) {throw 'Expected continued state failure'}
            Stop-LumenArcHost
            Rename-Item -LiteralPath "$d/mock-fail-save-state" -NewName 'unblocked'
            Start-LumenArcHost
            $v=Read-CurrentPower
            if ($v.storage_error -or $v.state.power.supply_epoch -ne $cp.supply_epoch -or !$v.state.power.seen.$dc.held -or (Get-TestData "mock-$dc") -ne '720') {throw 'Third start replayed stale AC'}
        }
        Set-TestData mock-ac 1
        $v=Read-CurrentPower
        if ($v.state.power.seen.$dc.held -or (Get-TestData "mock-$dc") -ne '600') {throw 'Real supply change ignored'}
        Stop-LumenArcHost
        "PASS newer DC checkpoint survives stale AC state until actual supply change, scenario=$scenario"
    }

    Start-PowerCase 'offline-guard'
    $cfg=(Read-CurrentPower).cfg
    $cfg.power.enabled[0]=$true
    $cfg.power.brightness=@(63,63,63,63)
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    $null=Wait-PowerState {param($v) $v.state.power.seen.'screen-out'.actual -eq 63} 'initial brightness'
    Set-TestData mock-screen-out 51
    $v=Read-CurrentPower
    if (!$v.state.power.seen.'screen-out'.held) {throw 'Missing manual brightness'}
    $guard=[IO.File]::Open("$d/power-guard.json",'Open','Read','None')
    try {
        Set-TestData mock-offline 1
        $v=Read-CurrentPower
        if (!$v.power.faults[0] -or !$v.state.power.seen.'screen-out'.offline) {throw 'Lost offline evidence'}
    } finally { $guard.Dispose() }
    Set-TestData mock-screen-out 70
    Set-TestData mock-offline 0
    $v=Read-CurrentPower
    if ($v.power.faults[0] -or (Get-TestData mock-screen-out) -ne '51') {throw 'Lost brightness after guard recovery'}
    Stop-LumenArcHost
    'PASS offline observation survives guard failure'

    # The guard can remain unavailable for several complete scans. A new
    # user edit after the first online sample supersedes the old hold.
    Start-LumenArcHost
    $guard=[IO.File]::Open("$d/power-guard.json",'Open','Read','None')
    try {
        Set-TestData mock-offline 1
        $v=Read-CurrentPower
        if (!$v.power.faults[0]) {throw 'Expected guard failure'}
        Set-TestData mock-screen-out 70
        Set-TestData mock-offline 0
        $v=Read-CurrentPower
        if ($v.power.screens.Count -ne 2) {throw 'Expected two screens'}
        Set-TestData mock-screen-out 44
        $v=Read-CurrentPower
        if ($v.state.power.seen.'screen-out'.actual -ne 44) {throw 'New edit not recorded while locked'}
        Set-TestData mock-offline 1
        $v=Read-CurrentPower
        if (!$v.state.power.seen.'screen-out'.offline) {throw 'Second unplug missed'}
        Set-TestData mock-screen-out 70
        Set-TestData mock-offline 0
        $v=Read-CurrentPower
        if ((Get-TestData mock-screen-out) -ne '70') {throw 'Write while guard unavailable'}
    } finally { $guard.Dispose() }
    $v=Read-CurrentPower
    if (!$v.state.power.seen.'screen-out'.held -or (Get-TestData mock-screen-out) -ne '44') {throw 'Replug overwrote later edit'}
    Stop-LumenArcHost
    $guard=[IO.File]::Open("$d/power-guard.json",'Open','Read','None')
    try {
        Start-LumenArcHost
        $v=Read-CurrentPower
        if (!$v.power.faults[0] -or !$v.cfg.power.unified) {throw 'Expected unified discovery under lock'}
        $cfg=$v.cfg
        $cfg.power.unified=$false
        $cfg.power.screens=@{'screen-in'=@(63,63,63,63);'screen-out'=@(63,63,63,63)}
        $saved=Invoke-LumenArcProbe @{SaveScreens=@($cfg,$v.power.discovery)}
        if ($saved.msg -ne '已保存') {throw 'Failed split save'}
        $null=Read-CurrentPower
    } finally { $guard.Dispose() }
    $v=Read-CurrentPower
    if (!$v.state.power.seen.'screen-out'.held -or (Get-TestData mock-screen-out) -ne '44') {throw 'Split lost manual hold'}
    Stop-LumenArcHost
    'PASS new manual edit survives two replugs and first split under guard lock'

    Start-PowerCase 'large-history'
    $cfg=(Read-CurrentPower).cfg
    $cfg.power.enabled[1]=$true
    $cfg.sampling=$false
    foreach ($i in 0..2) {$cfg.power.seconds[$i]=@(300,300,300,300)}
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    $null=Wait-PowerState {param($v) $v.power.originals[1].Count -eq 6} 'six timeout indices'
    Stop-LumenArcHost
    # Reproduce the old format using the six real mock records as a template.
    $state=Get-TestData state.json | ConvertFrom-Json -AsHashtable
    $records=Get-TestData power-originals.json | ConvertFrom-Json -AsHashtable
    $prefix=@(1..16 | ForEach-Object { 1700000000000000000L + $_ })
    $state.power.resolved_prefix=$prefix
    $state.power.resolved_startup=1700000000000000017L
    foreach ($id in @($records.Keys)) {
        $seen=$state.power.seen[$id]
        $seen.resolved_prefix=$prefix
        $seen.resolved_startup=$state.power.resolved_startup
        foreach ($n in 1..18) {
            $name=$id.Replace(('0'*32),$n.ToString('x32'))
            $state.power.seen[$name]=$seen
            $records[$name]=$records[$id]
        }
    }
    Set-TestData state.json ($state|ConvertTo-Json -Depth 12 -Compress)
    Set-TestData power-originals.json ($records|ConvertTo-Json -Depth 12 -Compress)
    Set-TestData power-guard.json (@($records.Keys)|ConvertTo-Json -Compress)
    $size=(Get-Item "$d/state.json").Length
    if ($size -le 65536) {throw 'Expected a large legacy state file'}
    Start-LumenArcHost
    $v=Read-CurrentPower
    if (!$v.cfg.power.enabled[1] -or $v.power.originals[1].Count -ne 114 -or $v.storage_error -or $v.power.faults[1]) {throw 'Large state lost'}
    $cfg=$v.cfg
    $cfg.power.seconds[0]=@(600,600,600,600)
    $v=Invoke-LumenArcProbe @{Save=$cfg}
    if ($v.msg -ne '已保存' -or !$v.receipt) {throw 'Lost large save receipt'}
    Stop-LumenArcHost
    $newSize=(Get-Item "$d/state.json").Length
    if ($newSize -gt 65536 -or (Get-ChildItem "$d/state.broken-*")) {throw 'Failed to compact state'}
    Start-LumenArcHost
    $v=Read-CurrentPower
    if (!$v.cfg.power.enabled[1] -or $v.cfg.power.seconds[0][0] -ne 600 -or $v.power.originals[1].Count -ne 114) {throw 'Lost configuration on restart'}
    Stop-LumenArcHost
    "PASS large legacy state migration, IPC and restart, bytes $size -> $newSize"

    # Stress the pipe independently of the state migration. Escaped, valid
    # labels can make a combined view larger than either file on disk.
    $records=Get-TestData power-originals.json | ConvertFrom-Json -AsHashtable
    foreach ($record in $records.Values) { $record.label=('"'*100)+('x'*150) }
    $json=$records|ConvertTo-Json -Depth 12 -Compress
    if ([Text.Encoding]::UTF8.GetByteCount($json) -gt 65536) {throw 'Oversize fixture'}
    Set-TestData power-originals.json $json
    Start-LumenArcHost
    $v=Read-CurrentPower
    if ($v.power.originals[1].Count -ne 114 -or $v.state.power.seen.PSObject.Properties['timeout-00000000000000000000000000000000-0-true']) {throw 'Expected reduced IPC view'}
    $cfg=$v.cfg
    $cfg.power.seconds[0]=@(300,300,300,300)
    $saved=Invoke-LumenArcProbe @{Save=$cfg}
    if (!$saved.receipt -or $saved.msg -ne '已保存' -or $saved.cfg.power.seconds[0][0] -ne 300) {throw 'Reduced view lost receipt'}
    Stop-LumenArcHost
    $state=Get-TestData state.json | ConvertFrom-Json -AsHashtable
    if ($state.power.seen.Count -ne 114) {throw 'Pipe fallback changed persistent history'}
    'PASS oversized IPC response preserves receipt, public report and on-disk history'

    foreach ($reset in 'supply','resume') {
        Start-PowerCase "stale-checkpoint-$reset"
        $cfg=(Read-CurrentPower).cfg
        $cfg.power.enabled[1]=$true
        $cfg.power.seconds[0]=@(600,600,600,600)
        Set-TestData mock-activation-fail 1
        $null=Invoke-LumenArcProbe @{Save=$cfg}
        $null=Wait-PowerState {param($v) $v.power.faults[1] -and $v.state.power.seen.$key.actual -eq 600} 'pending AC'
        Set-TestData "mock-$key" 720
        $null=Read-CurrentPower
        Set-TestData mock-activation-fail 0
        $null=Read-CurrentPower
        $old=(Get-Originals).$key
        if (!$old.applied -or !$old.checkpoint.held -or !$old.checkpoint.ac) {throw 'Missing AC hold'}
        $null=New-Item -ItemType Directory -Path "$d/mock-fail-save-power-originals"
        if ($reset -eq 'resume') { $null=Invoke-LumenArcProbe Resume }
        else { Set-TestData mock-ac 0 }
        $v=Read-CurrentPower
        $disk=(Get-TestData state.json | ConvertFrom-Json).power
        if (!$v.power.faults[1] -or $disk.ac -ne ($reset -eq 'resume') -or $disk.supply_epoch -le $old.checkpoint.supply_epoch) {throw 'Missing persisted supply change'}
        Stop-LumenArcHost
        Rename-Item -LiteralPath "$d/mock-fail-save-power-originals" -NewName 'unblocked'
        Set-TestData mock-ac 1
        Start-LumenArcHost
        $v=Read-CurrentPower
        if ($v.power.faults[1] -or $v.state.power.seen.$key.held -or (Get-TestData "mock-$key") -ne '600' -or (Get-Originals).$key.checkpoint) {throw 'Stale checkpoint revived'}
        Stop-LumenArcHost
        "PASS $reset invalidates stale checkpoint across failed cleanup and restart"
    }

    Start-PowerCase 'automatic-scan'
    $cfg=(Invoke-LumenArcProbe Get).cfg
    $cfg.power.enabled[0]=$true
    $null=New-Item -ItemType Directory -Path "$d/mock-fail-save-config"
    $failed=Invoke-LumenArcProbe @{Save=$cfg}
    if ($failed.msg -notmatch '保存失败' -or !$failed.receipt) {throw 'Missing initial failure'}
    $null=Invoke-LumenArcProbe EnsurePowerScan
    $v=Wait-PowerState {param($v) $v.power_scan_requested -and $v.power.screens_scanned} 'background discovery'
    if ($v.msg -ne $failed.msg -or $v.receipt.message -ne $failed.msg -or
        ($v.receipt.id -join ',') -ne ($failed.receipt.id -join ',')) {throw 'Discovery replaced user receipt'}
    Stop-LumenArcHost
    'PASS automatic scan preserves failure and operation ID'

    Start-PowerCase 'unified'
    $cfg=(Read-CurrentPower).cfg
    $cfg.power.enabled[0]=$true
    $cfg.power.brightness=@(63,63,63,63)
    $cfg.power.unified=$false
    $cfg.power.screens=@{'screen-in'=@(63,63,63,63);'screen-out'=@(63,63,63,63)}
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    $null=Wait-PowerState {param($v) $v.state.power.seen.'screen-out'.actual -eq 63} 'per-screen brightness'
    Set-TestData mock-screen-out 43
    Set-TestData mock-screen-in 51
    $null=Read-CurrentPower
    Set-TestData mock-offline 1
    $v=Read-CurrentPower
    $cfg.power.screens.Remove('screen-out')
    $cfg.power.unified=$true
    $null=Invoke-LumenArcProbe @{SaveScreens=@($cfg,$v.power.discovery)}
    $null=Wait-PowerState {param($v) !$v.state.power.seen.'screen-out'} 'removed display'
    Set-TestData mock-screen-out 70
    Set-TestData mock-offline 0
    $v=Read-CurrentPower
    if ((Get-TestData mock-screen-out) -ne '63' -or (Get-TestData mock-screen-in) -ne '51' -or $v.power.originals[0].Count -ne 2) {throw 'Wrong hold or backup'}
    'PASS 5 unified 63% restored, other hold 51% and both backups preserved'
    $cfg.power.unified=$false
    $cfg.power.screens['screen-out']=@(63,63,63,63)
    $null=Invoke-LumenArcProbe @{SaveScreens=@($cfg,$v.power.discovery)}
    $null=Read-CurrentPower
    Set-TestData mock-screen-out 43
    $null=Read-CurrentPower
    Set-TestData mock-offline 1
    $v=Read-CurrentPower
    if (!$v.state.power.seen.'screen-out'.held -or !$v.state.power.seen.'screen-out'.offline) {throw 'Missing hold'}
    $null=New-Item -ItemType Directory -Path "$d/mock-fail-save-state"
    $cfg.power.screens.Remove('screen-out')
    $cfg.power.unified=$true
    $null=Invoke-LumenArcProbe @{SaveScreens=@($cfg,$v.power.discovery)}
    $null=Wait-PowerState {param($v) $v.storage_error -and !$v.state.power.seen.'screen-out'} 'stale history'
    Stop-LumenArcHost
    Rename-Item -LiteralPath "$d/mock-fail-save-state" -NewName 'unblocked'
    Set-TestData mock-screen-out 70
    Set-TestData mock-offline 0
    Start-LumenArcHost
    $v=Read-CurrentPower
    if (!$v.cfg.power.unified -or $v.cfg.power.screens.'screen-out' -or $v.state.power.seen.'screen-out'.held -or
        (Get-TestData mock-screen-out) -ne '63' -or (Get-TestData mock-screen-in) -ne '51' -or
        !$v.state.power.seen.'screen-in'.held -or $v.power.originals[0].Count -ne 2) {throw 'Restart revived removed hold'}
    'PASS 6 reboot after failed state save releases only the removed display'
    Stop-LumenArcHost

    Start-PowerCase 'disable-and-remove'
    Set-TestData mock-offline 1
    Set-TestData mock-screen-in 70
    $cfg=(Read-CurrentPower).cfg
    $cfg.power.enabled[0]=$true
    $cfg.power.unified=$false
    $cfg.power.screens=@{'screen-in'=@(35,35,35,35);'screen-out'=@(33,25,22,15)}
    $null=New-Item -ItemType Directory -Path "$d/mock-fail-save-power-originals"
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    $v=Wait-PowerState {param($v) $v.power.faults[0]} 'write blocked'
    Rename-Item -LiteralPath "$d/mock-fail-save-power-originals" -NewName 'unblocked'
    $cfg.power.enabled[0]=$false
    $cfg.power.screens.Remove('screen-out')
    $saved=Invoke-LumenArcProbe @{SaveScreens=@($cfg,$v.power.discovery)}
    $v=Read-CurrentPower
    if ($saved.msg -ne '已保存' -or $v.cfg.power.enabled[0] -or $v.cfg.power.screens.'screen-out' -or
        (Get-TestData mock-screen-in) -ne '70' -or $v.power.originals[0].Count) {throw 'Removal applied old plan'}
    Stop-LumenArcHost
    'PASS read-only removal never applies the plan being disabled'

    Start-PowerCase 'late-display'
    $cfg=(Invoke-LumenArcProbe Get).cfg
    $cfg.power.screens=@{'screen-out'=@(33,25,22,15)}
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    $cfg.power.screens.Remove('screen-out')
    foreach ($case in 'online','unreadable','incomplete','offline') {
        Set-TestData mock-offline 1
        Set-TestData mock-read-fail 0
        Set-TestData mock-enumeration-fail 0
        $v=Read-CurrentPower
        if ($case -in 'online','unreadable') { Set-TestData mock-offline 0 }
        if ($case -eq 'unreadable') { Set-TestData mock-read-fail 1 }
        if ($case -eq 'incomplete') { Set-TestData mock-enumeration-fail 1 }
        $saved=Invoke-LumenArcProbe @{SaveScreens=@($cfg,$v.power.discovery)}
        if ($case -eq 'offline') {
            if ($saved.msg -ne '已保存' -or $saved.cfg.power.screens.'screen-out') {throw 'Verified removal failed'}
        } elseif ($saved.msg -notmatch '列表已变化' -or ($saved.cfg.power.screens.'screen-out' -join ',') -ne '33,25,22,15') {
            throw "Unsafe removal: $case"
        }
        if ($saved.receipt.message -ne $saved.msg) {throw 'Lost removal receipt'}
    }
    Stop-LumenArcHost
    'PASS removal checks delayed reconnect, unreadable, incomplete and offline devices'

    Start-PowerCase 'save-supply'
    Set-TestData mock-offline 1
    $cfg=(Read-CurrentPower).cfg
    $cfg.power.screens=@{'screen-out'=@(33,25,22,15)}
    $cfg.power.enabled[0]=$true
    $cfg.power.brightness=@(63,63,63,63)
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    $null=Wait-PowerState {param($v) $v.state.power.seen.'screen-in'.actual -eq 63} 'initial AC'
    Set-TestData mock-screen-in 51
    $v=Read-CurrentPower
    if (!$v.state.power.seen.'screen-in'.held) {throw 'Missing AC hold'}
    Set-TestData mock-timeout-delay-ms 250
    $cfg.power.enabled[1]=$true
    foreach ($i in 0..2) { $cfg.power.seconds[$i]=@(300,300,300,300) }
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    $deadline=[datetime]::UtcNow.AddSeconds(5)
    while (!(Test-Path -LiteralPath "$d/mock-$key")) {
        if ([datetime]::UtcNow -gt $deadline) {throw 'No timeout write'}
        Start-Sleep -Milliseconds 15
    }
    $cfg.power.screens.Remove('screen-out')
    Set-TestData mock-ac 0
    $saved=Invoke-LumenArcProbe @{SaveScreens=@($cfg,$v.power.discovery)}
    Set-TestData mock-ac 1
    if ($saved.msg -notmatch '列表已变化' -or !$saved.cfg.power.screens.'screen-out' -or (Test-Path -LiteralPath "$d/mock-$last")) {throw 'Missed brief supply change'}
    $priorDiscovery=$v.power.discovery
    $after=Wait-PowerState {param($r) $r.power.discovery -gt $priorDiscovery} 'scan after refused save'
    if ($after.state.power.seen.'screen-in'.held -or (Get-TestData mock-screen-in) -ne '63') {throw 'Supply sample discarded'}
    Stop-LumenArcHost
    'PASS save-time supply sample survives busy worker'

    # A fresh host must not classify every saved monitor as offline before
    # discovery, even if the caller's version also happens to be zero.
    Start-PowerCase 'unscanned'
    $cfg=(Invoke-LumenArcProbe Get).cfg
    $cfg.power.screens=@{'screen-out'=@(33,25,22,15)}
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    Stop-LumenArcHost
    Start-LumenArcHost
    $cfg.power.screens.Remove('screen-out')
    $v=Invoke-LumenArcProbe @{SaveScreens=@($cfg,0)}
    if ($v.msg -notmatch '列表已变化' -or !$v.cfg.power.screens.'screen-out') {throw 'Deletion before discovery'}
    $null=Wait-PowerState {param($v) $v.power.screens_scanned -and $v.power.screens.Count -eq 2} 'automatic scan'
    Stop-LumenArcHost
    'PASS 7 unscanned host refuses deletion and requests discovery'

    # An external screen has been captured on disk while the previous report
    # is still visible. Neither the busy nor the stale path may disable the plan.
    Start-PowerCase 'restore-during-capture'
    $cfg=(Read-CurrentPower).cfg
    Set-TestData mock-offline 1
    $cfg.power.enabled=@($true,$true,$false)
    $cfg.power.brightness=@(63,63,63,63)
    foreach ($i in 0..2) { $cfg.power.seconds[$i]=@(300,300,300,300) }
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    $v=Wait-PowerState {param($v) $v.power.originals[0].Count -eq 1 -and $v.power.originals[1].Count -eq 6} 'initial capture'
    $oldRevision=$v.power.revision[0]
    foreach ($i in 0..2) {
        foreach ($ac in 'true','false') { Set-TestData ('mock-timeout-'+('0'*32)+"-$i-$ac") 600 }
    }
    $null=Read-CurrentPower
    Set-TestData mock-timeout-delay-ms 250
    Set-TestData mock-ac 0
    Set-TestData mock-offline 0
    $null=Invoke-LumenArcProbe ScanPower
    $deadline=[datetime]::UtcNow.AddSeconds(5)
    while (!(Test-Path "$d/mock-screen-out") -or (Get-TestData mock-screen-out) -ne '63') {
        if ([datetime]::UtcNow -gt $deadline) {throw 'External capture missing'}
        Start-Sleep -Milliseconds 10
    }
    $reply=Invoke-LumenArcProbe @{RestoreChecked=@(0,$oldRevision)}
    if (!$reply.cfg.power.enabled[0] -or $reply.power.originals[0].Count -ne 1 -or
        $reply.msg -notmatch '无法核实' -or (Test-Path "$d/power-restore-0.pending")) {throw 'Busy restore mutated plan or missed race'}
    $v=Wait-PowerState {param($v) $v.power.originals[0].Count -eq 2} 'publish both screens'
    $reply=Invoke-LumenArcProbe @{RestoreChecked=@(0,$oldRevision)}
    if (!$reply.cfg.power.enabled[0] -or $reply.msg -notmatch '清单已变化') {throw 'Published stale restore accepted'}
    Stop-LumenArcHost
    Start-LumenArcHost
    $v=Read-CurrentPower
    if (!$v.cfg.power.enabled[0] -or $v.power.pending[0] -or (Get-TestData mock-screen-out) -ne '63') {throw 'Rejected restore changed persisted state'}
    # With the worker idle, even a matching cached revision is insufficient
    # when the manifest cannot be verified on disk.
    $guard=[IO.File]::Open("$d/power-guard.json",'Open','Read','None')
    try {
        $reply=Invoke-LumenArcProbe @{RestoreChecked=@(0,$v.power.revision[0])}
        if (!$reply.cfg.power.enabled[0] -or $reply.msg -notmatch '无法核实' -or
            (Test-Path "$d/power-restore-0.pending")) {throw 'Unverified restore disabled plan'}
    } finally { $guard.Dispose() }
    $v=Read-CurrentPower
    $null=Invoke-LumenArcProbe @{RestoreChecked=@(0,$v.power.revision[0])}
    $null=Wait-PowerState {param($v) !$v.cfg.power.enabled[0] -and !$v.power.pending[0] -and
        !$v.power.originals[0].Count -and (Get-TestData mock-screen-out) -eq '70'} 'verified retry after busy restore'
    Stop-LumenArcHost
    'PASS stale restore before and after publication keeps plan enabled across restart'

    # Restore overlaps a slow recomputation of six timeout values. Change
    # mode before its write, or brightness after its initial readback.
    foreach ($group in 2,0) {
        Start-PowerCase "overlap-$group"
        $cfg=(Read-CurrentPower).cfg
        $cfg.power.enabled[1]=$true
        $cfg.power.enabled[$group]=$true
        $cfg.power.modes=@('Performance','Performance','Performance','Performance')
        $cfg.power.brightness=@(63,63,63,63)
        foreach ($i in 0..2) { $cfg.power.seconds[$i]=@(300,300,300,300) }
        $null=Invoke-LumenArcProbe @{Save=$cfg}
        $null=Wait-PowerState {param($v) $v.power.originals[1].Count -eq 6 -and $v.power.originals[$group].Count -eq 2} 'capture'
        foreach ($i in 0..2) {
            foreach ($ac in 'true','false') { Set-TestData ('mock-timeout-'+('0'*32)+"-$i-$ac") 600 }
        }
        $v=Read-CurrentPower
        if (!$v.state.power.seen.$key.held) {throw 'Missing timeout hold'}
        Set-TestData mock-timeout-delay-ms 180
        Set-TestData mock-ac 0
        $null=Invoke-LumenArcProbe @{RestoreChecked=@($group,$v.power.revision[$group])}
        $deadline=[datetime]::UtcNow.AddSeconds(4)
        while ((Read-LumenArcMockValue "$d/mock-$key") -ne '300') {
            if ([datetime]::UtcNow -gt $deadline) {throw 'Did not see supply transition'}
            Start-Sleep -Milliseconds 10
        }
        if ($group -eq 2) { $id='mode-false'; $before=2; $manual=0; $original=1 }
        else { $id='screen-out'; $before=70; $manual=52; $original=70 }
        if ((Get-TestData "mock-$id") -ne "$before") {throw 'Missed conflict window'}
        Set-TestData "mock-$id" $manual
        $v=Wait-PowerState {param($v) !$v.power.ac -and $v.power.pending[$group] -and $v.power.originals[$group].Count -eq 1} 'restore conflict'
        if ((Get-TestData "mock-$id") -ne "$manual" -or (Get-Originals).$id.raw -ne $original -or
            ($v.power.status[$group] -join '') -notmatch '数值已变化') {throw "Lost conflict for $id"}
        $null=Invoke-LumenArcProbe @{RestoreChecked=@($group,$v.power.revision[$group])}
        $null=Wait-PowerState {param($v) !$v.power.pending[$group] -and !$v.power.originals[$group].Count -and
            (Get-TestData "mock-$id") -eq "$original"} 'retry after conflict'
        Stop-LumenArcHost
        "PASS $id conflict retained until explicit retry"
    }

    foreach ($blocked in $false,$true) {
        Start-PowerCase "readd-$blocked"
        $cfg=(Read-CurrentPower).cfg
        $cfg.power.enabled[0]=$true
        $cfg.power.unified=$false
        $cfg.power.screens=@{'screen-in'=@(63,63,63,63);'screen-out'=@(63,63,63,63)}
        $t=Get-Date
        $m=$t.Hour*60+$t.Minute
        $cfg.power.plans[0].times=@((($m+1080)%1440),(($m+360)%1440))
        $null=Invoke-LumenArcProbe @{Save=$cfg}
        $null=Wait-PowerState {param($v) $v.state.power.seen.'screen-out'.actual -eq 63} 'first profile'
        Set-TestData mock-screen-out 43
        Set-TestData mock-screen-in 51
        $null=Read-CurrentPower
        Set-TestData mock-offline 1
        $v=Read-CurrentPower
        if (!$v.state.power.seen.'screen-out'.held -or !$v.state.power.seen.'screen-out'.offline) {throw 'Missing offline hold'}
        if ($blocked) { $null=New-Item -ItemType Directory -Path "$d/mock-fail-save-state" }
        $cfg.power.screens.Remove('screen-out')
        $null=Invoke-LumenArcProbe @{SaveScreens=@($cfg,$v.power.discovery)}
        $null=Wait-PowerState {param($v) !$v.state.power.seen.'screen-out' -and $v.storage_error -eq $blocked} 'removed profile'
        Set-TestData mock-screen-out 52
        Set-TestData mock-offline 0
        $v=Read-CurrentPower
        if ((Get-TestData mock-screen-out) -ne '52') {throw 'Unmanaged screen changed'}
        $cfg.power.screens['screen-out']=@(63,48,42,27)
        $null=Invoke-LumenArcProbe @{SaveScreens=@($cfg,$v.power.discovery)}
        $null=Wait-PowerState {param($v) $v.state.power.seen.'screen-out'.actual -eq 63} 'new profile'
        Stop-LumenArcHost
        if ($blocked) { Rename-Item -LiteralPath "$d/mock-fail-save-state" -NewName 'unblocked' }
        Start-LumenArcHost
        $v=Read-CurrentPower
        if (($v.cfg.power.screens.'screen-out' -join ',') -ne '63,48,42,27' -or $v.state.power.seen.'screen-out'.held -or
            (Get-TestData mock-screen-out) -ne '63' -or (Get-TestData mock-screen-in) -ne '51' -or
            !$v.state.power.seen.'screen-in'.held -or $v.power.originals[0].Count -ne 2) {throw 'Re-added screen inherited a stale hold'}
        Stop-LumenArcHost
        "PASS re-added profile after restart, runtime write blocked=$blocked"
    }
} finally {
    try {Stop-LumenArcHost} finally {Restore-LumenArcTestDirectory}
}
