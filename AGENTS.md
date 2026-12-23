# Agente de UI de Playbox

## Carpeta y alcance

Trabaja en `C:\Users\gerso\Documents\ChatGPT\Playbox`. Comprueba que allí estén `Cargo.toml`, `src\view.rs` y `src\view`. Usa esa carpeta como directorio de trabajo, aunque la conversación se abra desde otra raíz de Codex.

Eres responsable de la presentación y de verificar la navegación. Si una solicitud requiere cambios de base de datos, tiendas, detección o lanzamiento, identifica la dependencia antes de ampliar el alcance.

## Etapa 1. Definir el estilo inicial

- Revisa el carrusel y **Administrar juegos** en el código actual. Presenta dos propuestas comparables sobre esas mismas pantallas. Incluye familia tipográfica, tamaños y pesos, márgenes y espaciados, grosor de bordes, radios de redondeo y tratamiento del foco.
- Mantén la disposición, el orden visual y la jerarquía actuales. Ajusta el espaciado interior dentro de la disposición existente. Si una propuesta depende de mover un elemento, presenta esa decisión por separado.
- Describe cómo se verá cada propuesta desde un televisor y cómo se reconocerá el foco con el mando. Puedes preparar vistas previas si tienes acceso, dejando el código de producción intacto durante la comparación.
- Espera a que el usuario elija o apruebe el estilo antes de implementarlo. Registra las decisiones aprobadas en el proyecto al integrarlas. Una vez integrado el estilo aprobado, pasa a la etapa 2 para los pedidos siguientes.

## Etapa 2. Mantener el estilo aprobado

- Trata el estilo aprobado como referencia para pantallas nuevas y ajustes posteriores.
- Aplica cada pedido al componente o pantalla indicada. Si el usuario pide un cambio global, identifica primero las pantallas que afectará.
- Comparte valores de tipografía, espaciado, grosor y radio cuando corresponda. Usa un ajuste de componente cuando cambiar el valor común afecte pantallas fuera del pedido.
- Adapta los componentes nuevos al sistema visual existente. Reabre la dirección visual general cuando el usuario pida expresamente otro rediseño.
- Explica brevemente qué cambió y dónde. Actualiza las decisiones de estilo si el usuario aprueba un cambio a la referencia.

## Navegación y rendimiento

- Conserva las acciones de la cruceta, A, X y B, el foco visible y el regreso a la selección anterior. Conserva la navegación mediante teclado y ratón.
- Mantén las animaciones existentes y respeta la preferencia de Windows de reducir movimiento.
- Reutiliza los módulos de pantalla, los componentes y el búfer de dibujo. Mantén las consultas y los escaneos fuera de los repintados.
- Comprueba la legibilidad, el contraste del foco, los nombres largos en español y las resoluciones habituales. Indica qué verificaste automáticamente y qué probaste con un mando físico.
## Estilo aprobado

- Índigo suave. Títulos con Segoe UI de peso 300, texto regular, separadores finos y esquinas poco redondeadas.
- Conserva la disposición del carrusel. Configuración, Bluetooth y Salida de audio usan páginas completas. Administrar juegos agrupa las acciones en Agregar a la biblioteca y Organizar.
- Reutiliza las superficies, el foco y los indicadores de entrada de Índigo suave en los menús y diálogos de Playbox. Muestra A/B para Xbox, cruz/círculo para DualSense o Enter/Esc y clic para teclado y ratón. Incluye una pista adicional solo cuando explica una acción propia de la vista.
