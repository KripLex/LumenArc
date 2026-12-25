#Requires -Version 7.4
# Isolated display and journal regressions. No real hardware access.
param([string]$Binary="$PSScriptRoot/../../target/release/lumenarc.exe")
$ErrorActionPreference='Stop'
$root=(Resolve-Path "$PSScriptRoot/../..").Path
$exePath=(Resolve-Path -LiteralPath $Binary).Path
$runRoot=(New-Item -ItemType Directory -Path "$root/target/adjustments-$([guid]::NewGuid())").FullName
"Case directory $runRoot"
function Test-ReviewExpectation($Id, [bool]$Ok, $Details) {
    if (!$Ok) { throw "FAIL $Id $Details" }
    "PASS $Id $Details"
}
function Write-Fixture($Name, $Value) {
    [IO.File]::WriteAllText((Join-Path $d $Name), [string]$Value)
}
function Get-DisplayResult($Command) {
    $null = Invoke-LumenArcProbe @{Display=$Command}
    foreach ($i in 1..60) {
        $v=Invoke-LumenArcProbe Get
        if (!$v.display.busy -and $v.display.monitors.Count -eq 2) {return $v}
        Start-Sleep -Milliseconds 60
    }
    throw 'No stable display state'
}
function Get-ReportWhen([scriptblock]$Condition) {
    foreach ($i in 1..60) {
        $v=Invoke-LumenArcProbe Get
        if (& $Condition $v) {return $v}
        Start-Sleep -Milliseconds 80
    }
    throw "Power report timeout $Condition"
}
foreach ($scenario in 'low-control','low-io','cancel','supply','fresh','multi','scan-busy','retry-low','refresh-io','journal','resume','trial-pause','trial-edit','trial-revert','rate-hold','stale-config') {
    . "$root/scripts/common/test-host.ps1" -Suite events
    $exe = $exePath
    $d = (New-Item -ItemType Directory -Path "$runRoot/$scenario").FullName
    Set-LumenArcTestDirectory $d
    $script:hostProcess = $null
    try {
        if ($env:LUMENARC_TEST_DIR -ne $d -or !$d.StartsWith($runRoot)) {throw 'Test isolation failed'}
        Write-Fixture mock-ac 1
        Write-Fixture mock-peripherals 1
        if ($scenario -like 'low-*') {
            Write-Fixture 'safety.json' '{"seconds":10,"confirm_low":true,"verified_only":false}'
            if ($scenario -eq 'low-io') {$null=New-Item -ItemType Directory "$d/mock-fail-save-brightness-verified"}
        }
        Start-LumenArcHost
        $v=Invoke-LumenArcProbe Get
        if (!$v.peripherals[0].simulated) {throw 'Expected mock devices'}
        switch ($scenario) {
            {$_ -like 'low-*'} {
                if ($v.safety.verified_only) {throw 'Unexpected safety policy'}
                $cfg=$v.cfg
                $cfg.power.enabled[0]=$true
                $cfg.power.brightness=@(5,5,5,5)
                $null=Invoke-LumenArcProbe @{Save=$cfg}
                $v=Get-ReportWhen {param($r) $r.power.originals[0].Count -eq 2}
                $levels=$v.power.brightness -join ','
                foreach ($id in 'screen-in','screen-out') {
                    $file=Join-Path $d "mock-$id"
                    if ((Test-Path $file) -and [int](Get-Content $file -Raw) -ne 70) {throw "Unexpected write to $id"}
                }
                if ($scenario -eq 'low-io' -and !$v.power.faults[0]) {throw 'Verification failure not reported'}
                Test-ReviewExpectation $scenario ($levels -eq '70,70') "brightness=$levels expected=70,70 consent=false status=$($v.power.status[0] -join ' / ')"
            }
            'stale-config' {
                $old=$v.cfg
                $base=$v.config_revision
                $old.appearance=1
                $v=Invoke-LumenArcProbe @{Save=$old}
                $old.appearance=2
                $v=Invoke-LumenArcProbe @{SaveChecked=@($old,$null,$base)}
                Test-ReviewExpectation $scenario ($v.cfg.appearance -eq 1 -and $v.msg -like '配置已变化*') $v.msg
            }
            {$_ -like 'trial-*'} {
                $null=Invoke-LumenArcProbe @{Safety=@{seconds=10;confirm_low=$true;verified_only=$false}}
                Write-Fixture mock-verify-delay-ms 1600
                if($scenario -ne 'trial-revert'){Write-Fixture mock-brightness-keep 1}
                $cfg=$v.cfg
                $cfg.power.enabled[0]=$true
                $cfg.power.unified=$false
                $cfg.power.screens=@{'screen-in'=@(5,5,5,5);'screen-out'=@(50,50,50,50)}
                $null=Invoke-LumenArcProbe @{Save=$cfg}
                $null=Get-ReportWhen {param($r) Test-Path -LiteralPath "$d/mock-verifying"}
                if($scenario -eq 'trial-pause'){
                    $v=Invoke-LumenArcProbe Pause
                    if(!$v.state.paused -or (Test-Path "$d/mock-screen-in")){throw 'Pause missed trial preflight'}
                }else{Write-Fixture mock-screen-out 33}
                $v=Get-ReportWhen {param($r) $r.power.originals[0].Count -eq 2}
                if($scenario -eq 'trial-pause'){
                    Test-ReviewExpectation $scenario (!(Test-Path "$d/mock-screen-in") -and !(Test-Path "$d/mock-screen-out")) 'no device writes'
                }else{
                    Test-ReviewExpectation $scenario ($v.power.held[0] -and $v.power.brightness[1] -eq 33) 'second screen manual'
                    Stop-LumenArcHost
                    Start-LumenArcHost
                    $null=Get-ReportWhen {param($r) $r.power.held[0] -and $r.power.brightness[1] -eq 33}
                }
            }
            'rate-hold' {
                $null=Get-DisplayResult Scan
                Write-Fixture mock-refresh-keep 1
                $rule=@{plan=@{mode=3;times=@(420,1140);offsets=@(0,0)};rates=@(@(120000,120000),@(120000,120000))}
                $null=Get-DisplayResult @{Save=@('mock-0',$rule)}
                $v=Get-DisplayResult @{Apply=@('mock-0',120000,60000)}
                if(!$v.display.monitors[0].held){throw 'Missing manual hold'}
                Write-Fixture mock-0 120000
                $v=Get-DisplayResult Scan
                if($v.display.status -like '*60 Hz*'){throw 'Stale rate banner'}
                Stop-LumenArcHost
                Start-LumenArcHost
                $v=Get-ReportWhen {param($r) !$r.display.busy -and $r.display.monitors.Count -eq 2}
                Test-ReviewExpectation $scenario ($v.display.monitors[0].mhz -eq 120000) 'external rate survives restart'
            }
            'scan-busy' {
                $null=Get-DisplayResult Scan
                Write-Fixture mock-rate-scan-ms 900
                $rule=@{plan=@{mode=3;times=@(420,1140);offsets=@(0,0)};rates=@(@(120000,120000),@(120000,120000))}
                $request=@{Display=@{Save=@('mock-0',$rule)}} | ConvertTo-Json -Depth 10 -Compress
                $info=[Diagnostics.ProcessStartInfo]::new($exe)
                $info.UseShellExecute=$false
                $info.CreateNoWindow=$true
                $info.ArgumentList.Add('--probe')
                $info.ArgumentList.Add($request)
                $saving=[Diagnostics.Process]::Start($info)
                try {
                    foreach ($i in 1..15) {
                        $v=Invoke-LumenArcProbe Get
                        if ($v.display.busy -or $saving.HasExited) {break}
                        Start-Sleep -Milliseconds 20
                    }
                    if (!$v.display.busy -or $v.display.monitors[0].rule.plan.mode -ne 0) {throw 'Host blocked or saved before scan'}
                    if (!$saving.WaitForExit(5000) -or $saving.ExitCode) {throw 'Missing save receipt'}
                    $v=Invoke-LumenArcProbe Get
                    if ($v.display.monitors[0].rule.plan.mode -ne 3) {throw 'Save did not finish'}
                    'PASS host answers during pending refresh verification'
                } finally {
                    $null=$saving.WaitForExit(5000)
                    $saving.Dispose()
                }
            }
            'multi' {
                $null=Get-DisplayResult Scan
                Write-Fixture mock-0 60000
                Write-Fixture mock-1 60000
                $rule=@{plan=@{mode=3; times=@(420,1140); offsets=@(0,0)};rates=@(@(120000,120000),@(120000,120000))}
                $v=Get-DisplayResult @{SaveAll=@{'mock-0'=$rule;'absent'=$rule}}
                if ($v.display.monitors[0].rule.plan.mode -ne 0) {throw 'Partial commit'}
                $v=Get-DisplayResult @{SaveAll=@{'mock-0'=$rule;'mock-1'=$rule}}
                foreach ($m in $v.display.monitors) {
                    if ($m.rule.plan.mode -ne 3 -or $m.original -ne 60000 -or $m.mhz -ne 120000){throw 'Lost baseline or second rule'}
                }
                $records=Get-Content "$d/activity.json" -Raw | ConvertFrom-Json
                if (@($records | Where-Object source -eq 'External').Count -ne 2) {throw 'Missing or duplicate external refresh history'}
                $v=Get-DisplayResult @{RestoreChecked=@('mock-0',120000,60000)}
                if ($v.display.monitors[0].mhz -ne 60000){throw 'Restore failed'}
                'PASS atomic multi-screen save and fresh baseline'
            }
            'retry-low' {
                $null=Invoke-LumenArcProbe ScanPower
                $v=Get-ReportWhen {param($r) $r.power.screens.Count -eq 2}
                $null=Invoke-LumenArcProbe @{TestLow=@('screen-in',$v.power.discovery,5)}
                $v=Get-ReportWhen {param($r) ($r.power.status[0] -join '') -match '已撤销试用'}
                Write-Fixture mock-screen-in 5
                Write-Fixture mock-brightness-keep 1
                $null=Invoke-LumenArcProbe @{TestLow=@('screen-in',$v.power.discovery,5)}
                $v=Get-ReportWhen {param($r) $r.power.verified_low.'screen-in' -contains 5}
                if ($v.power.originals[0].Count -or $v.power.brightness[0] -ne 5){throw 'Unexpected same-level change'}
                'PASS rejected level confirmed without a new backup'
            }
            'cancel' {
                $v=Get-DisplayResult Scan
                $v=Get-DisplayResult @{Apply=@('mock-0',120000,144000)}
                $m=$v.display.monitors[0]
                Test-ReviewExpectation 'cancel-original' ($null -eq $m.original) "mhz=$($m.mhz) original=$($m.original) expected=null"
                Write-Fixture mock-0 60000
                $v=Get-DisplayResult Scan
                $rule=@{plan=@{mode=1;times=@(420,1140);offsets=@(0,0)};rates=@(@(60000,60000),@(60000,60000))}
                $v=Get-DisplayResult @{Save=@('mock-0',$rule)}
                $m=$v.display.monitors[0]
                Test-ReviewExpectation 'original-after-change' ($m.original -eq 60000) "firstPlanBaseline=60000 original=$($m.original)"
                Write-Fixture mock-0 120000
                $v=Get-DisplayResult Scan
                if ($v.display.monitors[0].mhz -ne 120000) {throw 'External rate was overwritten before trial'}
                $v=Get-DisplayResult @{Apply=@('mock-0',120000,144000)}
                $m=$v.display.monitors[0]
                Test-ReviewExpectation 'cancel-with-plan' ($m.mhz -eq 120000) "before=120000 trial=144000 expected=120000 final=$($m.mhz) status=$($v.display.status)"
            }
            'supply' {
                $v=Get-DisplayResult Scan
                $rule=@{plan=@{mode=3;times=@(420,1140);offsets=@(0,0)};rates=@(@(120000,120000),@(120000,120000))}
                $v=Get-DisplayResult @{Save=@('mock-0',$rule)}
                Test-ReviewExpectation 'mode3-direct-IPC' ($v.display.monitors[0].rule.plan.mode -eq 3) "no coordinates, saved mode=$($v.display.monitors[0].rule.plan.mode) via IPC only"
            }
            'fresh' {
                $v=Get-DisplayResult Scan
                $rule=@{plan=@{mode=1;times=@(420,1140);offsets=@(0,0)};rates=@(@(120000,120000),@(120000,120000))}
                $v=Get-DisplayResult @{Save=@('mock-0',$rule)}
                # A different program changes the rate between scan and restore confirmation.
                Write-Fixture mock-0 60000
                $v=Get-DisplayResult @{RestoreChecked=@('mock-0',120000,120000)}
                $m=$v.display.monitors[0]
                $actual=Get-Content "$d/mock-0" -Raw
                Test-ReviewExpectation 'stale-restore' ($m.original -eq 120000 -and $actual -eq 60000 -and $m.rule.plan.mode -eq 1) "actual=$actual view=$($m.mhz) original=$($m.original) mode=$($m.rule.plan.mode) msg=$($v.msg)"
                $v=Get-DisplayResult @{RestoreChecked=@('mock-0',120000,120000)}
                if ($v.display.monitors[0].original -ne 120000) {throw 'Stale confirmation accepted'}
                Write-Fixture mock-0 120000
                $v=Get-DisplayResult Scan
                $v=Get-DisplayResult @{RestoreChecked=@('mock-0',120000,120000)}
                $m=$v.display.monitors[0]
                Test-ReviewExpectation 'verified-no-op' ($null -eq $m.original -and $m.rule.plan.mode -eq 0) 'matching current value clears backup'
            }
            'refresh-io' {
                $v=Get-DisplayResult Scan
                $rule=@{plan=@{mode=1;times=@(420,1140);offsets=@(0,0)};rates=@(@(120000,120000),@(120000,120000))}
                $v=Get-DisplayResult @{Save=@('mock-0',$rule)}
                if ($v.display.monitors[0].rule.plan.mode -ne 1) {throw 'Plan not saved'}
                $null=New-Item -ItemType Directory "$d/mock-fail-save-refresh"
                $v=Get-DisplayResult @{Forget='mock-0'}
                $v=Invoke-LumenArcProbe Check
                $m=$v.display.monitors[0]
                Test-ReviewExpectation 'refresh-readonly' ($v.storage_error -and $v.display.storage_error) "mode=$($m.rule.plan.mode) storage_error=$($v.storage_error) fault=[$($m.fault)] status=$($v.display.status)"
            }
            'journal' {
                $v=Invoke-LumenArcProbe @{Paint=@(0,$false)}
                Stop-LumenArcHost
                $lock=[IO.File]::Open("$d/activity.json",'Open','Read','None')
                try { Start-LumenArcHost; $v=Invoke-LumenArcProbe Get; if (!$v.activity_error){throw 'Missing lock signal'} }
                finally { $lock.Dispose() }
                $rev=$v.host_revision
                $v=Invoke-LumenArcProbe Get
                Test-ReviewExpectation 'journal-revision' (!$v.activity_error -and $v.host_revision -ne $rev) "revisionBefore=$rev revisionAfter=$($v.host_revision) errorAfter=$($v.activity_error) activityRev=$($v.activity_revision)"
            }
            'resume' {
                $cfg=$v.cfg
                $cfg.power.enabled[0]=$true
                $cfg.power.brightness=@(75,75,75,75)
                $null=Invoke-LumenArcProbe @{Save=$cfg}
                $v=Get-ReportWhen {param($r) $r.power.brightness[0] -eq 75}
                $null=Invoke-LumenArcProbe Pause
                Write-Fixture mock-screen-in 48
                $null=Invoke-LumenArcProbe ScanPower
                $v=Get-ReportWhen {param($r) $r.power.brightness[0] -eq 48}
                $null=Invoke-LumenArcProbe Resume
                $v=Get-ReportWhen {param($r) $r.power.brightness[0] -eq 75}
                Test-ReviewExpectation 'pause-resume' ($v.power.brightness[0] -eq 75) "returned=$($v.power.brightness[0])"
            }
        }
    } finally {
        try {if ($script:hostProcess) {Stop-LumenArcHost}} finally {Restore-LumenArcTestDirectory}
    }
}
