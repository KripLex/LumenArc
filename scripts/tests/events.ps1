. "$PSScriptRoot/../common/test-host.ps1" -Suite events
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class LumenArcEvents {
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern uint RegisterWindowMessage(string name);
 [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeout(IntPtr w,int msg,int wp,int lp,int flags,int timeout,out IntPtr result);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string cls,string title);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr w,int m,int key,int flags);
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr w,out int p);
}
"@
function Test-LumenArcEvent($message,$wparam) {
 $tag=([IO.File]::ReadAllText("$d/pipe-name")).Split('.')[-1]
 $window=[LumenArcEvents]::FindWindow("LumenArc.Host.$tag","LumenArc.Host.$tag")
 $owner=0
 $null=[LumenArcEvents]::GetWindowThreadProcessId($window,[ref]$owner)
 if(!$window -or $owner -ne $hostProcess.Id){throw 'Host window mismatch'}
 $target="$d/AppsUseLightTheme"
 $state="$d/state.json"
 $before=if(Test-Path $target){Get-Content $target -Raw}else{"1"}
 $want=if($before -eq '1'){'0'}else{'1'}
 [IO.File]::WriteAllText($target,$want)
 $timer=[Diagnostics.Stopwatch]::StartNew()
 [IntPtr]$res=0
 if([LumenArcEvents]::SendMessageTimeout($window,$message,$wparam,0,2,1000,[ref]$res) -eq 0){throw 'Event dispatch'}
 do {
   Start-Sleep -Milliseconds 10
   $v=Get-Content $state -Raw|ConvertFrom-Json
   if($timer.ElapsedMilliseconds -gt 5000){throw "Message $message timeout"}
 } while(!$v.holds[0] -or [int]$v.last[0] -ne [int]$want)
 "Message $message observed after $($timer.ElapsedMilliseconds) ms"
 Invoke-LumenArcProbe Resume|Out-Null
}
Start-LumenArcHost
try {
 $v=Invoke-LumenArcProbe Get
 $v.cfg.plans[0].mode=1
 $v=Invoke-LumenArcProbe @{Save=$v.cfg}
 Test-LumenArcEvent 536 18
 Test-LumenArcEvent 30 0
 Test-LumenArcEvent 26 0
 Test-LumenArcEvent 794 0
 # Re-register the notification icon on the isolated window only.
 $taskbarMessage=[LumenArcEvents]::RegisterWindowMessage('TaskbarCreated')
 if(!$taskbarMessage){throw 'No shell notification ID'}
 Test-LumenArcEvent $taskbarMessage 0
 if(!(Invoke-LumenArcProbe Check).tray){throw 'Tray registration failed'}
 "PASS simulated shell refresh"
 Stop-LumenArcHost
 $state=Get-Content "$d/state.json" -Raw|ConvertFrom-Json
 $state.geo=$true
 $state.attempt=[DateTimeOffset]::UtcNow.AddHours(-25).ToUnixTimeSeconds()
 [IO.File]::WriteAllText("$d/state.json",($state|ConvertTo-Json -Depth 10))
 [IO.File]::WriteAllText("$d/mock-position",'[40.71,-74.00]')
 Start-LumenArcHost
 $v=Invoke-LumenArcProbe Get
 if($v.state.cache[0][1] -ne -74){throw '24-hour refresh'}
 "PASS simulated 24-hour refresh"
 # Exercise the wire format directly, with no probe processes.
 $name=[IO.File]::ReadAllText("$d/pipe-name")
 $hostProcess.Refresh()
 $handles=$hostProcess.HandleCount
 $timer=[Diagnostics.Stopwatch]::StartNew()
 foreach($i in 1..500) {
   $client=[IO.Pipes.NamedPipeClientStream]::new('.',$name,[IO.Pipes.PipeDirection]::InOut,[IO.Pipes.PipeOptions]::Asynchronous)
   try {
    $client.Connect(2000)
    $client.Write([byte[]](5,0,0,0,34,71,101,116,34),0,9)
    $timeout=[Threading.CancellationTokenSource]::new(3000)
    $buf=[byte[]]::new(4)
    $client.ReadExactlyAsync($buf,0,4,$timeout.Token).AsTask().GetAwaiter().GetResult()|Out-Null
    $n=[BitConverter]::ToUInt32($buf)
    if(!$n -or $n -gt 65532){throw 'Bad frame'}
    $buf=[byte[]]::new($n)
    $client.ReadExactlyAsync($buf,0,$n,$timeout.Token).AsTask().GetAwaiter().GetResult()|Out-Null
    if(([Text.Encoding]::UTF8.GetString($buf)|ConvertFrom-Json).cfg.plans[0].mode -ne 1){throw "Bad response $i"}
    $timeout.Dispose()
   }finally{$client.Dispose()}
 }
 $timer.Stop()
 Start-Sleep -Milliseconds 300
 $hostProcess.Refresh()
 "PASS 500 IPC requests in $($timer.ElapsedMilliseconds)ms. Handles $handles -> $($hostProcess.HandleCount)"
 if($hostProcess.HandleCount -gt ($handles+8)){throw 'Excess handles'}
 "PASS $d"
}finally{try{Stop-LumenArcHost}finally{Restore-LumenArcTestDirectory}}
