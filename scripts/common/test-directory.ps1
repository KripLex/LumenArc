# Dot-source once per test suite. Both executables must inherit the same
# file-backed directory, including when a test compares a Solume release.
$priorLumenArcDir = $env:LUMENARC_TEST_DIR
$priorSolumeDir = $env:SOLUME_TEST_DIR
function Set-LumenArcTestDirectory([Parameter(Mandatory)][string]$Path) {
    $env:LUMENARC_TEST_DIR = $Path
    $env:SOLUME_TEST_DIR = $Path
}
function Restore-LumenArcTestDirectory {
    $env:LUMENARC_TEST_DIR = $priorLumenArcDir
    $env:SOLUME_TEST_DIR = $priorSolumeDir
}
