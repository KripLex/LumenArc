#Requires -Version 7.4
param([string]$Project="$PSScriptRoot\../..")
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
    for($n=0;$n -lt 1024;$n++){ $profiles["former.$n"]=@($p,$p) }
    @{interfaces=@($p,$p,$p,$p);profiles=$profiles} | ConvertTo-Json -Compress -Depth 10 | Set-Content "$d/peripherals.json"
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
    "CAPACITY before=1024 saved=$count message=$($v.msg) storage_error=$($v.storage_error)"
    Stop-LumenArcHost
    Start-LumenArcHost
    $v=Invoke-LumenArcProbe Get
    if($count -ne 1024 -or $v.storage_error -or $v.peripherals[0].rule.plan.mode -ne 1){throw 'Capacity corruption'}
    "CAPACITY restarted_storage_error=$($v.storage_error) keyboard_mode=$($v.peripherals[0].rule.plan.mode)"
} finally {
    try { if($hostProcess){Stop-LumenArcHost} } finally { Restore-LumenArcTestDirectory }
}
