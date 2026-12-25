#Requires -Version 7
# File-backed regression tests. Optionally wait for an actual clock boundary.
param([string]$Binary,[switch]$WaitForEvent)
. "$PSScriptRoot/../common/test-host.ps1" -Suite events
if($Binary){$exe=(Resolve-Path -LiteralPath $Binary).Path}
$root = $d
function Start-Scenario([string]$Name) {
    $script:d = Join-Path $root $Name
    Set-LumenArcTestDirectory $script:d
    Start-LumenArcHost
}
function Wait-MockPosition([double]$Latitude) {
    for ($i = 0; $i -lt 40; $i++) {
        $v = Invoke-LumenArcProbe Get
        if ($v.state.geo -and $v.state.cache -and $v.state.cache[0][0] -eq $Latitude) {
            return $v
        }
        Start-Sleep -Milliseconds 100
    }
    throw 'Missing mock position'
}
try {
    "Test directory $root"
    Start-Scenario 'startup'
    $v = Invoke-LumenArcProbe Get
    $v.cfg.auto = $true
    $v = Invoke-LumenArcProbe @{Save=$v.cfg}
    if (!$v.startup) { throw 'Enable startup' }
    Stop-LumenArcHost
    [IO.File]::Move("$d/mock-run", "$d/removed")
    Start-LumenArcHost
    $v = Invoke-LumenArcProbe Get
    if (!$v.cfg.auto -or $v.startup) { throw 'Expected removed startup entry' }
    $v = Invoke-LumenArcProbe @{Save=$v.cfg}
    if ($v.startup -or (Test-Path "$d/mock-run")) { throw 'Save recreated startup entry' }
    Stop-LumenArcHost
    $old = '"D:\Old\Solume.exe" --background'
    [IO.File]::WriteAllText("$d/mock-run-solume", $old)
    [IO.File]::WriteAllText("$d/mock-disabled-solume", '1')
    Start-LumenArcHost
    $v = Invoke-LumenArcProbe Locate
    if ($v.startup -or (Test-Path "$d/mock-run") -or [IO.File]::ReadAllText("$d/mock-run-solume") -ne $old) {
        throw 'Locate changed disabled legacy startup'
    }
    $v = Invoke-LumenArcProbe RepairStartup
    if (!$v.startup -or !(Test-Path "$d/mock-run") -or (Test-Path "$d/mock-run-solume")) {
        throw 'Explicit repair failed'
    }
    Stop-LumenArcHost
    'PASS A1 startup changes require explicit intent'

    Start-Scenario 'recovery'
    $v = Invoke-LumenArcProbe Get
    $now = Get-Date
    $minute = $now.Hour * 60 + $now.Minute
    $past = ($minute + 1320) % 1440
    $future = ($minute + 240) % 1440
    foreach ($p in $v.cfg.plans) {
        $p.mode = 1
        $p.times = @($past, $future)
    }
    $v = Invoke-LumenArcProbe @{Save=$v.cfg}
    if (!$v.actual[0] -or !$v.actual[1]) { throw 'Expected daytime' }
    $v = Invoke-LumenArcProbe @{Paint=@(2,$false)}
    if (!$v.state.holds[0] -or !$v.state.holds[1]) { throw 'Expected two overrides' }
    $otherEnd = $v.state.holds[1][1]
    $null = [IO.Directory]::CreateDirectory("$d/mock-fail-save-state")
    $v.cfg.plans[0].times = @((($minute+2)%1440), $past)
    $v = Invoke-LumenArcProbe @{Save=$v.cfg}
    if (!$v.storage_error -or $v.msg -notlike '*运行状态写入失败*' -or $v.state.holds[0]) {
        throw 'Missing partial persistence warning'
    }
    Stop-LumenArcHost
    [IO.Directory]::Move("$d/mock-fail-save-state", "$d/unblocked")
    Start-LumenArcHost
    $v = Invoke-LumenArcProbe Get
    if ($v.storage_error -or $v.state.holds[0] -or $v.state.holds[1][1] -ne $otherEnd -or
        $v.actual[0] -or $v.actual[1] -or !$v.next[0][1]) { throw 'Plan recovery mixed revisions' }
    'PASS A2 changed plan recovered independently'
    if ($WaitForEvent) {
        $at = $v.next[0][0]
        $seconds = $at - [DateTimeOffset]::UtcNow.ToUnixTimeSeconds() + 3
        if ($seconds -lt 1 -or $seconds -gt 125) { throw 'Unexpected event time' }
        Start-Sleep -Seconds $seconds
        # Inspect the file before Get can itself trigger a scheduler pass.
        if ([IO.File]::ReadAllText("$d/AppsUseLightTheme") -ne '1') { throw 'Missed timer' }
        $v = Invoke-LumenArcProbe Get
        if (!$v.actual[0] -or $v.next[0][0] -le $at -or $v.actual[1] -or
            $v.state.holds[1][1] -ne $otherEnd) { throw 'Incorrect scheduled switch' }
        'PASS A2 real timer changed only the intended target'
    }
    Stop-LumenArcHost

    Start-Scenario 'solar'
    # Place the test near solar noon at any UTC time.
    $lon = [math]::Round(180 - 15 * [DateTime]::UtcNow.TimeOfDay.TotalHours, 2)
    [IO.File]::WriteAllText("$d/mock-position", (ConvertTo-Json -InputObject @(0, $lon)))
    $null = Invoke-LumenArcProbe Locate
    $v = Wait-MockPosition 0
    $v.cfg.plans[0].mode = 2
    $v = Invoke-LumenArcProbe @{Save=$v.cfg}
    if (!$v.actual[0] -or !$v.next[0]) { throw 'Expected solar daytime' }
    $v = Invoke-LumenArcProbe @{Paint=@(0,$false)}
    $since = $v.state.hold_since[0]
    Stop-LumenArcHost
    $state = Get-Content "$d/state.json" -Raw | ConvertFrom-Json
    $state.attempt = [DateTimeOffset]::UtcNow.AddHours(-25).ToUnixTimeSeconds()
    $state.cache[1] = $state.attempt
    [IO.File]::WriteAllText("$d/state.json", ($state | ConvertTo-Json -Depth 10))
    [IO.File]::WriteAllText("$d/mock-position", (ConvertTo-Json -InputObject @(0.01, $lon)))
    Start-LumenArcHost
    $v = Wait-MockPosition 0.01
    if ($v.actual[0] -or !$since -or $v.state.hold_since[0] -ne $since -or
        $v.state.holds[0][1] -ne $v.next[0][0]) { throw 'Refresh lost or misdated override' }
    $v.cfg.manual = @(0.02, $lon)
    $v = Invoke-LumenArcProbe @{Save=$v.cfg}
    if (!$v.actual[0] -or $v.state.holds[0] -or $v.state.hold_since[0]) { throw 'Explicit source change' }
    'PASS A3 automated refresh preserves override, explicit source change resets it'
} finally {
    try { if ($hostProcess -and !$hostProcess.HasExited) { Stop-LumenArcHost } }
    finally { Restore-LumenArcTestDirectory }
}
