# Publicar una versión de Liv

Liv se reparte con un instalador propio, `Liv-Setup.exe`, que también es el iniciador y el actualizador. No hace falta una firma digital de pago: cada versión se firma con una clave RSA de 3072 bits y el instalador sólo lleva la parte pública (`actualizar/public.b64`).

## Cómo funciona

- Se instala por usuario en `%LOCALAPPDATA%\Programs\Liv`, con una carpeta por versión.
- Al abrir Liv, una vez al día como máximo, el iniciador pide `Liv.channel` a la última entrega de GitHub. Es un anuncio firmado con la versión, la huella del paquete y la huella de FFmpeg.
- Rechaza firmas ajenas, paquetes o motores alterados, retrocesos y redirecciones fuera de GitHub. Prepara la versión nueva aparte y la activa en el siguiente inicio.
- Conserva la versión activa y la anterior. Las demás se borran cuando no están abiertas.
- FFmpeg se descarga de su proveedor con la huella fijada en `actualizar/motor.json`. Liv no lo redistribuye.

## Antes de publicar

Hace falta PowerShell 7, Rust con `x86_64-pc-windows-gnu`, w64devkit, Python 3.12 y la clave de firma en la cuenta de Windows de quien publica.

1. Sube la versión en `Cargo.toml` y `Cargo.lock`. Cada entrega necesita un número mayor que el anterior.
2. Define `FFMPEG_DIR` con el motor de `actualizar/motor.json` descomprimido. Ejecuta `compilar.ps1` y `compilar.ps1 test`.
3. En un entorno virtual limpio instala `requirements-build.txt` y genera el auxiliar:

   ```powershell
   python -m PyInstaller --noconfirm --clean --onedir --console --noupx --icon assets/icono.ico LivTools.py
   ```

4. Reúne la carga, ensáyala con una clave de prueba y firma la entrega:

   ```powershell
   distribucion/actualizar/Preparar-Carga.ps1 -Ejecutable <liv.exe> -Auxiliar <dist/LivTools> -Destino <carga>
   distribucion/actualizar/Probar.ps1 -Carga <carga> -Motor <zip de FFmpeg> -Salida <carpeta nueva>
   distribucion/actualizar/Empaquetar.ps1 -Carga <carga> -Salida <carpeta nueva>
   ```

5. Crea la entrega con la etiqueta `v` más el número y estos tres archivos, sin cambiarles el nombre: `Liv-Setup.exe`, `Liv-win-x64.zip` y `Liv.channel`. Déjala en borrador hasta que estén los tres y publícala como la más reciente. Una entrega posterior sin `Liv.channel` detiene las actualizaciones.

## Cambiar de FFmpeg

Usa una compilación de fin de mes: el proveedor guarda las mensuales dos años y las diarias sólo dos semanas. Actualiza a la vez `actualizar/motor.json` y `Origen.txt`, y revisa los avisos.

## La clave

`Liv.GitHub.Updates.v2` está en el almacén de claves de Windows y no se puede exportar desde ahí. Se crea con `actualizar/Clave.ps1 -Crear`, que deja una copia cifrada con contraseña en un zip; `Clave.ps1 -Restaurar` la repone en otro equipo. Guarda la contraseña lejos del zip. Sin la clave ni la copia hay que crear otra, cambiar `public.b64` y pedir a cada persona que baje el instalador nuevo una vez: el canal no acepta la clave nueva por sí solo, pero el instalador sí repone la instalación. Así ocurrió en la 0.3.8, que dejó atrás la clave `v1`.

El iniciador no se actualiza solo. Si cambia `LivChannel.cs`, la corrección llega al ejecutar el instalador nuevo.
