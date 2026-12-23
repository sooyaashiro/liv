#Requires -Version 7
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Carga,
    [Parameter(Mandatory)][string]$Salida,
    [switch]$Prueba
)
$ErrorActionPreference='Stop'
$source=(Resolve-Path -LiteralPath $Carga).Path
$entry=Get-Item -LiteralPath "$source/liv.exe"
$ver=$entry.VersionInfo.FileVersion
if($ver -notmatch '^\d+\.\d+\.\d+$'){throw 'Versión incorrecta'}
$dist=(New-Item -ItemType Directory -Path $Salida).FullName
$channel=Join-Path $dist 'Liv.channel'
$payload=Join-Path $dist 'Liv-win-x64.zip'
$compiler="$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
$public=Join-Path $PSScriptRoot 'public.b64'
$engine=Get-Content "$PSScriptRoot/motor.json" -Raw|ConvertFrom-Json
if($engine.sha256 -cnotmatch '^[0-9a-f]{64}$' -or $engine.path -cnotmatch '^autobuild-[0-9-]+/ffmpeg-[a-zA-Z0-9.\-]+-win64-gpl-shared-[0-9.]+\.zip$'){throw 'Motor sin fijar'}
$origin=Get-Content "$PSScriptRoot/../Origen.txt" -Raw
if(!$origin.Contains($engine.path) -or !$origin.Contains($engine.sha256)){throw 'Origen.txt no describe el motor de motor.json'}
$allowed='liv.exe','LivTools.py','Guia-Liv.md','LEEME.txt','LICENCIAS.md','Avisos','Herramientas'
foreach($n in $allowed){if(!(Test-Path -LiteralPath "$source/$n")){throw "Falta $n"}}
foreach($item in Get-ChildItem -LiteralPath $source -Force){
 if($item.Name -notin $allowed){throw "Elemento no permitido en el paquete: $($item.Name)"}
}
foreach($item in Get-ChildItem -LiteralPath $source -Recurse -Force){
 if(($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $item.Name -match '^(\.git|\.env|ajustes\.json|indice\.bin|registro\.txt|ffmpeg\.exe|av(codec|format|util|device|filter)-.+\.dll|sw(scale|resample)-.+\.dll)$|\.(pfx|p12|pem|key|kdbx)$'){throw "Contenido no publicable: $($item.Name)"}
}
[IO.Compression.ZipFile]::CreateFromDirectory($source,$payload,[IO.Compression.CompressionLevel]::Optimal,$false)
$hash=(Get-FileHash $payload).Hash.ToLowerInvariant()
$body=[Text.Encoding]::ASCII.GetBytes((@('sooyaashiro/liv:stable:windows-x64:1',$ver,$hash,$engine.path,$engine.sha256) -join [char]10))
if($Prueba){
    $rsa=[Security.Cryptography.RSACng]::new(3072)
    $public="$dist\test-public.b64"
    [IO.File]::WriteAllText($public,[Convert]::ToBase64String($rsa.ExportParameters($false).Modulus))
}else{
    $key=[Security.Cryptography.CngKey]::Open('Liv.GitHub.Updates.v2')
    $rsa=[Security.Cryptography.RSACng]::new($key)
}
try{
    if($rsa.KeySize -ne 3072 -or [Convert]::ToBase64String($rsa.ExportParameters($false).Modulus) -cne [IO.File]::ReadAllText($public)){throw 'La clave no es la del canal'}
    $alg=[Security.Cryptography.HashAlgorithmName]::SHA256
    $pad=[Security.Cryptography.RSASignaturePadding]::Pkcs1
    $sig=$rsa.SignData($body,$alg,$pad)
    if(!$rsa.VerifyData($body,$sig,$alg,$pad)){throw 'Firma inválida'}
    [IO.File]::WriteAllText($channel,([Convert]::ToBase64String($body)+'.'+[Convert]::ToBase64String($sig)),[Text.Encoding]::ASCII)
    if($Prueba){
        $old=[Text.Encoding]::ASCII.GetBytes((@('sooyaashiro/liv:stable:windows-x64:1','0.3.2',$hash,$engine.path,$engine.sha256) -join [char]10))
        $testSig=$rsa.SignData($old,$alg,$pad)
        [IO.File]::WriteAllText("$dist/old.test",([Convert]::ToBase64String($old)+'.'+[Convert]::ToBase64String($testSig)),[Text.Encoding]::ASCII)
    }
}finally{$rsa.Dispose();if($key){$key.Dispose()}}
$icon=(Resolve-Path "$PSScriptRoot/../../assets/icono.ico").Path
$cs="$PSScriptRoot\LivChannel.cs"
$opts=@('/nologo','/optimize+','/platform:x64','/codepage:65001','/r:System.IO.Compression.dll','/r:System.Windows.Forms.dll','/r:System.Drawing.dll','/r:Microsoft.CSharp.dll',"/win32icon:$icon","/resource:$public,key","/resource:$channel,baseline","/resource:$payload,payload")
if($Prueba){$opts+='/define:TEST','/target:exe',"/out:$dist\Test.exe"}
else{$opts+='/target:winexe',"/out:$dist\Liv-Setup.exe"}
& $compiler @opts $cs
if($LASTEXITCODE -ne 0){throw 'Error al compilar el iniciador'}
Get-ChildItem $dist -File|Get-FileHash|Format-Table Hash,Path
