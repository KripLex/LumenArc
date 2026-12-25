#Requires -Version 7
# Exercise scheduler and IPC recovery using the file-backed test host.
param([string]$Binary)
. "$PSScriptRoot/../common/test-host.ps1" -Suite events
if($Binary){$exe=(Resolve-Path -LiteralPath $Binary).Path}
function Wait-LocationIdle {
    for ($i = 0; $i -lt 40; $i++) {
        $v = Invoke-LumenArcProbe Get
        if ($v.state.status -ne '正在定位…') { return $v }
        Start-Sleep -Milliseconds 80
    }
    throw 'Mock location timeout'
}
Start-LumenArcHost
try {
    "Test directory $d"
    $v = Invoke-LumenArcProbe Get
    $now = Get-Date
    $m = $now.Hour * 60 + $now.Minute
    foreach ($p in $v.cfg.plans) {
        $p.mode = 1
        $p.times = @((($m+1320)%1440), (($m+240)%1440))
    }
    $v = Invoke-LumenArcProbe @{Save=$v.cfg}
    if (!$v.actual[0] -or !$v.actual[1]) { throw 'Expected light plan' }
    [IO.File]::WriteAllText("$d/high-contrast", '1')
    if (!(Invoke-LumenArcProbe Get).high) { throw 'Missing high contrast' }
    [IO.File]::WriteAllText("$d/AppsUseLightTheme", '0')
    [IO.File]::WriteAllText("$d/SystemUsesLightTheme", '0')
    $lock = [IO.File]::Open("$d/AppsUseLightTheme", 'Open', 'Read', 'None')
    try {
        [IO.File]::Move("$d/high-contrast", "$d/off")
        foreach ($i in 1..2) {
            $v = Invoke-LumenArcProbe Get
            if (!$v.errors[0] -or !$v.actual[1] -or $v.state.holds[1]) { throw 'Independent recovery' }
        }
    } finally { $lock.Dispose() }
    $v = Invoke-LumenArcProbe @{Retry=0}
    if (!$v.actual[0] -or $v.errors[0] -or $v.state.holds[0]) { throw 'False override after retry' }
    [IO.File]::WriteAllText("$d/AppsUseLightTheme", '0')
    if (!(Invoke-LumenArcProbe Get).state.holds[0]) { throw 'External change no longer detected' }
    'PASS A4 repeated read failure, independent recovery, subsequent external edit'

    foreach ($case in 'missing','cached','revoked') {
        if ($case -eq 'cached') {
            [IO.File]::WriteAllText("$d/mock-position", '[32.5,119.5]')
            $null = Invoke-LumenArcProbe Locate
            $v = Wait-LocationIdle
            if (!$v.state.cache) { throw 'Missing cache fixture' }
        }
        if ($case -eq 'revoked') {
            [IO.File]::WriteAllText("$d/denied", '1')
            $null = Invoke-LumenArcProbe Locate
            $v = Wait-LocationIdle
            if ($v.state.geo -or $v.state.status -notlike '*撤权*') { throw 'Missing denial' }
        }
        $v.cfg.manual = @(31.0,121.0)
        $v = Invoke-LumenArcProbe @{Save=$v.cfg}
        $v.cfg.manual = $null
        $v.cfg.plans[0].mode = 2
        $v = Invoke-LumenArcProbe @{Import=$v.cfg}
        if ($v.cfg.manual -or $v.state.geo -or $v.state.status -notlike '*自动定位已停用*') {
            throw "Inconsistent source $case"
        }
        if ($case -eq 'missing') {
            if ($v.next[0] -or $v.state.status -notlike '*等待位置*') { throw 'Expected no schedule' }
        } elseif (!$v.next[0] -or $v.state.status -notlike '*缓存*') { throw 'Expected cached position' }
        "PASS A5 import after $case"
    }

    $before = @(Select-String -LiteralPath "$d/lumenarc.log" -Pattern '已导入配置').Count
    [IO.File]::WriteAllText("$d/mock-slow-command", '1')
    $v.cfg.appearance = 2
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $v = Invoke-LumenArcProbe @{Import=$v.cfg}
    $after = @(Select-String -LiteralPath "$d/lumenarc.log" -Pattern '已导入配置').Count
    if ($watch.ElapsedMilliseconds -lt 2000 -or $after -ne ($before+1) -or
        !$v.receipt.id -or $v.msg -ne '已保存' -or $v.cfg.appearance -ne 2) { throw 'Lost or repeated commit' }
    'PASS B3 timed-out import confirmed once by receipt'
    # Close the pipe before the reply. The host must still quit exactly once.
    $name = [IO.File]::ReadAllText("$d/pipe-name")
    $client = [IO.Pipes.NamedPipeClientStream]::new('.', $name, 'InOut')
    try {
        $client.Connect(2000)
        $bytes = [Text.Encoding]::UTF8.GetBytes('"Quit"')
        $client.Write([BitConverter]::GetBytes([int]$bytes.Length))
        $client.Write($bytes)
        $client.Flush()
        $client.WaitForPipeDrain()
    } finally { $client.Dispose() }
    if (!$hostProcess.WaitForExit(5000)) { throw 'Host still running after Quit timeout' }
    if (@(Select-String -LiteralPath "$d/lumenarc.log" -Pattern '后台正常退出').Count -ne 1) {
        throw 'Unclean exit'
    }
    'PASS B3 quit completed after caller disconnected'
} finally {
    if (Test-Path "$d/mock-slow-command") { [IO.File]::Move("$d/mock-slow-command", "$d/normal") }
    try { Stop-LumenArcHost } finally { Restore-LumenArcTestDirectory }
}
