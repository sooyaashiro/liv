# Liv 0.3.2 · Guía de la actualización

## Motor de video propio

Los videos ya no pasan por libmpv: los reproduce un motor hecho para Liv. Abre antes, gasta menos memoria y procesador, y deja renombrar o mover un archivo mientras se ve. Los controles, teclas y ajustes son los mismos. Cambia esto: ya no se cargan sombreadores .glsl de mpv y, en los subtítulos ASS, se respetan colores, letras y posiciones, pero no las animaciones de karaoke.

## Lo que trajo la 0.2.0

## Ver fotos y vídeos completos

En la barra superior, el cuarto icono de distribución (un rectángulo dentro de otro) activa **Mosaico uniforme**. Cada foto o vídeo conserva sus proporciones y se centra dentro de una celda cuadrada. Usa Ctrl + rueda para cambiar el tamaño. Las franjas libres son intencionadas. El primer y segundo icono también conservan todo el encuadre. El tercero mantiene el recorte cuadrado anterior.

| Acción | Control inicial |
|---|---|
| Pantalla completa en galería, foto, vídeo y editor | F11 |
| Pantalla completa en el visor | F |
| Copiar una ruta o varias, una por línea | Ctrl + Mayús + C |
| Copiar archivos o texto OCR según el contexto | Ctrl + C |
| Herramientas para la selección | F6 o clic derecho → Herramientas |
| Marcadores y exportación del vídeo abierto | F8 |
| Proyecto editable de la foto actual | Ctrl + Mayús + S en el editor |
| Recuperar el proyecto asociado al original | Ctrl + O en el editor |
| Guardar una copia renderizada | Ctrl + S en el editor |

En Ajustes → Atajos se pueden reasignar las tres teclas de función. Si eliges una que ya se usa, las acciones intercambian teclas. Esc cierra primero los controles activos. La ventana flotante conserva sus controles propios.

## Biblioteca

Combina nombres, carpetas y fechas con filtros. Por ejemplo, escribe **tipo:video seg:30 maxseg:300 ancho:1920** para buscar vídeos de 30 segundos a 5 minutos con al menos 1920 píxeles de anchura. También puedes usar **tipo:foto**, **mb:5**, **alto:1080** o **ext:png**. Las dimensiones y duraciones dependen de los metadatos disponibles. Escribe la consulta y abre Ajustes → Biblioteca → Guardar búsqueda como álbum. Abre el álbum desde ese mismo panel para repetir la búsqueda sobre toda la biblioteca actual.

En Biblioteca puedes limitar las carpetas y discos de origen. Una lista vacía vuelve a la exploración general. Al ocultar carpetas o cambiar de origen espera a que termine la exploración. Las carpetas .private, .hidden, .trash y .recycle se omiten de forma predeterminada. Incluir carpetas del sistema y ocultas amplía ese alcance.

El modo privado evita reanudar vídeos, registrar posiciones nuevas y escribir miniaturas nuevas en disco. Conserva el índice, las preferencias y los favoritos. Los marcadores privados duran hasta cerrar Herramientas. Los proyectos y exportaciones que guardes expresamente sí se escriben en disco. Para quitar datos anteriores usa Borrar historial y Vaciar caché. La cuota inicial es de 2048 MiB y detiene nuevas escrituras al llenarse. Compactar elimina entradas antiguas o repetidas y conserva hasta el 75 % del límite. Cierra otras ventanas de Liv antes de compactar.

## Herramientas

Selecciona los archivos en la galería antes de pulsar F6. Las operaciones se aplican a la selección en el orden de la galería.

- **Exactos** compara tamaño y contenido mediante SHA-256. **Fotos similares** agrupa por parecido visual y puede equivocarse. Revisa los grupos. Liv no borra duplicados automáticamente. Selecciona dos fotos y pulsa Comparar dos. Ambos lados comparten zoom y desplazamiento. El doble clic restablece el encuadre.
- **Exportar foto** trabaja con la primera foto seleccionada. Ofrece JPEG, PNG y WebP, vista previa, tamaño de salida, límite de resolución y eliminación de EXIF. La calidad se aplica a JPEG y WebP. El motor de esta ventana es Pillow y admite menos formatos que el visor. Para exportar cambios del editor, guarda primero una copia. Usa un nombre de archivo libre.
- **Cola** permite cambiar el orden y retirar archivos antes de abrir el conjunto en Liv. Para mezclar fotos y vídeos desactiva «Solo videos al ver videos».
- **Renombrar** aplica un prefijo y una numeración. Comprueba la vista previa antes de confirmar. Se conservan las extensiones y se rechazan colisiones. Para deshacer, selecciona archivos en la galería y vuelve a F6 → Renombrar. Archivar conserva el registro y cierra la posibilidad de deshacer desde la interfaz. No se ofrece en modo privado. Mantén abierta la ventana principal hasta terminar.
- **Vídeo** pausa el reproductor al abrir las herramientas. Guarda marcadores con nombre o usa los puntos de repetición A y B. También puedes escribir segundos. La exportación crea un MP4 H.264 con la primera pista de vídeo y, si existe, la primera de audio en AAC. No conserva subtítulos ni pistas adicionales.
- **Editor** permite guardar un proyecto con recorte, ajustes y trazos sin cambiar el archivo original. Se guarda una versión por ruta en la carpeta Proyectos de los datos de Liv. Para recuperarla, vuelve a editar el original. Si cambia el tamaño del archivo o su fecha de modificación, se rechaza la restauración.

## Instalación y recuperación

Se mantiene el acceso directo del escritorio. El ejecutable, LivTools.py y las cinco DLL de FFmpeg (avcodec-62, avformat-62, avutil-60, swresample-6 y swscale-9) deben estar juntos. Las herramientas adicionales usan el Python 3.12 local con Tk y Pillow. El recorte necesita ffmpeg en PATH. Al compilar, compilar.ps1 ya deja LivTools.py y las DLL junto al ejecutable; necesita la variable FFMPEG_DIR con la carpeta de FFmpeg 8 para desarrollo.
