# Keep private test output fingerprints outside the checkout, shared by worktrees.
# Source archives without Git metadata still support running the test scripts.
$script:LumenArcArtifactStore = $null
$artifactRoot = [IO.Path]::GetFullPath("$PSScriptRoot/../..")
if (Test-Path -LiteralPath "$artifactRoot/.git") {
    $commonDir = git -C $artifactRoot rev-parse --path-format=absolute --git-common-dir
    if ($LASTEXITCODE -or !$commonDir) { throw 'Cannot locate test artifact registry' }
    $script:LumenArcArtifactStore = Join-Path $commonDir 'lumenarc-generated'
}

function Write-LumenArcReceipt([IO.Stream]$File) {
    $store = $script:LumenArcArtifactStore
    if (!$store) { return }
    $null = [IO.Directory]::CreateDirectory($store)
    if ([IO.File]::GetAttributes($store) -band [IO.FileAttributes]::ReparsePoint) {
        throw 'Unexpected link in test artifact registry'
    }
    $bytes = [byte[]]::new($File.Length)
    $File.ReadExactly($bytes, 0, $bytes.Length)
    if (!$bytes.Length) { return }
    $digests = @([Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)))
    # Git may normalize text when the output is copied to another path.
    if ([Array]::IndexOf($bytes, [byte]0) -lt 0) {
        $text = [Text.Encoding]::Latin1.GetString($bytes)
        if ($text.Contains("`r`n")) {
            $lf = [Text.Encoding]::Latin1.GetBytes($text.Replace("`r`n", "`n"))
            $digests += [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($lf))
        }
    }
    foreach ($digest in $digests) {
        [IO.File]::Open((Join-Path $store $digest), 'OpenOrCreate', 'Write', 'ReadWrite').Dispose()
    }
}

# Keep the source handle open through publication. No write/delete sharing,
# no path re-open and no replace-existing flag on the destination.
if (-not ('LumenArc.TestPublication' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace LumenArc {
    public static class TestPublication {
        [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
        static extern SafeFileHandle CreateFileW(string path, uint access, uint share,
            IntPtr security, uint disposition, uint flags, IntPtr template);

        [DllImport("kernel32.dll", SetLastError=true)]
        static extern bool SetFileInformationByHandle(SafeFileHandle file, int kind,
            byte[] info, uint size);

        public static FileStream Open(string path) {
            // GENERIC_READ | DELETE, OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT
            var handle = CreateFileW(path, 0x80010000, 1, IntPtr.Zero, 3, 0x00200000, IntPtr.Zero);
            if (handle.IsInvalid)
                throw new IOException("Cannot lock temporary output", new Win32Exception(Marshal.GetLastWin32Error()));
            try {
                if ((File.GetAttributes(handle) & FileAttributes.ReparsePoint) != 0)
                    throw new IOException("Unexpected link at temporary output");
                return new FileStream(handle, FileAccess.Read);
            } catch { handle.Dispose(); throw; }
        }

        public static void Publish(FileStream file, string path) {
            // FILE_RENAME_INFO: flags and aligned RootDirectory are both zero.
            byte[] name = Encoding.Unicode.GetBytes(Path.GetFullPath(path));
            int lengthOffset = 2 * IntPtr.Size;
            var info = new byte[lengthOffset + 4 + name.Length + 2];
            BitConverter.GetBytes(name.Length).CopyTo(info, lengthOffset);
            name.CopyTo(info, lengthOffset + 4);
            if (!SetFileInformationByHandle(file.SafeFileHandle, 3, info, (uint)info.Length))
                throw new IOException("Cannot publish " + path, new Win32Exception(Marshal.GetLastWin32Error()));
        }
    }
}
'@
}

function Register-LumenArcTestArtifact([Parameter(Mandatory)][string]$Path) {
    $file = [IO.File]::Open($Path, 'Open', 'Read', 'Read')
    try { Write-LumenArcReceipt $file } finally { $file.Dispose() }
}

function Publish-LumenArcTestArtifact([Parameter(Mandatory)][string]$Path) {
    $file = [LumenArc.TestPublication]::Open("$Path.tmp")
    try {
        Write-LumenArcReceipt $file
        [LumenArc.TestPublication]::Publish($file, $Path)
    } finally { $file.Dispose() }
}
