#Requires -Version 7.4
# Launch the actual embedded EXEs under their isolated simulator flag.
param([Parameter(Mandatory)][string]$Binary,[string]$Python)
. "$PSScriptRoot/../common/test-host.ps1" -Suite events
$null=New-Item -ItemType Directory "$d/devices","$d/portable","$d/peripheral-backups" -Force
$exe="$d\portable\LumenArc.exe"
Copy-Item $Binary $exe
"Artifacts $d"
[IO.File]::WriteAllText("$d/mock-official",'1')
[IO.File]::WriteAllText("$d/peripheral-backups/last-0.bin",'preserve')
$samples="$PSScriptRoot/../../docs/adapters"
Copy-Item "$samples/v2-file" "$d/devices" -Recurse
(Get-Item "$d/devices/v2-file/status.json").LastWriteTimeUtc=[datetime]::UtcNow
$dir="$d/devices/v2-demo"
if($Python){
    Copy-Item "$samples/v2-demo" "$d/devices" -Recurse
    $cfg=(Get-Content "$dir/device.toml" -Raw).Replace('C:\Python312\python.exe',(Resolve-Path $Python).Path)
    $cfg | Set-Content "$dir/device.toml"
}
$mx='cherry.mx83'
$m6='keychron.m6-1k'
$demo='demo.dual'
function Wait-Device([string]$Id,[scriptblock]$Check){
    $until=[datetime]::UtcNow.AddSeconds(20)
    do{
        Start-Sleep -Milliseconds 115
        $v=Invoke-LumenArcProbe Get
        $cards=@($v.adapters.cards)
        for($i=0;$i -lt $cards.Count;$i++){
            if($cards[$i].manifest.device.id -ne $Id){continue}
            $c=$cards[$i]
            $state=$v.peripherals[$i]
            if(!$c.pending -and (& $Check $c $state)){return $c}
        }
    }while([datetime]::UtcNow -lt $until)
    throw "Timeout $Id $Check $(ConvertTo-Json $c -Depth 6 -Compress) $($v.adapters.warning)"
}
function Send-Op($Card,$Op){
    $v=Invoke-LumenArcProbe @{Adapter=@($Card.hash,$Op)}
    if($v.msg -match '不可|不支持|无效|失败|只读|拒绝|请等待|变化|请先'){throw $v.msg}
}
function Set-Mode([string]$Mode){
    [IO.File]::WriteAllText("$dir/link.txt",$Mode)
    $null=Invoke-LumenArcProbe RefreshPeripherals
}
function Get-Rule([int]$Rate){
    @{plan=@{mode=1;times=@(420,1140);offsets=@(0,0)};hz=@($Rate,$Rate)}
}
$legacy=@((Get-Rule 2000),(Get-Rule 500))
ConvertTo-Json -InputObject $legacy -Depth 8 | Set-Content "$d/peripherals.json"
try{
    Start-LumenArcHost
    $keyboard=Wait-Device $mx {param($c,$s) $c.official -and $c.status.battery -eq 84 -and !$s.armed -and $s.rule.hz[0] -eq 2000}
    $mouse=Wait-Device $m6 {param($c,$s) $c.official -and $c.status.battery -eq 99 -and $s.rule.hz[0] -eq 500}
    if(@(Get-ChildItem "$d/official-adapters/*/*.exe").Count -ne 2 -or @(Get-ChildItem "$d/portable").Count -ne 1){throw 'Embedding'}
    Send-Op $keyboard @{Control=@{Apply=@(1,8000)}}
    Send-Op $mouse @{Control=@{Apply=@(1,125)}}
    $null=Wait-Device $mx {param($c,$s) ($s.readings[0].rates -join ',') -eq '8000,1000'}
    $null=Wait-Device $m6 {param($c,$s) ($s.readings[0].rates -join ',') -eq '125,125'}
    $null=Wait-Device demo.headset {param($c,$s) $s.readings[1].bluetooth -and $c.status.battery -eq 76}
    'PASS single EXE extraction, legacy rules, official persistent HID simulations, independent and linked rates, v2 file'
    Send-Op $keyboard @{Control=@{Plan=@(0,(Get-Rule 4000))}}
    Send-Op $keyboard @{Control=@{Enable=1}}
    $null=Wait-Device $mx {param($c,$s) $s.armed -and $c.status.polling_rate -eq 4000}
    if($Python){
        $p=Wait-Device $demo {param($c) !$c.official -and !$c.trusted}
        Send-Op $p Run
        $p=Wait-Device $demo {param($c) $c.status.polling_rate -eq 1000}
        Send-Op $p AllowWrite
        $p=Wait-Device $demo {param($c) $c.write -and $c.status.connected}
        Send-Op $p @{Control=@{Plan=@(0,(Get-Rule 2000))}}
        Send-Op $p @{Control=@{Enable=1}}
        $p=Wait-Device $demo {param($c,$s) $s.armed -and $c.status.polling_rate -eq 2000}
        Send-Op $p @{Control=@{Apply=@(1,125)}}
        $p=Wait-Device $demo {param($c,$s) $s.hold[0] -eq 125 -and $c.status.polling_rate -eq 125}
        Send-Op $p @{Control=@{Restore=0}}
        $p=Wait-Device $demo {param($c,$s) !$s.hold -and $c.status.polling_rate -eq 2000}
        Set-Mode receiver
        $p=Wait-Device $demo {param($c,$s) !$s.armed -and $c.status.polling_rate -eq 500}
        $session=(Get-Item "$dir/link.txt").LastWriteTimeUtc
        $v=Invoke-LumenArcProbe Get
        $i=[array]::IndexOf($v.adapters.cards.hash,$p.hash)
        $token=$v.peripherals[$i].readings[1].session
        foreach($argsPair in @(@(1,125),@($token,2000))){
            $v=Invoke-LumenArcProbe @{Adapter=@($p.hash,@{Control=@{Apply=$argsPair}})}
            if($v.msg -notlike '*无效*'){throw 'Session or transport rate accepted'}
        }
        Send-Op $p @{Control=@{Plan=@(1,(Get-Rule 125))}}
        Send-Op $p @{Control=@{Enable=$token}}
        $p=Wait-Device $demo {param($c,$s) $s.armed -and $c.status.polling_rate -eq 125}
        Set-Mode off
        $p=Wait-Device $demo {param($c) $c.status -and !$c.status.connected}
        $v=Invoke-LumenArcProbe @{Adapter=@($p.hash,@{Control=@{Plan=@(0,(Get-Rule 500))}})}
        if($v.msg -notlike '*连接已变化*'){throw 'Accepted a queued USB plan while offline'}
        Set-Mode sleep
        $null=Wait-Device $demo {param($c,$s) $s.readings[1].waiting}
        Set-Mode bt
        $p=Wait-Device $demo {param($c) $c.status.connection -eq 'bluetooth'}
        $v=Invoke-LumenArcProbe @{Adapter=@($p.hash,@{Control=@{Apply=@($token,500)}})}
        if($v.msg -notlike '*蓝牙*'){throw 'Bluetooth not read only'}
        Set-Mode usb
        $null=Wait-Device $demo {param($c,$s) $s.armed -and $s.rule.hz[0] -eq 2000 -and $c.status.connection -eq 'usb'}
        'PASS v2 persistent Python, USB/receiver profiles, stale session, unsupported rate, hold/restore, sleep and Bluetooth'
    }
    Stop-LumenArcHost
    Start-LumenArcHost
    $null=Wait-Device $mx {param($c,$s) $s.armed -and $c.status.polling_rate -eq 4000}
    if($Python){
        $null=Wait-Device $demo {param($c,$s) $s.armed -and $s.rule.hz[0] -eq 2000}
        $cfg.Replace('persistent','oneshot') | Set-Content "$dir/device.toml"
        $null=Invoke-LumenArcProbe RefreshPeripherals
        $p=Wait-Device $demo {param($c) !$c.trusted}
        Send-Op $p Run
        $p=Wait-Device $demo {param($c) $c.status.connected}
        Send-Op $p AllowWrite
        $p=Wait-Device $demo {param($c,$s) $c.write -and !$s.armed}
        $v=Invoke-LumenArcProbe Get
        $i=[array]::IndexOf($v.adapters.cards.hash,$p.hash)
        Send-Op $p @{Control=@{Apply=@($v.peripherals[$i].readings[0].session,500)}}
        $null=Wait-Device $demo {param($c) $c.status.polling_rate -eq 500}
        Send-Op $p @{RestoreChecked=@(0,$v.peripherals[$i].readings[0].session,500)}
        $null=Wait-Device $demo {param($c) $c.status.polling_rate -eq 1000}
        'PASS restart, changed fingerprint requires reapproval, v2 oneshot and adapter backup restore'
    }
    Stop-LumenArcHost
    if((Get-Content "$d/peripheral-backups/last-0.bin" -Raw) -ne 'preserve'){throw 'Backup changed'}
    $file="$d/official-adapters/$($keyboard.folder)/device.toml"
    $originalHash=(Get-FileHash -LiteralPath $file).Hash
    Add-Content $file '# changed'
    if((Get-FileHash -LiteralPath $file).Hash -eq $originalHash){throw 'Tamper fixture failed'}
    $null=New-Item -ItemType Directory "$d/devices/impostor"
    Copy-Item "$d/devices/v2-file/status.json" "$d/devices/impostor"
    (Get-Content "$d/devices/v2-file/device.toml" -Raw).Replace('demo.headset',$mx) | Set-Content "$d/devices/impostor/device.toml"
    Start-LumenArcHost
    # On restart the host reinstalls official files from its embedded image.
    $null=Wait-Device $mx {param($c) !$c.error -and $c.status.connected}
    if((Get-FileHash -LiteralPath $file).Hash -ne $originalHash){throw 'Embedded manifest was not restored'}
    if((Invoke-LumenArcProbe Get).adapters.warning -notlike '*保留*'){throw 'Reserved ID not protected'}
    $null=Wait-Device $m6 {param($c) $c.status.connected}
    'PASS official manifest integrity recovery, reserved ID, native backup preservation and fault isolation'
}finally{
    try{if($hostProcess){Stop-LumenArcHost}}finally{Restore-LumenArcTestDirectory}
}
