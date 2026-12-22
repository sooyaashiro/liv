# Compila Liv en modo final. Requisitos: Rust (x86_64-pc-windows-gnu) y w64devkit en el PATH.
# FFMPEG_DIR: carpeta de FFmpeg 8 "gpl-shared" para desarrollo (con bin, include y lib).
# uso: .\compilar.ps1            compilar
#      .\compilar.ps1 test       pasar las pruebas
$aqui = $PSScriptRoot
if (-not $env:FFMPEG_DIR -or -not (Test-Path "$env:FFMPEG_DIR\include\libavcodec")) {
    Write-Error 'Falta FFMPEG_DIR: la carpeta de FFmpeg 8 con bin, include y lib'; exit 1
}
# gcc-shim: w64devkit ya trae gcc_eh dentro de libgcc y Rust la pide aparte.
# remap-path-prefix: que el ejecutable no lleve dentro las rutas de tu equipo.
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$salida = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $aqui 'target' }
$env:CARGO_ENCODED_RUSTFLAGS = @(
    '-L', "native=$aqui\gcc-shim",
    "--remap-path-prefix=$cargo=cargo",
    "--remap-path-prefix=$aqui=liv",
    "--remap-path-prefix=$salida=target"
) -join [char]0x1f
# lo que debe acompañar al ejecutable (y a las pruebas)
$dll = 'avcodec-62', 'avformat-62', 'avutil-60', 'swresample-6', 'swscale-9' | ForEach-Object { "$env:FFMPEG_DIR\bin\$_.dll" }
foreach ($d in "$salida\release", "$salida\release\deps") {
    New-Item -ItemType Directory -Force $d | Out-Null
    Copy-Item $dll $d
}
Copy-Item "$aqui\LivTools.py" "$salida\release"
Push-Location $aqui
try {
    if ($args[0] -eq 'test') { cargo test --release --locked } else { cargo build --release --locked }
} finally { Pop-Location }
exit $LASTEXITCODE
