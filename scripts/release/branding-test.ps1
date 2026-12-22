# Validate the embedded Windows resources without starting the application.
param([string]$Exe=([IO.Path]::GetFullPath("$PSScriptRoot/../../target/release/lumenarc.exe")),[string]$Icon)
$ErrorActionPreference='Stop'
$file=Get-Item -LiteralPath $Exe
$v=$file.VersionInfo
if($v.ProductName -cne '晨昏线 · LumenArc' -or $v.FileDescription -cne $v.ProductName -or
   $v.OriginalFilename -cne 'LumenArc.exe' -or $v.InternalName -cne 'LumenArc' -or
   $v.ProductVersion -ne '0.10.1'){throw 'Inconsistent Windows version metadata'}
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class LumenArcResources {
 [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)] public static extern IntPtr LoadLibraryEx(string file,IntPtr reserved,uint flags);
 [DllImport("kernel32.dll")] public static extern bool FreeLibrary(IntPtr file);
 [DllImport("kernel32.dll",CharSet=CharSet.Unicode)] static extern IntPtr FindResource(IntPtr file,IntPtr name,IntPtr type);
 [DllImport("kernel32.dll")] static extern uint SizeofResource(IntPtr file,IntPtr info);
 [DllImport("kernel32.dll")] static extern IntPtr LoadResource(IntPtr file,IntPtr info);
 [DllImport("kernel32.dll")] static extern IntPtr LockResource(IntPtr resource);
 public static byte[] Read(IntPtr file,int id,int type){
   var info=FindResource(file,(IntPtr)id,(IntPtr)type);
   if(info==IntPtr.Zero)throw new Exception("Missing resource "+id);
   int size=checked((int)SizeofResource(file,info));
   var address=LockResource(LoadResource(file,info));
   if(size<6 || address==IntPtr.Zero)throw new Exception("Invalid resource");
   var bytes=new byte[size];
   Marshal.Copy(address,bytes,0,size);return bytes;
 }
}
"@
$module=[LumenArcResources]::LoadLibraryEx($file.FullName,[IntPtr]::Zero,2)
if(!$module){throw 'Cannot read EXE as data'}
try {
  $group=[LumenArcResources]::Read($module,1,14)
  $sizes=@(16,20,24,28,32,40,48,64,96,128,256)
  if([BitConverter]::ToUInt16($group,4) -ne $sizes.Count){throw 'Wrong frame count'}
  if($Icon){$ico=[IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $Icon).Path)}
  for($i=0;$i -lt $sizes.Count;$i++){
    $offset=6+14*$i
    $size=$sizes[$i]
    if($group[$offset] -ne $size%256 -or $group[$offset+1] -ne $size%256){throw 'Unexpected icon dimensions'}
    $id=[BitConverter]::ToUInt16($group,$offset+12)
    $frame=[LumenArcResources]::Read($module,$id,3)
    if($frame.Length -ne [BitConverter]::ToUInt32($group,$offset+8)){throw 'Wrong payload size'}
    if($size -le 64){
      if([BitConverter]::ToUInt32($frame,4) -ne $size -or [BitConverter]::ToUInt32($frame,8) -ne 2*$size -or [BitConverter]::ToUInt16($frame,14) -ne 32){throw 'Wrong DIB format'}
      $gold=$blue=$transparent=0
      for($n=40;$n -lt 40+4*$size*$size;$n+=4){
        if($frame[$n+3] -eq 0){$transparent++}
        elseif($frame[$n] -gt $frame[$n+2]+50){$blue++}
        elseif($frame[$n+2] -gt $frame[$n]+50){$gold++}
      }
      if(!$transparent -or !$gold -or !$blue){throw "Missing alpha or day/night colors at $size px"}
    }elseif([BitConverter]::ToString($frame,0,8) -ne '89-50-4E-47-0D-0A-1A-0A'){throw 'Expected PNG'}
    if($Icon){
      $entry=6+16*$i
      $start=[BitConverter]::ToInt32($ico,$entry+12)
      $len=[BitConverter]::ToInt32($ico,$entry+8)
      if([Convert]::ToBase64String($ico,$start,$len) -cne [Convert]::ToBase64String($frame)){throw "ICO mismatch at $size px"}
    }
  }
  "PASS $($v.FileDescription) $($v.ProductVersion), all $($sizes.Count) Windows icon sizes ($sizes)"
}finally{$null=[LumenArcResources]::FreeLibrary($module)}
