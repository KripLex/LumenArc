#Requires -Version 7.4
# Trusted simulated adapters only. No real devices or profile directories.
param([string]$Binary,[string]$Python)
. "$PSScriptRoot/../common/test-host.ps1" -Suite events
if($Binary){$exe=(Resolve-Path $Binary).Path}
$samples=(Resolve-Path "$PSScriptRoot/../../docs/adapters").Path
$root=(New-Item -ItemType Directory -Path "$d/devices" -Force).FullName
"Artifacts $d"
Copy-Item "$samples/file-demo","$samples/mouse-demo" $root -Recurse
$mouse="$root/mouse-demo"
$manifest="$mouse/device.toml"
$src=Get-Content $manifest -Raw
# Both phases use the same target to make the test independent of local time.
$src.Replace('[1000, 500]','[250, 250]').Replace('interval = 30','interval = 5') | Set-Content $manifest
& rustc --edition 2024 "$mouse/adapter.rs" -o "$mouse/adapter.exe"
if($LASTEXITCODE){throw 'Cannot build simulated adapter'}
if($Python){
    $Python=(Resolve-Path $Python).Path
    Copy-Item "$samples/python-demo" $root -Recurse
    $py="$root/python-demo"
    # Keep the demo's 5 s budget for Python cold starts on hosted runners.
    $config=(Get-Content "$py/device.toml" -Raw).Replace('C:\Python312\python.exe',$Python)
    $config | Set-Content "$py/device.toml"
}
[IO.File]::WriteAllText("$d/mock-peripherals",'1')
$feed="$root/file-demo/status.json"
$state=Get-Content $feed -Raw
$state | Set-Content $feed
function Get-Card([string]$Id){
 $v=Invoke-LumenArcProbe Get
 $v.adapters.cards | Where-Object {$_.manifest.device.id -eq $Id}
}
function Wait-Card([string]$Id,[scriptblock]$Check){
 $until=[DateTime]::UtcNow.AddSeconds(15)
 do{
    Start-Sleep -Milliseconds 120
    $item=Get-Card $Id
    if($item -and !$item.pending -and (& $Check $item)){return $item}
 }while([DateTime]::UtcNow -lt $until)
 throw "Adapter timeout $Id $Check $($item|ConvertTo-Json -Depth 8 -Compress) $((Invoke-LumenArcProbe Get).adapters.warning)"
}
function Send-Adapter($Item,$Op){
 $v=Invoke-LumenArcProbe @{Adapter=@($Item.hash,$Op)}
 if($v.msg){throw "Operation $Op failed $($v.msg)"}
}
function Refresh-Adapters { $null=Invoke-LumenArcProbe RefreshPeripherals }
try{
 Start-LumenArcHost
 $file=Wait-Card demo.file {param($c) $c.status.battery -eq 76 -and $c.status.charging}
 $m=Wait-Card demo.mouse {param($c) !$c.trusted -and !$c.status}
 if(!(Invoke-LumenArcProbe @{Adapter=@($file.hash,'Run')}).msg){throw 'File execution allowed'}
 if(!(Invoke-LumenArcProbe @{Adapter=@($m.hash,'AllowWrite')}).msg){throw 'Unsigned grant accepted'}
 Send-Adapter $m Run
 $m=Wait-Card demo.mouse {param($c) $c.trusted -and $c.status.polling_rate -eq 1000}
 if(!(Invoke-LumenArcProbe @{Adapter=@($m.hash,@{Set=125})}).msg){throw 'Wrote without permission'}
 Send-Adapter $m AllowWrite
 $m=Wait-Card demo.mouse {param($c) $c.write}
 if(!(Invoke-LumenArcProbe @{Adapter=@($m.hash,@{Set=333})}).msg){throw 'Unsupported rate'}
 Send-Adapter $m @{Set=125}
 $m=Wait-Card demo.mouse {param($c) $c.status.polling_rate -eq 125}
 $view=Invoke-LumenArcProbe Get
 $idx=[array]::IndexOf($view.adapters.cards.hash,$m.hash)
 $token=$view.peripherals[$idx].readings[1].session
 Send-Adapter $m @{RestoreChecked=@(1,$token,125)}
 $m=Wait-Card demo.mouse {param($c) $c.status.polling_rate -eq 1000}
 $v=Invoke-LumenArcProbe Get
 if($v.peripherals.Count -lt 2 -or ($v.peripherals[0..1].simulated -contains $false) -or ($v.peripherals[0].readings[0].rates -join ',') -ne '1000,1000' -or ($v.peripherals[1].readings[0].rates -join ',') -ne '1000,1000'){throw 'Native state changed'}
 $v=Invoke-LumenArcProbe @{Peripheral=@(1,@{Set=125})}
 if($v.peripherals[1].readings[0].rates[0] -ne 125 -or (Get-Card demo.mouse).status.polling_rate -ne 1000){throw 'Native write isolation'}
 'PASS parallel native and external devices have independent states'
 'PASS file, run consent, write consent, allowed rates, set and restore'
 $null=Invoke-LumenArcProbe Pause
 Send-Adapter $m Enable
 $m=Wait-Card demo.mouse {param($c) $c.enabled -and $c.status.polling_rate -eq 1000}
 Stop-LumenArcHost
 Start-LumenArcHost
 $m=Wait-Card demo.mouse {param($c) $c.enabled -and $c.write -and $c.status.polling_rate -eq 1000}
 Stop-LumenArcHost
 # Simulate old installations with an enabled grant but no per-link history.
 Move-Item "$d/peripherals.json" "$d/before-migration.json"
 Start-LumenArcHost
 $m=Wait-Card demo.mouse {param($c) $c.enabled -and $c.write -and $c.status.polling_rate -eq 1000}
 Refresh-Adapters
 $null=Wait-Card demo.mouse {param($c) $c.write -and $c.status.polling_rate -eq 1000}
 $migrated=(Get-Content "$d/peripherals.json" -Raw|ConvertFrom-Json).profiles.'demo.mouse'[1]
 if(!$migrated.enabled -or ($migrated.rule.hz -join ',') -ne '250,250'){throw 'Lost enabled legacy schedule on rescan'}
 'PASS authorized legacy migration across scans'
 Stop-LumenArcHost
 Start-LumenArcHost
 $m=Wait-Card demo.mouse {param($c) $c.enabled -and $c.write -and $c.status.polling_rate -eq 1000}
 $null=Invoke-LumenArcProbe Resume
 $m=Wait-Card demo.mouse {param($c) $c.enabled -and $c.status.polling_rate -eq 250}
 Send-Adapter $m @{Set=500}
 $m=Wait-Card demo.mouse {param($c) !$c.enabled -and $c.status.polling_rate -eq 500}
 # Neither the intent nor the main grant store can be updated. Refuse a
 # normal quit rather than silently restoring the old write grant on restart.
 $null=New-Item -ItemType Directory "$d/mock-fail-save-adapter-restriction","$d/mock-fail-save-adapter-access"
 try {
    $reply=Invoke-LumenArcProbe @{Adapter=@($m.hash,'ReadOnly')}
    if(!$reply.storage_error -or $reply.msg -notlike '*重启可能恢复*'){throw 'Missing read-only warning'}
    $refused=Invoke-LumenArcProbe Quit
    if($hostProcess.HasExited -or $refused.msg -notlike '*重试退出*'){throw 'Unsafe quit accepted'}
 }finally{
    Rename-Item -LiteralPath "$d/mock-fail-save-adapter-restriction" -NewName 'journal-enabled'
    Rename-Item -LiteralPath "$d/mock-fail-save-adapter-access" -NewName 'access-enabled'
 }
 Stop-LumenArcHost
 Start-LumenArcHost
 $m=Wait-Card demo.mouse {param($c) !$c.write -and $c.trusted}
 'PASS blocked read-only persistence refuses unsafe quit and retries after unlock'
 'PASS persistent grants, pause, resume, schedule, manual override and read-only mode'
 Add-Content $manifest '# changed'
 Refresh-Adapters
 $changed=Wait-Card demo.mouse {param($c) !$c.trusted -and $c.hash -ne $m.hash}
 if(!(Invoke-LumenArcProbe @{Adapter=@($m.hash,'Run')}).msg){throw 'Stale grant'}
 Send-Adapter $changed Run
 $changed=Wait-Card demo.mouse {param($c) $c.trusted -and !$c.write}
 Send-Adapter $changed AllowWrite
 $changed=Wait-Card demo.mouse {param($c) $c.write}
 $lock=[IO.File]::OpenRead("$d/adapter-access.json")
 try {
    $reply=Invoke-LumenArcProbe @{Adapter=@($changed.hash,'Revoke')}
    if(!$reply.storage_error -or !(Test-Path "$d/adapter-restriction.json")){throw 'Missing durable revocation'}
    Stop-LumenArcHost
 }finally{$lock.Dispose()}
 Start-LumenArcHost
 $null=Wait-Card demo.mouse {param($c) !$c.trusted -and !$c.write}
 if((Test-Path "$d/adapter-restriction.json") -or (Invoke-LumenArcProbe Get).storage_error){throw 'Revocation recovery incomplete'}
 'PASS revocation survives locked grant store and restart'
 (Get-Item $feed).LastWriteTimeUtc=[datetime]::UtcNow.AddMinutes(-10)
 Refresh-Adapters
 $null=Wait-Card demo.file {param($c) $c.error -like '*过期*' -and !$c.status}
 '{"connected":true,"battery":101}' | Set-Content $feed
 Refresh-Adapters
 $null=Wait-Card demo.file {param($c) $c.error -like '*越界*'}
 $state | Set-Content $feed
 Copy-Item "$root/file-demo" "$root/duplicate" -Recurse
 Refresh-Adapters
 Start-Sleep -Milliseconds 650
 $v=Invoke-LumenArcProbe Get
 if($v.adapters.warning -notlike '*重复*' -or (Get-Card demo.file)){throw 'Conflicting IDs accepted'}
 'schema_version = 0' | Set-Content "$root/duplicate/device.toml"
 Refresh-Adapters
 $null=Wait-Card demo.file {param($c) $c.status.battery -eq 76}
 if((Invoke-LumenArcProbe Get).adapters.warning -notlike '*无效*'){throw 'Broken profile not isolated'}
 'PASS changes invalidate consent, revoke, stale file, invalid values, duplicate ID and malformed profile'
 if($Python){
    $p=Wait-Card demo.python {param($c) !$c.trusted}
    if($p.manifest.adapter.timeout -ne 5){throw 'Expected the demo Python timeout of 5 seconds'}
    Send-Adapter $p Run
    $p=Wait-Card demo.python {param($c) $c.status.battery -eq 94}
    'PASS Python reader returned 94% with the default 5 s timeout'
    # The adapter must time out before the sleeper exits or Wait-Card expires (15 s).
    foreach($case in @(@('import time; time.sleep(10)','适配器超时'),@('print("x"*9000)','过长'),@('print("invalid")','JSON'),@('raise SystemExit(7)','失败'))){
        $case[0] | Set-Content "$py/adapter.py"
        Refresh-Adapters
        $p=Wait-Card demo.python {param($c) !$c.trusted -and $c.hash -ne $p.hash}
        Send-Adapter $p Run
        $p=Wait-Card demo.python {param($c) $c.error -like "*$($case[1])*"}
        if(!(Get-Card demo.file).status.connected){throw 'Other adapter affected'}
    }
    'PASS Python reader, script invalidation, timeout, oversized output, bad JSON and exit failures'
    # Simulate an adapter claiming success without changing the actual state.
    $config + @'

polling_rate_write = true
[polling_rate]
options = [500, 1000]
'@ | Set-Content "$py/device.toml"
    @'
import json, sys
if sys.argv[1] == "status":
    print(json.dumps(dict(connected=True, connection="usb", polling_rate=1000)))
else:
    print(json.dumps(dict(success=True, polling_rate=500)))
'@ | Set-Content "$py/adapter.py"
    Refresh-Adapters
    $p=Wait-Card demo.python {param($c) !$c.trusted -and $c.manifest.capabilities.polling_rate_write}
    Send-Adapter $p Run
    $p=Wait-Card demo.python {param($c) $c.status.polling_rate -eq 1000}
    Send-Adapter $p AllowWrite
    $p=Wait-Card demo.python {param($c) $c.write}
    Send-Adapter $p @{Set=500}
    $p=Wait-Card demo.python {param($c) !$c.write -and $c.error -like '*回读*锁定*'}
    Stop-LumenArcHost
    Start-LumenArcHost
    $p=Wait-Card demo.python {param($c) $c.trusted -and !$c.write -and $c.error -like '*未确认*'}
    if(!(Invoke-LumenArcProbe @{Adapter=@($p.hash,@{Set=500})}).msg){throw 'Write lock lost after restart'}
    'PASS dishonest acknowledgement detected and writes blocked across restart'
    # Change the entry point *without* refreshing. A stale UI command must never run it.
    'open("unexpected-run","w").close()' | Set-Content "$py/adapter.py"
    Send-Adapter $p AllowWrite
    $null=Wait-Card demo.python {param($c) $c.error -like '*已变化*'}
    if(Test-Path "$py/unexpected-run"){throw 'Replaced script executed'}
    'PASS launch-time digest mismatch prevented execution'
 }
}finally{
 try{if($hostProcess){Stop-LumenArcHost}}finally{Restore-LumenArcTestDirectory}
}
