# Playbox

Launcher de juegos para Windows 11 de 64 bits, desarrollado en Rust. Abre **Playbox.exe** para usarlo. Al arrancar, Playbox busca juegos instalados y te pide confirmar cuáles agregar si encuentra entradas nuevas. Para consultar también tus colecciones abre **Menú → Administrar juegos → Buscar juegos en PC**. La biblioteca, los ajustes y las sesiones conservan la ruta local existente para mantener tus datos de versiones anteriores.

## Uso

Al abrir Playbox sin nombre de jugador, escribe tu nombre con el teclado físico o el teclado en pantalla. Pulsa **Intro**, **Y** o **Listo** para guardarlo en este equipo. Si sales sin guardarlo, Playbox lo volverá a pedir al iniciar. Puedes cambiarlo desde **Menú → Configuración → Nombre del jugador**.

La cabecera muestra el saludo, la hora local en formato de 24 horas y el último dispositivo que usaste. Empieza con teclado y ratón, aunque haya un mando conectado. Al usar el mando, las barras muestran el nivel de batería comunicado por Windows. Un enchufe indica conexión por cable y un signo de interrogación indica que el nivel no está disponible.

Desde el carrusel, pulsa **↑** para seleccionar el engranaje. Usa **← →** para moverte entre la bocina, Bluetooth y el engranaje. Pulsa **A** para abrir, **B** para cerrar el panel y **↓** para volver al carrusel.

El icono de **Bluetooth** muestra los dispositivos vinculados y señala los que están conectados. Pulsa **A** para conectar el dispositivo seleccionado. Si ya está conectado, pulsa **A** y confirma **Desconectar**. Se conserva la vinculación. Playbox espera la confirmación de Windows antes de mostrar el cambio. Algunos mandos requieren que los enciendas o pulses su botón de conexión. Otros dispositivos pueden reconectarse automáticamente o seguir en uso por otra aplicación.

Para vincular un accesorio, selecciona **Buscar nuevos**, ponlo en modo de vinculación y pulsa **A** sobre su nombre. Confirma en Windows si se te solicita. La búsqueda dura hasta 30 segundos y puedes detenerla antes o volver con **B**.

En **Salida de audio** (icono de bocina) se ve la salida predeterminada de Windows marcada como **En uso**. Elige otra con la cruceta y pulsa **A** para cambiar el sonido del sistema y los juegos. **B** vuelve al icono de la bocina. La lista se actualiza mientras el panel está abierto. Playbox deja intactos el micrófono y la configuración específica de comunicaciones. Las aplicaciones con una salida propia pueden seguir usándola.

En un mando PlayStation configurado como XInput, Cruz confirma, Círculo vuelve, Cuadrado abre los detalles y Triángulo marca favoritos. Options abre el menú y, si ya lo tienes abierto, te devuelve a la pantalla donde estabas.

| Acción | Mando Xbox o compatible con XInput | Teclado |
| --- | --- | --- |
| Navegar | Cruceta o stick izquierdo | Flechas |
| Pasar de página en la biblioteca | Arriba / abajo | Flechas arriba / abajo |
| Confirmar o jugar | A | Intro |
| Volver | B | Esc |
| Cambiar de tarjeta o de icono | LB / RB | Re Pág / Av Pág |
| Detalles del juego | X | X |
| Marcar o quitar de favoritos | Y | Y |
| Abrir o cerrar el menú con Playbox al frente | Options / Start | F1 |
| Mostrar Playbox desde otra aplicación | Guía, o mantener Menú + Vista medio segundo y soltar antes de 2 s | |
| Activar o desactivar el mouse con Playbox minimizado | Mantener Menú + Vista (Select + Start) 2 s | |
| Elegir Salir o Hibernar desde el menú | Derecha, luego arriba o abajo | Flechas derecha y arriba o abajo |

## Permisos de ejecución

Pulsa **X → Permisos de ejecución** sobre un juego guardado. También puedes entrar desde **Editar juego**. Selecciona cada archivo para ver su ruta. Playbox comprueba la marca de compatibilidad de tu cuenta y del equipo, el manifiesto de Windows y, cuando corresponde, el acceso directo y su destino. El diagnóstico se limita a los archivos localizados y a una muestra de ejecutables en la carpeta principal. Los instaladores, controladores y programas secundarios pueden solicitar permisos aparte.

Si Windows obliga a un programa de inicio normal a ejecutarse como administrador para tu cuenta, puedes elegir **Quitar marca de administrador**. Playbox conserva los demás ajustes y guarda el valor anterior en la biblioteca local. Cierra el programa por completo y vuelve a abrirlo. **Restaurar marca de administrador** recupera el valor original siempre que no se haya cambiado después. Un ajuste de un cliente se aplica a todos los juegos que lo comparten.

**Autorización previa** permite vincular una tarea existente que un administrador haya revisado y aprobado en el Programador de tareas de Windows. Playbox no genera tareas ni guarda credenciales. Solo admite un juego local que exige elevación en su manifiesto, iniciado directamente desde una instalación protegida en Archivos de programa. Quedan fuera los protocolos de tiendas, los accesos directos, los argumentos y los lanzadores que delegan en otro ejecutable.

Playbox muestra el nombre de la tarea esperada en la raíz del Programador. Comprueba que esté disponible bajo demanda para la sesión interactiva del usuario actual, con nivel de ejecución más alto, sin desencadenadores y con una única acción que corresponda al ejecutable exacto y a su carpeta. El administrador debe verificar también el editor, los complementos y las bibliotecas que carga el juego. Selecciona **Verificar y vincular tarea** para usarla desde **Jugar**. Se vuelve a comprobar antes de cada uso. **Desvincular de Playbox** restaura el lanzamiento habitual. La tarea sigue bajo el control del administrador en Windows.

## Lanzamientos y actualizaciones

Al pulsar **Jugar**, Playbox muestra el fondo del juego y las etapas detectadas. **Y** abre el historial, **X** muestra el cliente y **B** vuelve al carrusel sin interrumpir el inicio. También puedes usar las teclas Y, X y Esc. Vuelve con **Ver progreso** o con el indicador situado a la izquierda del mando en la cabecera. El resto de las tarjetas permanece disponible para consultar el catálogo y editar las imágenes. Solo se admite un lanzamiento a la vez.

La comprobación se limita al cliente del juego elegido. Para Steam se consultan los contadores del manifiesto y los cambios del registro de contenido. Para Riot se leen las nuevas transiciones del producto en el registro local. Playbox también intenta leer la fila de descarga del juego mediante la accesibilidad de Windows en Steam, Riot, Epic Games, EA app y GOG Galaxy. El porcentaje, la velocidad estimada y el tiempo restante dependen de la información disponible. La espera de una actualización puede superar dos minutos.

**Pausar**, **Reanudar** y **Cancelar actualización** aparecen solo si Playbox identifica controles compatibles en la fila del juego. Una ventana oculta, un título renombrado, otro idioma o cambios en el cliente pueden impedir la detección. Si faltan controles o el cliente requiere una confirmación adicional, usa **Ver cliente** y regresa con Guía. Cancelar puede perder parte de la descarga.

**Dejar de esperar** libera el lanzamiento dentro de Playbox. La tienda podría seguir descargando o abrir el juego más tarde. Playbox no cierra el cliente ni modifica los archivos de instalación.

- En **Configuración → Pantalla**, selecciona el monitor o televisor. Usa **Extender** en la configuración de Windows para elegir entre pantallas con escritorios independientes. Si la pantalla preferida se desconecta, Playbox vuelve a la principal. Cada juego decide en qué pantalla se abre.
- Para agregar un juego local, elige **Menú → Administrar juegos → Agregar juego** y selecciona su archivo .exe o .lnk. Puedes buscar desde el explorador de Playbox o escribir la ruta con el teclado en pantalla. Puedes editar el nombre, la carpeta de inicio, los argumentos y el proceso a medir.
- Para cambiar la miniatura, entra en **Detalles → Editar juego → Carátula**. Puedes elegir un archivo PNG, JPG, JPEG o BMP. La biblioteca usa la imagen en su ubicación original.
- Para quitar un juego del carrusel, abre **Detalles → Ocultar de la biblioteca**. Para mostrarlo de nuevo, elígelo en **Menú → Administrar juegos → Juegos ocultos**. Se conservan el acceso al juego, su carátula, el favorito y las partidas registradas.
- Si el juego abre otro proceso o la sesión se registra mal, asigna su .exe real en **Ejecutable para medir el tiempo**. Para los juegos importados, la detección automática busca procesos nuevos en la carpeta instalada del juego. Las horas contabilizan la duración del proceso que se sigue, incluido el tiempo que permanece abierto en pausa. Playbox guarda el progreso cada 15 segundos y al terminar la sesión.
- Si un juego necesita el ratón, el teclado o asistencia del cliente para iniciar, registra ese estado en **Editar juego → Compatibilidad**. Puedes marcar por separado si verificaste el seguimiento de tiempo.
- En **Configuración → Activador del mando** puedes habilitar la escucha al iniciar sesión y al cerrar la ventana. Con el mando conectado, pulsa y suelta **Guía** para abrir Playbox. El activador espera sin cargar la biblioteca ni las imágenes. Con la ventana abierta, Playbox se encarga del mando. Desactiva la opción y cierra la ventana para salir por completo.
- **Abrir ventana al iniciar Windows** controla por separado si la interfaz aparece al iniciar sesión. Conserva el ejecutable en la misma ruta si usas cualquiera de estas opciones. Para actualizarlo con la ventana cerrada, ejecuta `.\Playbox.exe --stop-listener` desde su carpeta y luego reemplaza el archivo. Al abrir y cerrar la nueva versión volverá a activarse la escucha.
- Guía requiere un mando que exponga ese botón a través de XInput. El activador deja intactos Steam y Game Bar. El atajo configurable de Playbox funciona mientras esté abierta la aplicación.
- Los iconos de la derecha del menú cierran Playbox o hibernan el PC tras confirmar. La hibernación requiere que Windows tenga habilitada esa función. [Hibernación en Windows](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/shutdown)

Mientras Playbox está abierta, pulsa **Guía** para recuperarla aunque esté minimizada. Si detecta un juego en primer plano, minimiza su ventana y muestra las opciones **Volver a la partida** y **Cerrar juego**. Al volver con el mando espera a que sueltes el botón antes de restaurar el juego. Al cerrar, pide confirmación y envía la petición normal de cierre a la ventana del juego. Si el juego muestra una advertencia o pide guardar, puedes volver a la partida para responder. El atajo configurable ofrece el mismo acceso con mandos que Windows expone mediante XInput.

Cuando Playbox detecta el juego en ejecución, el botón **Jugar** cambia a **Volver al juego**. Para detectar y cerrar un título abierto mediante un acceso directo, configura su ejecutable real en **Editar juego → Ejecutable para medir el tiempo**.

Las optimizaciones en segundo plano se aplican automáticamente a todos los juegos. Al minimizarse durante una partida, Playbox conserva el fondo del juego y las miniaturas, y libera los demás fondos de la memoria. Al navegar de nuevo, los carga desde sus archivos originales. Una vez identificado el proceso del juego, Playbox lo supervisa directamente. Si termina y otro toma su lugar, lo busca de nuevo según la carpeta o el ejecutable de la ficha. El botón Guía y el registro de horas siguen activos.

Si el botón Guía dejó abierta la superposición de Steam, elige **Cerrar superposición y volver** en el menú de la partida. Playbox envía **Mayús + Tab** una vez que la ventana del juego recupera el foco. Usa **Volver a la partida** cuando la superposición esté cerrada. La acción usa el atajo predeterminado de Steam. [Soporte de Steam](https://help.steampowered.com/es/faqs/view/3978-072C-18DF-FBF9)

Si Windows o Steam reaccionan al mismo botón, configura sus accesos por separado.

- En Playbox, abre **Configuración → Atajo del mando → Configurar Xbox Game Bar**. En Windows, desactiva **Permitir que el mando abra Game Bar**. En Xbox Mode, Windows puede reservar Guía. Usa la combinación de Playbox en ese caso. [Configuración de Xbox Game Bar](https://support.microsoft.com/en-us/accessibility/windows/use-a-screen-reader-to-record-your-screen-with-xbox-game-bar) · [Botón Guía en Xbox Mode](https://learn.microsoft.com/en-us/gaming/gdk/docs/gdk-dev/pc-dev/handheld/handheld-launchers)
- En Steam, abre **Parámetros → Mando** y desactiva **El botón Guía pone Steam en primer plano** (*Guide Button Focuses Steam*). En algunas versiones aparece en los ajustes avanzados de mando. [Guía de configuración del mando de Steam](https://www.back2gaming.com/guides/disable-home-button-activating-steam-big-picture-mode/)

## Buscar por carpetas y unir entradas

- Abre **Menú → Administrar juegos → Buscar por carpeta**, elige una carpeta y confirma **Buscar en esta carpeta**. Playbox lista ejecutables y accesos directos de esa carpeta y sus subcarpetas. Elige uno para revisar su nombre y guardarlo.
- Si una entrada nueva coincide con otra, Playbox ofrece revisarlas. También puedes abrir **Menú → Administrar juegos → Unir duplicados**. Si una entrada es de Steam o Epic y la otra es local, se conserva el acceso de la tienda. Si ambas tienen carátula, eliges cuál conservar. La unión reúne los favoritos y las sesiones de las dos entradas.

## Tiempo de juego

El detalle de cada tarjeta y el menú **X / …** muestran el total con su fuente, la duración de la última sesión registrada por Playbox y el gráfico de los últimos siete días debajo de los botones. La última columna es **Hoy** y las seis anteriores se ordenan de la más antigua a la más reciente. Si una sesión cruza la medianoche, se reparte entre los dos días según la hora local de Windows.

Desde una tarjeta de juego, pulsa **↓** para ir a los botones y **↓** otra vez para consultar el gráfico. Cambia de día con **← / →** y vuelve a los botones con **↑** o **B**.

- El total usa el contador de la cuenta local de Steam, Epic Games o GOG Galaxy cuando está disponible. Playbox conserva el último valor conocido si el cliente tarda en sincronizarse. Un cero comunicado por el cliente es un valor válido.
- Cuando falta un contador, incluidos juegos manuales, Riot y EA en esta versión, el total figura como **Playbox**. La última sesión y la semana siempre se calculan con las sesiones locales. Jugar fuera de Playbox puede aumentar el total del cliente sin añadir una barra al gráfico.
- Al abrir la aplicación, completar una búsqueda o instalación y cerrar una partida, Playbox consulta las cachés locales en segundo plano. Tras cerrar el juego vuelve a comprobarlas a los 30 segundos. También las revisa al abrir los detalles si ha pasado al menos un minuto. No necesita abrir las tiendas para esta lectura.
- La tabla **playtime_history** conserva las variaciones por tienda, cuenta y juego con su fecha de lectura. **playtime_accounts** identifica la cuenta elegida de cada tienda. **sessions** sigue guardando las partidas individuales. El total de la tienda y las sesiones locales nunca se suman entre sí. Al unir duplicados, se prioriza el contador del acceso conservado.

Para actualizar los contadores locales sin abrir la interfaz se puede ejecutar `Playbox.exe --sync-playtime`.

## Modo mouse

Con Playbox **minimizado**, mantén **Select + Start** en el mismo mando durante dos segundos. Suelta ambos antes de repetir el gesto. Para usarlo durante una instalación, elige **Ver cliente**. Al volver a Playbox, desconectar el mando o cerrar la aplicación, el modo se desactiva. El activador en segundo plano por sí solo no controla el mouse.

| Control | Acción |
| --- | --- |
| Stick izquierdo | Mover el cursor de Windows |
| Stick derecho | Scroll vertical y horizontal |
| A / X | Clic izquierdo / derecho. Mantén A para arrastrar |
| B / Y | Escape / Enter |
| LT / RT | Precisión / movimiento rápido |
| LB / RB | Atrás / adelante en aplicaciones compatibles |
| Guía | Volver a Playbox |

En **Configuración → Mando** puedes deshabilitar el modo, ajustar sensibilidad y scroll con la cruceta, quitar la vibración o permitir el mouse en juegos. Por defecto, si un juego reconocido pasa al frente, el modo se desactiva. Puedes activarlo en el escritorio o en una tienda aunque haya una partida abierta. Un pulso indica activación y dos indican desactivación manual. Los permisos de Windows y otros programas que asignan funciones al mando pueden interferir con los controles.

## Biblioteca

La tarjeta **Biblioteca** está al final del carrusel. Pulsa **A / Cruz** para ver los juegos sin instalar.

- **Y / Triángulo** filtra por Steam, GOG, Epic Games, Riot Games o EA app. Elige **Todos los clientes** para volver a la colección completa. El filtro conserva la selección si el juego sigue visible.
- **A / Cruz** muestra la confirmación de instalación. Si varias tiendas tienen el mismo título, primero elige la tienda. El filtro actual queda preseleccionado. **B / Círculo** cancela la elección sin cambiar de tarjeta.
- **X / Cuadrado** abre la lista de tiendas y el acceso a **Buscar juegos en PC**. **LB / RB** cambia de página.

El total general cuenta una vez cada título compartido. Cada tienda mantiene su propio recuento. Playbox compara los nombres sin distinguir mayúsculas ni puntuación y reconoce algunas abreviaturas de ediciones. Esta agrupación solo afecta a la vista de Biblioteca y conserva las entradas originales.

### Instalar desde Biblioteca

1. Elige el juego y confirma **Instalar**. La tienda puede iniciar la descarga inmediatamente en su ubicación predeterminada.
2. Si el instalador ofrece destinos que Playbox puede identificar, selecciónalos con la cruceta y **A / Cruz**. Comprueba la marca **Ubicación elegida** y confirma **Instalar** o **Descargar**.
3. Usa **B / Círculo** o **Seguir navegando** para volver a la biblioteca. Para consultar el progreso, pulsa **A / Cruz** en Biblioteca o selecciona el indicador de la cabecera. El porcentaje solo aparece cuando hay datos del cliente. Playbox sigue una instalación a la vez.
4. Cuando la tienda registra el juego instalado y Playbox encuentra sus archivos, se incorpora al carrusel. **Dejar de seguir** termina la supervisión en Playbox. La tienda puede seguir descargando. Si saliste antes de terminar, la siguiente búsqueda de instalados puede recuperar el juego.

Playbox envía la solicitud de instalación a [Steam](https://github.com/JosefNemec/PlayniteExtensions/blob/master/source/Libraries/SteamLibrary/SteamGameController.cs), [Epic Games](https://dev.epicgames.com/docs/epic-games-store/protocol-activation) o [GOG Galaxy](https://github.com/JosefNemec/PlayniteExtensions/blob/master/source/Libraries/GogLibrary/GogGameController.cs). Para GOG también verifica que la colección local de Galaxy incluya ese juego. En EA app y Riot Client busca el botón de instalación del título en la ventana del cliente mediante la accesibilidad de Windows.

Las opciones disponibles dependen del idioma, la versión y los controles que expone el cliente. Si pide iniciar sesión, aceptar una licencia o elegir una carpeta que Playbox no puede mostrar, usa **Ver cliente**. Guía te permite regresar. Playbox no acepta licencias ni permisos de Windows por ti.

Para probar el selector sin contactar con tiendas, compila la ventana de prueba y ejecuta la prueba aislada en un escritorio interactivo de Windows.

    & "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:winexe /out:target\InstallerQA.exe tests\InstallerQA.cs
    cargo test --release simulated_picker_only -- --ignored

### Buscar juegos en PC

En **Menú → Administrar juegos → Buscar juegos en PC** elige **Todos los clientes** o una tienda. Playbox consulta Steam, GOG, Epic Games, Riot Games y EA app en orden. Reutiliza los clientes abiertos y abre los disponibles que falten. Los instalados detectados se agregan al carrusel y los demás a Biblioteca. Se respetan los juegos ocultos, las entradas unidas, los nombres personalizados y el historial. Con **B / Círculo** puedes detener la búsqueda y conservar las tiendas ya procesadas. Al terminar elige una fila para ver únicamente los juegos sin instalar de esa tienda.

La cobertura depende de lo que el cliente haya sincronizado en el equipo.

| Cliente | Datos disponibles |
| --- | --- |
| Steam | Manifiestos instalados y caché personal de la biblioteca del último usuario, cruzada con los títulos de [appinfo v42](https://github.com/SteamDatabase/SteamAppInfo). Puede faltar algún título o aparecer uno cuya licencia haya caducado. |
| GOG Galaxy | Instalaciones y licencias visibles en su base de datos local. |
| Epic Games | Manifiestos clásicos e instalaciones del nuevo launcher. Para la colección se usan los juegos marcados como adquiridos de la última biblioteca local actualizada. |
| Riot Games | Instalaciones y catálogo de juegos compatibles con Playbox. |
| EA app | Instalaciones registradas en Windows y juegos que la vista de Biblioteca exponga con controles de descarga identificables en español o inglés. Si ya estaba abierto, deja la biblioteca visible antes de buscar. |

Al iniciar, Playbox actualiza Biblioteca en segundo plano con las colecciones locales de Steam, Epic y GOG sin abrir los clientes. Si una caché no está disponible, conserva los títulos guardados. Puedes elegir **Solo instalados · Sin abrir clientes** para revisar nuevas instalaciones y volver a leer las colecciones locales. Si falta un título, inicia sesión en su cliente, espera a que aparezca allí y repite la búsqueda de esa tienda.

Playbox solicita el cierre solo si ha podido identificar el proceso que abrió. Tras una partida espera 20 segundos para dar margen al guardado en la nube. Volver a usar la misma tienda durante la espera cancela el cierre pendiente. Cambiar de tienda mantiene la comprobación del cliente anterior. Si detecta actividad vuelve a comprobarla cada 25 segundos mientras Playbox siga abierto. Dejar de esperar un lanzamiento pendiente deja el cliente a cargo de la descarga. Algunos clientes se minimizan en la bandeja o no exponen su actividad. Playbox informa si siguen abiertos y nunca fuerza su terminación.

Playbox reutiliza las imágenes locales y guarda en caché las carátulas que encuentra en GOG Galaxy, Steam y las fuentes de Riot. Las tarjetas conservan la proporción vertical 2:3.

La búsqueda de inicio usa los manifiestos de Steam y Epic, las instalaciones de GOG Galaxy, los productos compatibles de Riot y las instalaciones de EA identificables en Windows. Los juegos nuevos aparecen marcados en la revisión y puedes desmarcar cualquiera antes de elegir **Agregar seleccionados**. **Ahora no** aplaza la revisión hasta la siguiente búsqueda.

## Carátulas automáticas

Playbox usa la imagen local asignada o la carátula encontrada al importar el juego. Si ninguna se puede cargar, consulta el catálogo público de Steam y guarda la imagen en la carpeta caratulas de sus datos locales. Para juegos de Epic o agregados manualmente, la búsqueda envía el nombre del juego y requiere una coincidencia exacta. Puedes usar **Buscar en Internet** en **Detalles → Editar juego → Carátula** para revisar y ajustar la imagen encontrada.

## Ajustar carátulas

En **Detalles → Editar juego → Carátula**, selecciona una imagen o abre **Vista previa y recorte** para ajustar la actual. Usa la cruceta o el stick izquierdo para desplazar el recorte, **LB/RB** para cambiar el zoom y **X/Cuadrado** para restablecerlo. Confirma con **Usar recorte** y luego con **Guardar juego**. Playbox guarda el encuadre en la biblioteca y usa el archivo de imagen original.

## Compilar

Desde esta carpeta, con Rust estable para Windows MSVC y el SDK de Windows instalado.

```powershell
cargo test --locked
cargo build --release --locked
```

El ejecutable compilado queda en `Playbox.exe`. La interfaz usa Win32 y SQLite de Windows. Genera las vistas en respuesta a eventos, procesa las imágenes en segundo plano y mantiene en memoria un máximo de 14 carátulas reducidas. Durante la partida minimiza la interfaz y comprueba el juego aproximadamente una vez por segundo.





## Diseño de la interfaz

La biblioteca destaca el juego seleccionado y muestra las carátulas en tarjetas verticales. Las imágenes se ajustan completas a cada tarjeta y los recortes guardados se aplican a los juegos que los tengan. Abre **Menú → Buscar en la biblioteca** para filtrar por nombre usando el teclado en pantalla. **Menú → Limpiar filtro** vuelve a mostrar todos los juegos de la pestaña.

Playbox usa transiciones breves al cambiar de juego, pestaña o panel. Desactiva **Efectos de animación** en **Configuración de Windows → Accesibilidad → Efectos visuales** para aplicar los cambios de inmediato. En **Configuración** de Playbox puedes activar el texto grande para TV.

El fondo [Aurora](assets/aurora.jpg) se generó con la herramienta integrada de imágenes y está incorporado en el ejecutable.

### Prompt del fondo

> Use case: stylized-concept. Asset type: background-only wallpaper for Playbox, an original Windows game library. Create wide 16:9 atmospheric concept art of distant basalt ridges fading into midnight indigo, with a translucent ribbon of electric periwinkle aurora sweeping across the right half. Deep navy and ultraviolet with restrained icy blue and a hint of muted amber on the far right. The left third and bottom quarter are almost black for readability. High-end cinematic atmospheric rendering, calm composition, fine texture, no words, logos, characters, controller, interfaces, or watermarks.
