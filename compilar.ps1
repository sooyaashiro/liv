# Compila Liv en modo final. Requisitos: Rust (x86_64-pc-windows-gnu) y w64devkit en el PATH.
# uso: .\compilar.ps1            compilar
#      .\compilar.ps1 test       pasar las pruebas
$aqui = $PSScriptRoot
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
Push-Location $aqui
try {
    if ($args[0] -eq 'test') { cargo test --release --locked } else { cargo build --release --locked }
} finally { Pop-Location }
exit $LASTEXITCODE
