#Requires -Version 7
# Run only on the extracted documentation. Never rewrite the source archive.
function Update-PortableLinks {
    param(
        [Parameter(Mandatory)][string]$Directory,
        [Parameter(Mandatory)][IO.Compression.ZipArchive]$Source,
        [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{40}$')][string]$Commit
    )
    $root=(Resolve-Path -LiteralPath $Directory).Path
    $pattern='\]\((?<link>[^)\s]+)\)|(?:src|srcset)="(?<link>[^"]+)"'
    $count=0
    foreach($doc in Get-ChildItem -LiteralPath $root -Recurse -File -Filter '*.md'){
        $text=[IO.File]::ReadAllText($doc.FullName)
        $result=[regex]::Replace($text,$pattern,[Text.RegularExpressions.MatchEvaluator]{
            param($match)
            $link=$match.Groups['link'].Value
            if($link -match '^(https?://|mailto:|#)'){return $match.Value}
            $parts=$link.Split('#',2)
            $file=[IO.Path]::GetFullPath([Uri]::UnescapeDataString($parts[0]),$doc.DirectoryName)
            $path=[IO.Path]::GetRelativePath($root,$file).Replace('\','/')
            if($path -match '^\.\.(/|$)' -or [IO.Path]::IsPathRooted($path)){
                throw "Link outside portable directory in $($doc.Name)"
            }
            if(!$Source.GetEntry($path)){throw "Missing link target in source archive: $path"}
            if([IO.File]::Exists($file)){return $match.Value}
            $escaped=($path.Split('/') | ForEach-Object {[Uri]::EscapeDataString($_)}) -join '/'
            $url="https://github.com/KripLex/LumenArc/blob/$Commit/$escaped"
            if($parts.Count -gt 1){$url+='#'+$parts[1]}
            return $match.Value.Replace($link,$url)
        })
        if($result -cne $text){
            [IO.File]::WriteAllText($doc.FullName,$result,[Text.UTF8Encoding]::new($false))
            $count++
        }
    }
    "PASS portable links checked, $count documents updated"
}