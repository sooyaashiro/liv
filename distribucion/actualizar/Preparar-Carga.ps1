#Requires -Version 7
param([Parameter(Mandatory)][string]$Ejecutable,[Parameter(Mandatory)][string]$Auxiliar,[Parameter(Mandatory)][string]$Destino)
$ErrorActionPreference='Stop'
$repo=(Resolve-Path "$PSScriptRoot/../..").Path
$dist=(Resolve-Path "$repo/distribucion").Path
$exe=(Get-Item -LiteralPath $Ejecutable)
$src=(Resolve-Path -LiteralPath $Auxiliar).Path
if(!(Test-Path "$src/LivTools.exe") -or !(Test-Path "$src/_internal/python312.dll")){throw 'Faltan los binarios del auxiliar'}
if((Get-Item "$src/_internal/python312.dll").VersionInfo.FileVersion -ne '3.12.10'){throw 'Revisar los avisos para la nueva versión de Python'}
$version=(Select-String -Path "$repo/Cargo.toml" -Pattern '^version = "([^"]+)"'|Select-Object -First 1).Matches[0].Groups[1].Value
if($exe.VersionInfo.FileVersion -ne $version){throw 'El ejecutable y Cargo.toml no coinciden'}
$target=(New-Item -ItemType Directory -Path $Destino).FullName
Copy-Item -LiteralPath $exe.FullName -Destination "$target/liv.exe"
Copy-Item -LiteralPath "$repo/LivTools.py","$repo/Guia-Liv.md" -Destination $target
Copy-Item -LiteralPath "$dist/LEEME-usuario.txt" -Destination "$target/LEEME.txt"
Copy-Item -LiteralPath "$dist/avisos" -Destination "$target/Avisos" -Recurse
Copy-Item -LiteralPath "$dist/Origen.txt" -Destination "$target/Avisos"
(Get-Content "$dist/LICENCIAS.md" -Raw).Replace('avisos/','Avisos/').Replace('../LICENSE','Avisos/Liv-MIT.txt').Replace('](Origen.txt)','](Avisos/Origen.txt)') | Set-Content "$target/LICENCIAS.md" -Encoding utf8NoBOM
$helper=(New-Item -Type Directory "$target/Herramientas").FullName
foreach($item in Get-ChildItem -LiteralPath $src -Recurse -File){
    # Windows 10 y 11 proporcionan la UCRT. No copiar DLL del sistema operativo.
    if($item.Name -like 'api-ms-win-*.dll' -or $item.Name -eq 'ucrtbase.dll'){continue}
    $relative=[IO.Path]::GetRelativePath($src,$item.FullName)
    $out=Join-Path $helper $relative
    [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($out))|Out-Null
    Copy-Item -LiteralPath $item.FullName -Destination $out
}
Write-Output $target
