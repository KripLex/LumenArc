#Requires -Version 7
# File-backed host only. No real theme, location or startup changes.
param([string]$Binary)
. "$PSScriptRoot/../common/test-host.ps1" -Suite events
if ($Binary) { $exe = (Resolve-Path -LiteralPath $Binary).Path }
try {
    "Test directory $d"
    Start-LumenArcHost
    $v = Invoke-LumenArcProbe Get
    $v.cfg.appearance = 2
    $v = Invoke-LumenArcProbe @{Import=$v.cfg}
    $backup = "$d/before-import.toml"
    if ($v.cfg.appearance -ne 2 -or [IO.File]::ReadAllText($backup) -notmatch 'appearance = 0') {
        throw 'Initial import failed'
    }
    $original = (Get-FileHash $backup).Hash
    $current = (Get-FileHash "$d/config.toml").Hash
    foreach ($case in 'create','replace') {
        if ($case -eq 'create') {
            $null = [IO.Directory]::CreateDirectory("$d/mock-fail-save-config")
        } else {
            $lock = [IO.File]::Open("$d/config.toml", 'Open', 'Read', 'Read')
        }
        try {
            $v.cfg.appearance = 0
            $v = Invoke-LumenArcProbe @{Import=$v.cfg}
        } finally {
            if ($case -eq 'create') { [IO.Directory]::Move("$d/mock-fail-save-config","$d/unblocked") }
            else { $lock.Dispose() }
        }
        if ($v.msg -notlike '*失败*' -or $v.cfg.appearance -ne 2 -or
            (Get-FileHash "$d/config.toml").Hash -ne $current -or
            (Get-FileHash $backup).Hash -ne $original -or
            (Get-ChildItem "$d/before-import-*.toml")) { throw "Lost restore source: $case" }
        "PASS failed config $case preserves prior backup and live configuration"
    }
    $lock = [IO.File]::Open($backup, 'Open', 'Read', 'Read')
    try {
        $v.cfg.appearance = 0
        $v = Invoke-LumenArcProbe @{Import=$v.cfg}
    } finally { $lock.Dispose() }
    $copies = @(Get-ChildItem "$d/before-import-*.toml")
    if ($v.cfg.appearance -ne 0 -or (Get-FileHash $backup).Hash -ne $original -or
        $copies.Count -ne 1 -or !$v.msg.Contains($copies[0].Name) -or
        [IO.File]::ReadAllText($copies[0].FullName) -notmatch 'appearance = 2') {
        throw 'Missing recovery copy after failed backup replacement'
    }
    'PASS locked backup retains both configurations and reports alternate filename'

    $minute = [int][Math]::Floor((Get-Date).TimeOfDay.TotalMinutes)
    $v.cfg.plans[0].mode = 1
    $v.cfg.plans[0].times = @((($minute+1140)%1440),(($minute+300)%1440))
    $v = Invoke-LumenArcProbe @{Save=$v.cfg}
    if (!$v.actual[0] -or $v.cfg.plans[0].mode -ne 1) { throw 'Expected light plan' }
    [IO.File]::WriteAllText("$d/high-contrast",'1')
    if (!(Invoke-LumenArcProbe Get).high) { throw 'High contrast missing' }
    Stop-LumenArcHost
    [IO.File]::Move("$d/high-contrast","$d/off")
    [IO.File]::WriteAllText("$d/AppsUseLightTheme",'0')
    Start-LumenArcHost
    $v = Invoke-LumenArcProbe Get
    if ($v.high -or !$v.actual[0] -or $v.state.holds[0]) { throw 'False hold after contrast exit' }
    Stop-LumenArcHost
    [IO.File]::WriteAllText("$d/AppsUseLightTheme",'0')
    Start-LumenArcHost
    $v = Invoke-LumenArcProbe Get
    if ($v.actual[0] -or !$v.state.holds[0]) { throw 'Normal offline edit was ignored' }
    'PASS high contrast exit across restart and subsequent real external edit'

    # The unit test fixes the date at a winter solstice week. Here we also
    # exercise the live worker on the current date, even outside winter.
    $lat = if ((Get-Date).Month -in 4..9) { -65 } else { 65 }
    function Wait-ReviewFix([int]$Expected) {
        for ($i = 0; $i -lt 40; $i++) {
            $view = Invoke-LumenArcProbe Get
            if ($view.state.geo -and $view.state.cache -and $view.state.cache[0][0] -eq $Expected) {
                return $view
            }
            Start-Sleep -Milliseconds 80
        }
        throw 'Expected a fresh position without clearing the cache'
    }
    [IO.File]::WriteAllText("$d/mock-position","[$lat,0]")
    $null = Invoke-LumenArcProbe Locate
    $v = Wait-ReviewFix $lat
    $v.cfg.manual = @(0,0)
    $v.cfg.plans[0].mode = 2
    $v.cfg.plans[0].offsets = @(120,-120)
    $v = Invoke-LumenArcProbe @{Save=$v.cfg}
    if (!$v.cfg.manual -or $v.cfg.plans[0].mode -ne 2) { throw 'Expected valid solar plan' }
    [IO.File]::WriteAllText("$d/mock-position",'[1,0]')
    $null = Invoke-LumenArcProbe Locate
    $v = Wait-ReviewFix 1
    if ($v.cfg.manual -or $v.conflict[0] -or !$v.next[0]) { throw 'Did not resume solar plan' }
    'PASS fresh location replaces stale high-latitude cache'
} finally {
    try { if ($hostProcess -and !$hostProcess.HasExited) { Stop-LumenArcHost } }
    finally { Restore-LumenArcTestDirectory }
}
