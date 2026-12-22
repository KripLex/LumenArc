#Requires -Version 7.4
# The delay is injected only by a sandboxed debug host. No source rewriting.
param([Parameter(Mandatory)][string]$Project,[Parameter(Mandatory)][string]$Destination,[Parameter(Mandatory)][string]$TestRoot)
$ErrorActionPreference='Stop'
if($env:LUMENARC_TEST_DIR -ne $TestRoot -or !$TestRoot.StartsWith("$Project\target\handoff-") -or
    $Destination -ne "$TestRoot\app\LumenArc.exe"){throw 'Expected isolated updater fixture'}
Copy-Item "$Project/target/debug/lumenarc.exe" $Destination
[IO.File]::WriteAllText("$TestRoot/mock-delay-exit","1")
