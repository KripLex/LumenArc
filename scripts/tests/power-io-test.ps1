#Requires -Version 7.4
# Count creation of this test host's atomic-save temporary files. Exclude
# configuration, runtime history, restore markers and mock device writes.
param([string]$Binary, [switch]$Idle)
. "$PSScriptRoot/../common/test-host.ps1" -Suite events
if ($Binary) { $exe = (Resolve-Path -LiteralPath $Binary).Path }
function Wait-PowerView([scriptblock]$Check) {
    foreach ($i in 1..60) {
        $v=Invoke-LumenArcProbe Get
        if (& $Check $v) { return $v }
        Start-Sleep -Milliseconds 60
    }
    throw "No matching view. $($v.power|ConvertTo-Json -Depth 5)"
}
function Assert-BackupWrites($Name,$ExpectedOriginals,$ExpectedGuard) {
    # The worker's last result is already visible. Allow watcher events to arrive.
    Start-Sleep -Milliseconds 250
    $events=@(Get-Event -SourceIdentifier $source -ErrorAction SilentlyContinue)
    $originals=@($events|Where-Object {$_.SourceEventArgs.Name -like '.power-originals.json.*.tmp'}).Count
    $guard=@($events|Where-Object {$_.SourceEventArgs.Name -like '.power-guard.json.*.tmp'}).Count
    foreach ($entry in $events) { Remove-Event -EventIdentifier $entry.EventIdentifier }
    "$Name originals=$originals guard=$guard total=$($originals+$guard)"
    if ($originals -ne $ExpectedOriginals -or $guard -ne $ExpectedGuard) {
        throw "Unexpected backup writes for $Name"
    }
}
function Test-Indices($Seconds) {
    $files=@(Get-ChildItem -LiteralPath $d -Filter 'mock-timeout-*')
    $files.Count -eq 6 -and !($files|Where-Object { [IO.File]::ReadAllText($_.FullName) -ne "$Seconds" })
}
$watch=$null
$source='LumenArcPowerIO-'+[guid]::NewGuid()
Start-LumenArcHost
try {
    "Artifacts $d"
    $cfg=(Invoke-LumenArcProbe Get).cfg
    $cfg.sampling=$false
    $cfg.power.enabled=@($true,$true,$true)
    $cfg.power.brightness=@(80,80,45,45)
    $cfg.power.modes=@('Performance','Performance','Efficiency','Efficiency')
    foreach ($i in 0..2) { $cfg.power.seconds[$i]=@(300,300,300,300) }
    $watch=[IO.FileSystemWatcher]::new($d,'.power-*.json.*.tmp')
    $null=Register-ObjectEvent -InputObject $watch -EventName Created -SourceIdentifier $source
    $watch.EnableRaisingEvents=$true
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    $v=Wait-PowerView {param($r) $r.power.originals[0].Count -eq 2 -and $r.power.originals[1].Count -eq 6 -and $r.power.originals[2].Count -eq 2}
    if ($v.power.faults -contains $true -or !(Test-Indices 300)) { throw 'First batch incomplete' }
    Assert-BackupWrites 'First takeover' 7 3
    foreach ($i in 0..2) { $cfg.power.seconds[$i]=@(600,600,600,600) }
    $null=Invoke-LumenArcProbe @{Save=$cfg}
    $v=Wait-PowerView {param($r) (Test-Indices 600) -and ($r.power.status[1] -join '') -match '10 分钟'}
    Assert-BackupWrites 'Six changed indices' 2 0
    $version=$v.power.discovery
    $null=Invoke-LumenArcProbe ScanPower
    $v=Wait-PowerView {param($r) $r.power.discovery -gt $version}
    Assert-BackupWrites 'Unchanged scan' 0 0
    $null=Invoke-LumenArcProbe @{RestoreChecked=@(1,$v.power.revision[1])}
    $v=Wait-PowerView {param($r) !$r.power.originals[1].Count -and (Test-Indices 900)}
    if ($v.power.pending[1] -or $v.power.faults[1]) { throw 'Timeout restore incomplete' }
    Assert-BackupWrites 'Six restored indices' 2 1
    if ($Idle) {
        $null=Invoke-LumenArcProbe Pause
        $version=$v.power.discovery
        $null=Invoke-LumenArcProbe ScanPower
        $v=Wait-PowerView {param($r) $r.state.paused -and $r.power.discovery -gt $version}
        [IO.File]::WriteAllText("$d/mock-screen-in",'51')
        Start-Sleep -Seconds 32
        $latest=Invoke-LumenArcProbe Get
        if ($latest.power.status[0][0] -ne $v.power.status[0][0]) {throw 'Routine check still running while paused'}
        $null=Invoke-LumenArcProbe ScanPower
        $null=Wait-PowerView {param($r) $r.power.status[0][0] -match '51%'}
        $null=Invoke-LumenArcProbe Resume
        $null=Wait-PowerView {param($r) !$r.state.paused -and $r.power.status[0][0] -match '80%'}
        Assert-BackupWrites 'Pause, scan and resume' 0 0
        'PASS no periodic refresh during pause, manual scan works and resume reapplies brightness'
    }
} finally {
    Unregister-Event -SourceIdentifier $source -ErrorAction SilentlyContinue
    if ($watch) { $watch.Dispose() }
    try {Stop-LumenArcHost} finally {Restore-LumenArcTestDirectory}
}
