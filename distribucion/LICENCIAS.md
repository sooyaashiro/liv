# Licencias de Liv 0.3.3 para Windows x64

## Contenido de la entrega

El código original de Liv, el instalador y el actualizador están bajo MIT, copyright 2026 sooyaashiro. La licencia MIT sólo se aplica al código propio. El instalador incluye una copia del paquete Liv-win-x64.zip. Ese ZIP agrupa el ejecutable, las herramientas auxiliares y los avisos.

| Componente | Condiciones y ubicación |
|---|---|
| Liv y el iniciador | [MIT](../LICENSE). Se conserva el aviso del titular. |
| Rust y dependencias | [Inventario y textos](avisos/Rust.txt). Se cotejaron 178 pares de nombre y versión para Windows x64, sin contar Liv. Incluyen licencias MIT, Apache-2.0, BSD, Unicode, ISC, IJG y otras. Donde hay alternativas se puede elegir una compatible. Para self_cell se elige Apache-2.0. Se mantienen las obligaciones acumulativas de las expresiones AND. |
| CPython 3.12.10 | [PSF y avisos de componentes](avisos/Python.txt), incluidas las condiciones del código redistribuible de Microsoft para Windows. Se distribuye como entorno del auxiliar, sin cambios al código de CPython. |
| Pillow 13.0.0 | [MIT-CMU y avisos de los códecs y bibliotecas incluidos](avisos/Pillow.txt). |
| PyInstaller 6.22.3 | [Licencia y excepción del cargador](avisos/PyInstaller.txt). El empaquetado no cambia por sí solo la licencia de la aplicación. |
| Tcl/Tk 8.6.15 | [Tcl](avisos/Tcl.txt) y [Tk](avisos/Tk.txt). |
| Otras bibliotecas de Python | [OpenSSL 3.0.16](avisos/OpenSSL.txt), [Expat 2.7.1](avisos/Expat.txt) y [zlib 1.3.1](avisos/zlib.txt). |
| Entorno de C de liv.exe | [MinGW-w64, winpthreads y libgcc](avisos/Otros.txt), ésta con la excepción para programas compilados. |
| Otros incluidos en Pillow y Python | [libaom y su licencia de patentes, dav1d, libmpdec y liblzma](avisos/Otros.txt). |
| Windows y .NET Framework 4.8 | Se usan los servicios del equipo del usuario. No se distribuye el SDK ni el instalador del framework. |

This software is based in part on the work of the Independent JPEG Group.

## FFmpeg

Liv usa FFmpeg mediante carga dinámica y ejecuta ffmpeg.exe para exportar vídeo. La compilación seleccionada del [proveedor FFmpeg-Builds](https://github.com/FFmpeg-Builds/FFmpeg-Builds) está bajo [GPL v3](avisos/FFmpeg-GPL3.txt). Su repositorio de scripts y el binario compilado son componentes distintos. La licencia de los scripts no cubre el conjunto de bibliotecas del motor.

El instalador obtiene el [archivo exacto indicado en Origen.txt](Origen.txt) directamente del proveedor. Los activos publicados por Liv excluyen los binarios y el ZIP de FFmpeg. El propio código de Liv está disponible con permiso para estudiar, modificar y redistribuir. Las fuentes, los pasos de compilación y la configuración del reproductor se conservan en el repositorio.

La descarga separada no constituye una garantía jurídica para cualquier forma de distribución. Si se redistribuye el conjunto enlazado, se deben atender las condiciones de la GPL aplicables a la combinación y proporcionar el código fuente correspondiente, incluidos parches, scripts y dependencias que correspondan exactamente a los binarios. No publiques una copia de la carpeta instalada en lugar de los tres archivos preparados.

## Referencias

- [FFmpeg, condiciones legales](https://ffmpeg.org/legal.html)
- [GPLv3, sección 6 sobre distribución de código objeto](https://opensource.org/license/gpl-3.0)
- [PyInstaller, excepción del cargador](https://pyinstaller.org/en/stable/license.html)
- [Licencia de Python](https://docs.python.org/3.12/license.html)
- [Pillow](https://pillow.readthedocs.io/en/stable/about.html)
- [Código redistribuible de Visual C++](https://learn.microsoft.com/en-us/cpp/windows/redistributing-visual-cpp-files)

Esta es una revisión técnica de componentes y avisos. No certifica el cumplimiento jurídico de usos posteriores ni cubre patentes de códecs en cada jurisdicción.
