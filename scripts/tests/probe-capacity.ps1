#Requires -Version 7.4
param([string]$Project="$PSScriptRoot/../..")
$project=(Resolve-Path -LiteralPath $Project).Path
. "$project/scripts/common/test-host.ps1" -Suite events
$exe=(Resolve-Path "$project/target/debug/lumenarc.exe").Path
$d=(New-Item -ItemType Directory -Path "$project/target/capacity-$([guid]::NewGuid())").FullName
Set-LumenArcTestDirectory $d
$script:hostProcess=$null
try {
    "Isolated fixture $d"
    $null=New-Item -ItemType Directory "$d/devices"
    Copy-Item -LiteralPath "$project/docs/adapters/v2-file" -Destination "$d/devices" -Recurse
    (Get-Item "$d/devices/v2-file/status.json").LastWriteTimeUtc=[DateTime]::UtcNow
    [IO.File]::WriteAllText("$d/mock-peripherals","1")
    $p=@{rule=@{plan=@{mode=0;times=@(420,1140);offsets=@(0,0)};hz=@(1000,500)};enabled=$false;hold=$null;since=$null}
    $profiles=@{}
    for($n=0;$n -lt 1023;$n++){ $profiles["former.$n"]=@($p,$p) }
    @{interfaces=@($p,$p,$p,$p);profiles=$profiles} | ConvertTo-Json -Compress -Depth 10 | Set-Content "$d/peripherals.json"
    Copy-Item -LiteralPath "$project/docs/adapters/mouse-demo" -Destination "$d/devices" -Recurse
    & rustc --edition 2024 "$d/devices/mouse-demo/adapter.rs" -o "$d/devices/mouse-demo/adapter.exe"
    if($LASTEXITCODE){throw 'build mock'}
    Start-LumenArcHost
    for($i=0;$i -lt 60;$i++){
        $v=Invoke-LumenArcProbe Get
        if($v.adapters.cards[2].status.connected){break}
        Start-Sleep -Milliseconds 100
    }
    if($v.storage_error -or !$v.adapters.cards[2].status.connected){throw 'Bad capacity fixture'}
    $rule=@{plan=@{mode=1;times=@(420,1140);offsets=@(0,0)};hz=@(500,500)}
    $v=Invoke-LumenArcProbe @{Adapter=@($v.adapters.cards[0].hash,@{Control=@{Plan=@(0,$rule)}})}
    $count=(Get-Content "$d/peripherals.json" -Raw | ConvertFrom-Json -AsHashtable).profiles.Count
    "CAPACITY before=1023 saved=$count message=$($v.msg) storage_error=$($v.storage_error)"
    $saved=Get-Content "$d/peripherals.json" -Raw|ConvertFrom-Json -AsHashtable
    "UNTRUSTED trusted=$($v.adapters.cards[3].trusted) id=$($v.adapters.cards[3].manifest.device.id) saved_without_consent=$($saved.profiles.ContainsKey('demo.mouse'))"
    Stop-LumenArcHost
    Copy-Item -LiteralPath "$d/devices/mouse-demo" -Destination "$d/devices/selected" -Recurse
    $manifest="$d/devices/selected/device.toml"
    (Get-Content $manifest -Raw).Replace('demo.mouse','demo.selected') | Set-Content $manifest
    Start-LumenArcHost
    function Wait-Selected([scriptblock]$Condition) {
        for($i=0;$i -lt 80;$i++){
            $state=Invoke-LumenArcProbe Get
            $card=$state.adapters.cards | Where-Object {$_.manifest.device.id -eq 'demo.selected'}
            if($card -and !$card.pending -and (& $Condition $card)){return $state}
            Start-Sleep -Milliseconds 100
        }
        throw "R9 timeout $Condition"
    }
    $v=Wait-Selected {param($c) !$c.trusted}
    if($v.adapters.cards[3].manifest.device.id -ne 'demo.mouse' -or $saved.profiles.ContainsKey('demo.mouse') -or $count -ne 1023 -or $v.storage_error -or $v.peripherals[0].rule.plan.mode -ne 1){throw 'Capacity corruption'}
    "CAPACITY restarted_storage_error=$($v.storage_error) keyboard_mode=$($v.peripherals[0].rule.plan.mode)"
    $id=($v.adapters.cards | Where-Object {$_.manifest.device.id -eq 'demo.selected'}).hash
    $null=Invoke-LumenArcProbe @{Adapter=@($id,'Run')}
    $null=Wait-Selected {param($c) $c.status.connected}
    $null=Invoke-LumenArcProbe @{Adapter=@($id,'AllowWrite')}
    $null=Wait-Selected {param($c) $c.status.connected -and $c.write}
    foreach($hz in 500,250){
        $rule.hz=@($hz,$hz)
        $v=Invoke-LumenArcProbe @{Adapter=@($id,@{Control=@{Plan=@(1,$rule)}})}
        $saved=(Get-Content "$d/peripherals.json" -Raw | ConvertFrom-Json -AsHashtable).profiles
        if($v.msg -notlike '*已保存*' -or $saved.Count -ne 1024 -or $saved.ContainsKey('demo.mouse') -or
            $saved['demo.selected'][1].rule.hz[0] -ne $hz){throw "R9 save at capacity failed $hz $($v.msg)"}
        "CAPACITY selected=$hz saved=$($saved.Count)"
    }
} finally {
    try { if($hostProcess){Stop-LumenArcHost} } finally { Restore-LumenArcTestDirectory }
}
