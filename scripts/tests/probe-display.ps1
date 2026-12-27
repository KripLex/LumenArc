#Requires -Version 7.4
# Review probes, Windows only. Build the debug binary first and supply Python 3.
param([Parameter(Mandatory)][string]$Python,[string]$Project="$PSScriptRoot/../..")
$ErrorActionPreference='Stop'
$project=(Resolve-Path -LiteralPath $Project).Path
$Python=(Resolve-Path -LiteralPath $Python).Path
$binary=(Resolve-Path "$project/target/debug/lumenarc.exe").Path
$base=(New-Item -ItemType Directory -Path "$project/target/cases-$([guid]::NewGuid())").FullName
"Isolated fixtures: $base"
function Wait-ReviewState([scriptblock]$Condition) {
    for($n=0;$n -lt 90;$n++) {
        Start-Sleep -Milliseconds 110
        $view=Invoke-LumenArcProbe Get
        $card=$view.adapters.cards[2]
        if(& $Condition $view $card){return $view}
    }
    throw "Timed out waiting for $Condition"
}
function Invoke-ReviewAction($Action) {
    $result=Invoke-LumenArcProbe @{Adapter=@($fingerprint,$Action)}
    if($result.msg -match '无效|不可|失败|异常|请先|等待|变化|拒绝|不支持|只读'){throw $result.msg}
    $result
}
function Enable-ReviewRule([int]$Hz) {
    $rule=@{plan=@{mode=1;times=@(420,1140);offsets=@(0,0)};hz=@($Hz,$Hz)}
    $null=Invoke-ReviewAction @{Control=@{Plan=@(0,$rule)}}
    $null=Invoke-ReviewAction @{Control=@{Enable=1}}
}
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class LumenArcEvents {
 [DllImport("user32.dll")] public static extern IntPtr GetWindowLongPtrW(IntPtr h,int index);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern uint RegisterWindowMessage(string name);
 [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeout(IntPtr w,int msg,int wp,int lp,int flags,int timeout,out IntPtr result);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string cls,string title);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr w,int m,int key,int flags);
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr w,out int p);
}
"@
function Get-IsolatedHostWindow {
 $tag=([IO.File]::ReadAllText("$d/pipe-name")).Split('.')[-1]
 $window=[LumenArcEvents]::FindWindow("LumenArc.Host.$tag","LumenArc.Host.$tag")
 $owner=0
 $null=[LumenArcEvents]::GetWindowThreadProcessId($window,[ref]$owner)
 if(!$tag.StartsWith('test-') -or !$window -or $owner -ne $hostProcess.Id){throw 'Host window mismatch'}
 return $window
}
function Send-DisplayNotification([int[]]$Messages=@(536,126)) {
 $window=Get-IsolatedHostWindow
 [IntPtr]$result=0
 foreach($msg in $Messages){
   if(![LumenArcEvents]::SendMessageTimeout($window,$msg,0,0,2,1000,[ref]$result)){throw 'Power/display notification failed'}
 }
}

foreach($scenario in 'defer') {
    . "$project/scripts/common/test-host.ps1" -Suite events
    $exe=$binary
    $d=(New-Item -ItemType Directory -Path "$base/$scenario").FullName
    Set-LumenArcTestDirectory $d
    $script:hostProcess=$null
    try {
        if (!$d.StartsWith("$base\") -or $env:LUMENARC_TEST_DIR -ne $d -or $env:SOLUME_TEST_DIR -ne $d){throw 'Isolation failed'}
        [IO.File]::WriteAllText("$d/mock-ac","1")
        $null=New-Item -ItemType Directory "$d/devices"
        Copy-Item -LiteralPath "$project/docs/adapters/v2-demo" -Destination "$d/devices" -Recurse
        $demo="$d/devices/v2-demo"
        (Get-Content "$demo/device.toml" -Raw).Replace('C:\Python312\python.exe',$Python) | Set-Content "$demo/device.toml"
        if($scenario -eq 'defer') {
            $insert=@'
        with open("attempts.txt", "a") as out:
            print(request["to"], file=out)
        return {"success":False,"deferred":True}
'@
            (Get-Content "$demo/adapter.py" -Raw).Replace('        rate = request["to"]',$insert) | Set-Content "$demo/adapter.py"
        }
        Start-LumenArcHost
        $view=Wait-ReviewState {param($v,$c) $c.manifest.device.id -eq 'demo.dual' -and !$c.trusted}
        $fingerprint=$view.adapters.cards[2].hash
        $null=Invoke-ReviewAction Run
        $null=Wait-ReviewState {param($v,$c) !$c.pending -and $c.status.connected}
        $null=Invoke-ReviewAction AllowWrite
        $ready=Wait-ReviewState {param($v,$c) !$c.pending -and $c.write -and $c.status.connected}
        $session=$ready.peripherals[2].readings[0].session
        switch($scenario) {
            'defer' {
                Enable-ReviewRule 2000
                $null=Wait-ReviewState {param($v,$c) !$c.pending -and $c.error -and (Test-Path "$demo/attempts.txt")}
                $deadline=(Get-Item "$demo/attempts.txt").LastWriteTimeUtc.AddSeconds(5)
                $timer=[Diagnostics.Stopwatch]::StartNew()
                # Only a completed inventory scan can discover this new file adapter.
                Copy-Item -LiteralPath "$project/docs/adapters/v2-file" -Destination "$d/devices" -Recurse
                foreach($i in 1..4){
                    Start-Sleep -Milliseconds 360
                    Send-DisplayNotification @(126)
                }
                # Deferral hides status until a successful read. Check the original
                # session after discovery while its write is still deferred.
                $null=Wait-ReviewState {param($v,$c)
                    if([datetime]::UtcNow -ge $deadline){throw 'No completed rescan before the retry deadline'}
                    if(@(Get-Content "$demo/attempts.txt").Count -ne 1){throw 'R3 retry during rescan'}
                    $v.adapters.cards.manifest.device.id -contains 'demo.headset' -and
                        $v.peripherals[2].readings[0].session -eq $session -and
                        $c.hash -eq $fingerprint -and !$c.pending -and $c.write -and $c.enabled -and
                        $c.status.connected -and $c.status.polling_rate -eq 1000
                }
                $elapsed=$timer.ElapsedMilliseconds
                $null=Invoke-LumenArcProbe Pause
                if(@(Get-Content "$demo/attempts.txt").Count -ne 1){throw 'R3 retry on rescan'}
                "PASS WM_DISPLAYCHANGE rescan completed, commands=1 elapsed_ms=$elapsed interval=5s"
            }
        }
    } catch {
        throw "CHECK FAILED $scenario $($_.Exception.Message) $($_.ScriptStackTrace)"
    } finally {
        try {if($hostProcess){Stop-LumenArcHost}} finally {Restore-LumenArcTestDirectory}
    }
}
