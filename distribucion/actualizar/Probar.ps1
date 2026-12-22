#Requires -Version 7
param([Parameter(Mandatory)][string]$Carga,[Parameter(Mandatory)][string]$Motor,[Parameter(Mandatory)][string]$Salida)
$ErrorActionPreference='Stop'
$ff=(Resolve-Path -LiteralPath $Motor).Path
if((Get-FileHash $ff).Hash -ne (Get-Content "$PSScriptRoot/motor.json" -Raw|ConvertFrom-Json).sha256){throw 'Motor de prueba incorrecto'}
& "$PSScriptRoot/Empaquetar.ps1" -Carga $Carga -Salida $Salida -Prueba
$test=(Resolve-Path -LiteralPath $Salida).Path
$root=(New-Item -ItemType Directory "$test/instalacion").FullName
$zip="$test/Liv-win-x64.zip"
$channel="$test/Liv.channel"
$fake="$test/corrupto.test"
$bad=[IO.File]::ReadAllBytes($channel)
$bad[4]=if($bad[4] -eq 65){66}else{65}
[IO.File]::WriteAllBytes($fake,$bad)
Copy-Item "$test/old.test" "$root/active"
$original=(Get-FileHash "$root/active").Hash
function Assert-Rejected([string]$name,[string]$manifest,[string]$payload,[string]$engine){
    & "$test/Test.exe" $root stage $manifest $payload $engine 2> "$test/$name.log"
    if(!$LASTEXITCODE -or (Get-FileHash "$root/active").Hash -ne $original){throw "No se rechazó $name"}
    Write-Output "OK bloqueo $name"
}
Assert-Rejected 'firma' $fake $zip $ff
Assert-Rejected 'paquete' $channel $fake $ff
Assert-Rejected 'motor' $channel $zip $fake
& "$test/Test.exe" $root stage $channel $zip $ff
if($LASTEXITCODE){throw 'No se pudo actualizar'}
if((Get-FileHash "$root/previous").Hash -ne $original){throw 'No se conservó la versión anterior'}
$original=(Get-FileHash "$root/active").Hash
if($original -ne (Get-FileHash $channel).Hash){throw 'No se activó el nuevo anuncio'}
Assert-Rejected 'retroceso' "$test/old.test" $zip $ff
Assert-Rejected 'repeticion' $channel $zip $ff
$ver=(Get-Item "$Carga/liv.exe").VersionInfo.FileVersion
if((Get-FileHash "$root/versions/$ver/liv.exe").Hash -ne (Get-FileHash "$Carga/liv.exe").Hash){throw 'Diferencia entre ejecutables'}
Write-Output "OK activación de $ver sobre anuncio de ensayo 0.3.2. Clave de prueba independiente."

# Consulta completa al canal, con limpieza: sobra 0.3.1, se conservan la activa y la anterior.
$root2=(New-Item -ItemType Directory "$test/canal").FullName
Copy-Item "$test/old.test" "$root2/active"
Copy-Item $channel "$root2/test.feed"
Copy-Item $ff "$root2/motor-$((Get-FileHash $ff).Hash.ToLowerInvariant()).zip"
$viejo="$root2/motor-$('0'*64).zip"; Set-Content $viejo x
foreach($v in '0.3.0','0.3.1','0.3.2'){New-Item -ItemType Directory "$root2/versions/$v"|Out-Null}
New-Item -ItemType Directory "$root2/.new-$('a'*32)","$root2/versions/ajena"|Out-Null
# 0.3.0 está abierta: debe quedar intacta
Copy-Item "$env:WINDIR/System32/PING.EXE" "$root2/versions/0.3.0/abierto.exe"
$run=Start-Process "$root2/versions/0.3.0/abierto.exe" '-n 60 127.0.0.1' -WindowStyle Hidden -PassThru
try{
    & "$test/Test.exe" $root2 check
    if($LASTEXITCODE){throw 'Falló la consulta al canal'}
    if((Get-FileHash "$root2/active").Hash -ne (Get-FileHash $channel).Hash){throw 'El canal no activó la versión nueva'}
    $left=(Get-ChildItem "$root2/versions" -Name|Sort-Object) -join ' '
    if($left -ne "0.3.0 0.3.2 $ver ajena"){throw "Limpieza incorrecta: $left"}
    if(!(Test-Path "$root2/versions/0.3.0/abierto.exe")){throw 'Se tocó una versión abierta'}
    if((Test-Path $viejo) -or (Get-ChildItem $root2 -Force -Filter '.new-*')){throw 'Quedaron restos'}
}finally{Stop-Process -Id $run.Id -ErrorAction SilentlyContinue}
Write-Output 'OK consulta, activación y limpieza'

# Instalación dañada y cambio de clave: el canal los rechaza y el instalador los repone.
Remove-Item -LiteralPath "$root2/versions/$ver/avcodec-62.dll"
& "$test/Test.exe" $root2 install 2> "$test/canal-danado.log"
if(!$LASTEXITCODE){throw 'El canal repitió una versión'}
& "$test/Test.exe" $root2 setup
if($LASTEXITCODE -or !(Test-Path "$root2/versions/$ver/avcodec-62.dll")){throw 'El instalador no reparó'}
Copy-Item $fake "$root2/active" -Force
& "$test/Test.exe" $root2 check 2> "$test/clave-ajena.log"
Remove-Item "$root2/checked" -ErrorAction SilentlyContinue
& "$test/Test.exe" $root2 check 2> "$test/clave-ajena.log"
if(!$LASTEXITCODE){throw 'El canal aceptó un estado con otra firma'}
& "$test/Test.exe" $root2 setup
if($LASTEXITCODE -or (Get-FileHash "$root2/active").Hash -ne (Get-FileHash $channel).Hash){throw 'El instalador no recuperó el canal'}
Write-Output 'OK reparación y cambio de clave sólo desde el instalador'

# La ventana del instalador, de principio a fin y sin accesos directos.
$root3=(New-Item -ItemType Directory "$test/ventana").FullName
Copy-Item $ff "$root3/motor-$((Get-FileHash $ff).Hash.ToLowerInvariant()).zip"
& "$test/Test.exe" $root3 window
if($LASTEXITCODE -or !(Test-Path "$root3/automatic") -or !(Test-Path "$root3/versions/$ver/liv.exe")){throw 'La ventana del instalador no completó la instalación'}
Write-Output 'OK ventana del instalador'
