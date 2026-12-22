#Requires -Version 7.4
param([Parameter(Mandatory)][string]$Python,[string]$Project="$PSScriptRoot\../..")
$project=(Resolve-Path -LiteralPath $Project).Path
$Python=(Resolve-Path -LiteralPath $Python).Path
. "$project/scripts/common/test-host.ps1" -Suite events
$exe=(Resolve-Path "$project/target/debug/lumenarc.exe").Path
$d=(New-Item -ItemType Directory -Path "$project/target/v1-$([guid]::NewGuid())").FullName
Set-LumenArcTestDirectory $d
$script:hostProcess=$null
function Wait-ReviewConnection([scriptblock]$Condition) {
    for($n=0;$n -lt 70;$n++){
        Start-Sleep -Milliseconds 110
        $v=Invoke-LumenArcProbe Get
        $card=$v.adapters.cards[2]
        if($card -and !$card.pending -and (& $Condition $card)){return $v}
    }
    throw "Timeout $Condition"
}
try {
    "Isolated fixture $d"
    $dir=(New-Item -ItemType Directory -Path "$d/devices/demo").FullName
    $cfg=(Get-Content "$project/docs/adapters/python-demo/device.toml" -Raw).Replace('C:\Python312\python.exe',$Python)
    $cfg + @'

polling_rate_write = true
[polling_rate]
options = [125, 500, 1000]
'@ | Set-Content "$dir/device.toml"
    @'
import sys, json
from pathlib import Path
link = Path("link.txt").read_text().strip()
state = Path(link + ".txt")
if sys.argv[1] == "status":
    print(json.dumps(dict(connected=True,connection=link,polling_rate=int(state.read_text()))))
elif sys.argv[1] == "set-polling-rate":
    state.write_text(sys.argv[2])
    print(json.dumps(dict(success=True,polling_rate=int(sys.argv[2]))))
'@ | Set-Content "$dir/adapter.py"
    'usb' | Set-Content "$dir/link.txt"
    '1000' | Set-Content "$dir/usb.txt"
    '500' | Set-Content "$dir/2.4G.txt"
    Start-LumenArcHost
    $v=Wait-ReviewConnection {param($c) !$c.trusted}
    $id=$v.adapters.cards[2].hash
    $null=Invoke-LumenArcProbe @{Adapter=@($id,'Run')}
    $null=Wait-ReviewConnection {param($c) $c.status.connection -eq 'usb'}
    $null=Invoke-LumenArcProbe @{Adapter=@($id,'AllowWrite')}
    $v=Wait-ReviewConnection {param($c) $c.write -and $c.status.connection -eq 'usb'}
    $usbToken=$v.peripherals[2].readings[0].session
    $manual=@{Adapter=@($id,@{Control=@{Apply=@($usbToken,125)}})}
    '2.4G' | Set-Content "$dir/link.txt"
    $null=Invoke-LumenArcProbe RefreshPeripherals
    $v=Wait-ReviewConnection {param($c) $c.status.connection -eq '2.4G'}
    $wirelessToken=$v.peripherals[2].readings[1].session
    $result=Invoke-LumenArcProbe $manual
    $v=Wait-ReviewConnection {param($c) $c.status.connected}
    if($usbToken -eq $wirelessToken -or $result.msg -notlike '*变化*' -or $v.adapters.cards[2].status.polling_rate -ne 500){throw 'Stale USB request accepted'}
    "V1 usb_token=$usbToken receiver_token=$wirelessToken old_usb_command=$($result.msg) before=1000,500 after=$((Get-Content "$dir/usb.txt" -Raw).Trim()),$((Get-Content "$dir/2.4G.txt" -Raw).Trim())"
} finally {
    try { if($hostProcess){Stop-LumenArcHost} } finally { Restore-LumenArcTestDirectory }
}
