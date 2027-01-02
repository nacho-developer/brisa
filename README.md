# Brisa

Terminal ligera para macOS, inspirada en el diseño de Warp. Rust, Metal y CoreText; sin webview, cuentas ni telemetría.

## Usar

```sh
./bundle.sh             # crea dist/Brisa.app
./bundle.sh --install   # y además la copia a /Applications
```

| Atajo | Acción |
|---|---|
| `⇥` o `→` | Aceptar la sugerencia en gris; sin ella, completar |
| `⇧⇥` | Completar sin usar la sugerencia |
| `⌘N` / `⌘T` | Ventana / pestaña nueva, en el mismo directorio |
| `⌘D` / `⌘⇧D` | Dividir a la derecha / abajo |
| `⌘W` / `⌘⇧W` | Cerrar panel / pestaña |
| `⌘1`…`⌘8`, `⌘9` | Ir a la pestaña N / a la última |
| `⌃Tab` / `⌃⇧Tab` | Pestaña siguiente / anterior |
| `⌘⌥` + flechas | Moverse entre paneles |
| `⌘↑` / `⌘↓` | Saltar al comando anterior / siguiente |
| `⌘←` / `⌘→` / `⌘⌫` | Inicio / fin de línea / borrar línea |
| `⌘C` / `⌘V` / `⌘K` | Copiar / pegar / limpiar todo |
| `⌘+` / `⌘-` / `⌘0` | Tamaño de letra |
| `⌘`+clic | Abrir enlace |
| `⌘F` | Buscar en la salida; `↩` / `⇧↩` (o `⌘G` / `⌘⇧G`) van hacia arriba / abajo |
| `⌘B` | Mostrar / ocultar la barra lateral |
| `⌘P` | Buscar pestaña (`↩` abre la primera) |
| `⌘⇧R` | Renombrar la pestaña (o doble clic en ella) |
| `⌘U` | Uso de Claude Code |
| `⌘↩` | Pantalla completa |

El botón de la carpeta, junto al de la barra lateral, abre en el Finder la carpeta de trabajo del panel activo.

Arrastra el borde de la barra lateral para cambiar su ancho; doble clic lo devuelve al inicial. Se recuerda en cada ventana.

Arrastra una pestaña para cambiarla de sitio. Al renombrarla, `↩` guarda, `Esc` descarta y un nombre vacío devuelve el automático. El orden y los nombres se conservan al volver a abrir.

Con una app que captura el ratón (vim, htop), mantén `⇧` para seleccionar texto.

## Configuración

Opcional, en `~/.config/brisa/config.toml`. Se lee al arrancar.

```toml
font = "JetBrains Mono"   # por defecto, Menlo; "system" = SF Mono
font_size = 13
scrollback = 5000         # líneas de historial por panel
cursor = "beam"           # beam, block o underline
shell = "/bin/zsh"        # por defecto, $SHELL
blocks = true             # bloques y entrada fija abajo (solo zsh); false = tu prompt normal
sidebar = true            # pestañas en el lateral; false = arriba
sidebar_width = 246       # ancho inicial del lateral, de 180 a 480
confirm_close = true      # avisar al cerrar si hay algo en marcha
restore = true            # recuperar ventanas y pestañas al abrir
suggestions = true        # sugerencia en gris al escribir (solo zsh con blocks)
colors = true             # colorear órdenes y salidas (solo zsh con blocks)
notify_after = 30         # segundos a partir de los que avisa una orden; 0 = sin avisos
claude_usage = true       # uso de Claude Code en la barra lateral
```

## Etiquetas

Clic en la carpeta, la rama o la versión de Node para cambiarla: escribe para filtrar, `↑` `↓` y `↩` o clic para elegir. Se ejecuta la orden normal (`cd`, `git switch`, `fnm use` o `nvm use`) y lo que tuvieras a medio escribir vuelve después. Las carpetas ocultas aparecen al buscar un punto.

## Bloques

Al pasar el ratón por un comando terminado aparecen sus botones: copiar la orden, copiar la salida y repetirla. Repetir ejecuta la misma orden en la carpeta actual, y lo que tuvieras a medio escribir vuelve después. Solo se puede con las órdenes de esta sesión (zsh con `blocks`).

## Sugerencias

Al escribir aparece en gris el resto probable: la última orden del historial que empieza igual o, si no hay, el nombre de una orden o un archivo. Aceptarla no la ejecuta. Si usas `zsh-autosuggestions`, se respeta y esta no se activa.

## Colores

**Al escribir**, cada parte dice lo que es: verde, una orden que existe; azul, una carpeta; y cada archivo, el color de su tipo. Además avisa antes de pulsar `↩`:

- rojo: una orden que no existe (solo cuando ya no puede ser el principio de otra), y lo que `rm` va a borrar;
- ámbar: `sudo`, `--force`, `--hard` y un `>` sobre un archivo con contenido, que lo perdería.

**En las salidas** que llegan sin color:

- rutas, con la carpeta más tenue, el archivo según su tipo (código, datos, documentos, imagen y sonido, comprimidos, secundarios) y `:línea:columna`;
- tamaños y duraciones por temperatura, de gris a rojo;
- hashes, UUID e IP, cada uno siempre con su propio tono, para seguirlo entre líneas;
- `#ff8800` sobre ese mismo color;
- errores, avisos y éxitos («0 errors» queda en gris), permisos de `ls -l`, JSON, `clave=valor`, opciones, enlaces y fechas.

Lo que un programa ya colorea no se toca, ni tampoco Claude Code y similares; copiar da el texto original. Con `zsh-syntax-highlighting` o `fast-syntax-highlighting`, la línea de edición la colorean ellos. Los tonos y tipos están en `src/tint.rs`.

## Sesión

Al abrir se recuperan ventanas, pestañas, divisiones y carpetas. No se vuelve a ejecutar ningún comando ni se conserva el texto en pantalla. Si cierras todos los paneles uno a uno, la siguiente vez se empieza de cero.

## Avisos

Si una orden de más de 30 segundos termina mientras estás en otra app, llega una notificación con el resultado; un clic lleva a su panel. Si estás en otra pestaña de Brisa, solo se marca la suya con un punto: verde (bien), rojo (fallo) o ámbar (Claude espera). Sin permiso de notificaciones en Ajustes del Sistema, salta el icono del Dock.

Con Claude Code se avisa al acabar cada turno o al pedir permiso, dure lo que dure, mediante ganchos añadidos con `--settings` a esa sesión. Requiere zsh y `blocks = true`.

## Uso de Claude Code

El pie de la barra lateral muestra el gasto de hoy y los límites del plan; clic o `⌘U` abre el detalle.

- **Gasto**: es el equivalente a precio de API de los tokens del historial local (`~/.claude/projects`, últimos 30 días), no lo que cobra la suscripción. No incluye claude.ai ni otros equipos. Los precios están en `src/usage.rs` y hay que actualizarlos a mano; los modelos sin precio se indican y no suman.
- **Límites** (5 horas y semana): se preguntan a `claude -p /usage`, que no gasta tokens. Se hace al abrir el panel, y si no, solo cuando ha habido uso y como mucho cada 5 minutos (cada 30 si no lo ha habido). Dentro de Brisa, además, Claude Code los comunica al momento por su *status line*, si no tienes ya otra.
- Nada sale del equipo.

## Cómo funciona

- `alacritty_terminal` emula la terminal; un hilo por panel lee el PTY.
- `gpu.rs` dibuja todo con un solo tipo de quad instanciado, y solo cuando algo cambia.
- Una ventana oculta suelta su memoria de dibujo a los 5 segundos.
- `font.rs` rasteriza con CoreText a un atlas compartido por todas las ventanas.
- `assets/zshenv.zsh` sustituye el prompt por una línea de contexto marcada con un hipervínculo OSC 8, que lleva el código de salida y la duración. No modifica tus archivos de zsh.
- `pane.rs` parte la rejilla por esas marcas: dibuja cada comando como un bloque y la línea de edición de zsh en el panel inferior. Autocompletado, historial y `⌃R` son los de zsh.

## Pruebas

```sh
cargo test
cargo build --release --features selftest --target-dir target/selftest
for t in ui session usage suggest menu find notify colors tabs blocks; do python3 tests/$t.py & done; wait
```

## Licencia

[MIT](LICENSE)
