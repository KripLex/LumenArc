param([ValidateSet('smoke','ui','events','migration')][string]$Suite)
$ErrorActionPreference='Stop'
. "$PSScriptRoot/test-directory.ps1"
$exe=Join-Path (Resolve-Path "$PSScriptRoot/../..").Path 'target\release\lumenarc.exe'
$d=Join-Path (Resolve-Path "$PSScriptRoot/../..").Path ("target\$Suite-"+[guid]::NewGuid())
Set-LumenArcTestDirectory $d
# Polling can coincide with the mock driver's write. Permit the writer
# to finish and let the next poll observe any still-incomplete value.
function Read-LumenArcMockValue([string]$Path) {
 $stream=[IO.File]::Open($Path, 'Open', 'Read', 'ReadWrite')
 try {
  $reader=[IO.StreamReader]::new($stream)
  try { $reader.ReadToEnd() } finally { $reader.Dispose() }
 } finally { $stream.Dispose() }
}
function Start-LumenArcHost {
 $script:hostProcess=Start-Process $exe -ArgumentList '--background' -WindowStyle Hidden -PassThru
 Start-Sleep -Milliseconds 350
 if($hostProcess.HasExited){throw 'Test host did not start, close other sandbox runs'}
}
function Invoke-LumenArcProbe($Value){
 $request=ConvertTo-Json -InputObject $Value -Compress -Depth 10
 $proc=[Diagnostics.ProcessStartInfo]::new($exe)
 $proc.UseShellExecute=$false
 $proc.CreateNoWindow=$true
 $proc.ArgumentList.Add('--probe')
 $proc.ArgumentList.Add($request)
 $p=[Diagnostics.Process]::Start($proc)
 if(!$p.WaitForExit(5000) -or $p.ExitCode){throw "IPC failure $request"}
 Get-Content "$d/probe.json" -Raw|ConvertFrom-Json
}
function Stop-LumenArcHost {
 if(!$hostProcess.HasExited){
 Invoke-LumenArcProbe Quit|Out-Null
 if(!$hostProcess.WaitForExit(3000)){throw 'Exit timeout'}
 }
}
