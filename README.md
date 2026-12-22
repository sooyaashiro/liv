<p align="center"><img src="assets/icono.png" width="128" alt="Icono de Liv: una flor de loto de cristal lavanda"></p>
<h1 align="center">Liv</h1>
<p align="center">Galería, reproductor y editor de fotos para Windows. Rápida, en Rust, con acento lavanda.</p>

![La galería en modo claro](capturas/claro.jpg)

| Modo oscuro | Editor |
| --- | --- |
| ![La galería en modo oscuro](capturas/oscuro.jpg) | ![El editor, dibujando sobre una foto](capturas/editor.jpg) |

*Las imágenes de las capturas son dibujos generados para las pruebas.*

## Qué hace

- **Galería de toda la PC.** Explora los discos, guarda un índice y la siguiente vez abre al instante. Muro de fotos, momentos por mes, álbumes automáticos y carpetas; ordenar, agrupar y buscar («marzo 2024»).
- **Motor de video propio** (FFmpeg lee y decodifica en la gráfica, Direct3D 11 pinta y WASAPI suena): casi cualquier formato, HDR, subtítulos SRT, VTT, ASS y de Blu-ray, pistas de audio, ecualizador, repetición A–B, cuadro a cuadro y ventana flotante.
- **Muchos formatos de imagen:** JPEG, PNG, WebP, HEIC, AVIF, JPEG XL, TIFF, PSD, SVG, RAW de cámara y más. Algunos dependen de los códecs instalados en Windows.
- **Editor:** dibujar y anotar (lápiz, pluma, marcador, pincel, 18 formas y texto), recortar con 22 proporciones, enderezar, girar, mejora automática, luz, color, nitidez, viñeta y once filtros. Guarda una copia o reemplaza el original, que va a la papelera.
- **Examinar texto:** lee lo escrito en una foto con el reconocedor de Windows, sin enviarla a ningún sitio, para seleccionarlo y copiarlo. Los idiomas son los que estén instalados en Windows.
- **Herramientas (F6):** duplicados y fotos parecidas, exportar, cola, renombrar en serie, marcadores y recorte de video. Usan `LivTools.py`, Python 3.12 con Pillow y, para recortar, `ffmpeg` en el `PATH`.
- **Biblioteca a medida:** filtros como `tipo:video seg:30 ancho:1920`, búsquedas guardadas como álbumes, carpetas de origen a elegir y modo privado. Está todo en la [guía](Guia-Liv.md).
- **Aspecto:** claro, u oscuro con fondo de cristal; color, tono e intensidad a elegir.

## Descargar

1. Baja `liv.exe` de la [última versión](https://github.com/sooyaashiro/liv/releases/latest) y ponlo en una carpeta propia.
2. Baja `ffmpeg-n8.1-latest-win64-gpl-shared-8.1.zip` de [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds/releases/latest) (tiene que ser la 8.1) y, de su carpeta `bin`, copia a esa misma carpeta `avcodec-62.dll`, `avformat-62.dll`, `avutil-60.dll`, `swresample-6.dll` y `swscale-9.dll`. Sin ellas la galería funciona, pero no los videos ni algunos formatos de imagen.
3. Si quieres las herramientas de F6, pon también ahí `LivTools.py`.

El ejecutable no lleva firma digital, así que Windows puede mostrar un aviso la primera vez.

## Privacidad

El código de Liv no hace conexiones a internet: no hay cuentas, telemetría ni actualizaciones automáticas. El índice, las miniaturas y los ajustes se quedan en `%LOCALAPPDATA%\Liv`.

## Compilar

Hace falta Windows 10 u 11 de 64 bits. El fondo de cristal necesita Windows 11 22H2 o posterior.

1. Instala [Rust](https://rustup.rs) con `x86_64-pc-windows-gnu` y pon [w64devkit](https://github.com/skeeto/w64devkit) en el `PATH`.
2. Descomprime una compilación `gpl-shared` de FFmpeg 8 de [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds/releases) y compila:

   ```powershell
   $env:FFMPEG_DIR = 'C:\ruta\a\ffmpeg'
   .\compilar.ps1
   ```

En `target\release` quedan el ejecutable y las DLL que necesita.

Las pruebas se pasan con `.\compilar.ps1 test`.

## Atajos principales

| Tecla | Acción |
| --- | --- |
| Clic | Abrir (en Ajustes se puede pasar a doble clic) |
| Mantener el clic, o el círculo de la esquina | Seleccionar |
| Arrastrar desde un hueco | Recuadro de selección (`Ctrl` invierte lo que toca) |
| Arrastrar una foto o video | Llevarlo a otra carpeta o programa (`Ctrl` copia, `Mayús` mueve) |
| Arrastrar con clic derecho | Al soltar, Windows pregunta si mover o copiar |
| `←` `→` | Anterior y siguiente · ±5 s en video |
| `Espacio` | Presentación · reproducir o pausar |
| `E` | Editar la foto |
| `D` | Dibujar sobre la foto |
| `T` | Examinar el texto de la foto |
| Arrastrar desde el visor | Llevar una copia de la foto o el video a otro programa |
| `O` | En un video: pasar solo por videos o también por fotos |
| `F` | Pantalla completa |
| Clic fuera de la foto, `Esc` | Volver un paso atrás |
| `L` · `I` · `Supr` | Favorito · detalles · papelera |
| `M4` / `M5`, `Alt`+flechas | Atrás y adelante |

La lista completa está en Ajustes.

## Código

| Archivo | Contenido |
| --- | --- |
| `src/app.rs`, `src/albums.rs`, `src/layout.rs` | Ventana, galería y álbumes |
| `src/viewer.rs` | Visor |
| `src/video/` | Motor de video: lectura (`ff.c`, `sesion.rs`), imagen (`gpu.rs`, `sombras/`, `puente.rs`), sonido (`audio.rs`), subtítulos (`subs.rs`, `texto.rs`) y ritmo (`mod.rs`) |
| `src/editor.rs`, `src/edit.rs`, `src/marks.rs` | Interfaz y motor de edición, y anotaciones |
| `src/ocr.rs`, `src/drag.rs` | Lectura de texto y arrastre a otros programas |
| `src/scan.rs`, `src/model.rs`, `src/thumbs.rs` | Exploración, índice y miniaturas |
| `src/decode.rs`, `src/probe.rs` | Lectura de imágenes y EXIF |
| `diseno/` | Icono: documentos de VectorCraft y el guion que los dibuja |

## Licencia

El código de Liv es [MIT](LICENSE). FFmpeg no se incluye: tiene su propia licencia (LGPL o GPL según la compilación) y, si repartes Liv junto con una compilación GPL, el conjunto se rige por la GPL.
