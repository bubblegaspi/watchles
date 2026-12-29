# watchles

Un solo programa, sin ventana, que vigila el equipo y se lo cuenta a la shell de Quickshell (`~/.config/quickshell`).
Sustituye a 59 procesos de bash y Python: gasta unos 30 MB (26 son la biblioteca de NVIDIA) y un 0,2 % de un núcleo.

La shell lo arranca sola (`components/Watch.qml`) y se cierra con ella.

## Qué dice

Una línea por novedad, en la salida estándar:

| línea | qué es |
|---|---|
| `volume {"id":"volume",…}` | un aviso de esa fuente; los campos están en el README de la shell |
| `sys cpu=3 mem=6.1 ip=… temp=48 rx=… tx=…` | datos de la barra, cada 2 s |
| `gpu gpu=12 used=900 total=8192 temp=45` | tarjeta NVIDIA, cada 2 s (sin tarjeta, no sale) |
| `caps 0` | Bloq Mayús |
| `sessions {"sessions":[…]}` | sesiones de Claude Code abiertas |
| `- usb retry motivo` / `+ usb` | una fuente falló y se reintenta (de 1 a 30 s) / ya funciona |
| `- media done motivo` | aquí no hace falta: no se reintenta |

Con `--barra` no da avisos, solo cuenta cómo está todo. Lo usa irishell (`~/Proyectos/irishell`), que lo arranca aparte.
Con `--barra --avisos` hace las dos cosas a la vez: así lo arranca irishell cuando la shell de Quickshell no está.
Además de `sys`, `gpu`, `caps` y `sessions`, `--barra` cuenta:

| línea | qué es |
|---|---|
| `sound {"sink":{"id","name","volume","muted"},"mic":{…,"used"}}` | la salida y el micrófono, y si alguien lo usa |
| `bt [{"mac","name","level","icon"}]` | aparatos Bluetooth conectados que dicen su batería |
| `mouse {"level","charging"}`, `keyboard enlazado` | el ratón ATK y el teclado AJAZZ |
| `recorder {"pid","since"}` | lo que está grabando la pantalla |
| `halves [{"key","name","bytes","speed","still"}]` | descargas a medias |

## Fuentes

| fuente | archivo | de dónde sale |
|---|---|---|
| `volume`, `mic`, `audio_output` | `sonido.rs` | PipeWire, como `pactl` |
| `locks` | `luces.rs` | las luces del teclado |
| `system`, `temperature` | `sistema.rs`, `gpu.rs`, `procesos.rs` | `/proc`, `/sys` y NVML |
| `media` | `musica.rs` | MPRIS (`OSD_MEDIA_IGNORE`: los que no cuentan) |
| `bluetooth`, `bt_battery` | `bluetooth.rs` | BlueZ |
| `mouse_battery` | `raton.rs` | `bin/peripherals` de la shell, cada 2 min |
| `usb` | `usb.rs` | udev |
| `capture`, `downloads`, `wallpapers`, `theme`, `claude` | `capturas.rs`, `descargas.rs`, `fondos.rs`, `tema.rs`, `claude.rs` | carpetas vigiladas (`carpetas.rs`) |

Los límites (batería, temperatura, uso) son los de Ajustes → Límites (`~/.config/osd-settings.json`).
Solo arranca otros programas en tres momentos: `ffmpeg` al guardar una grabación, `bin/volume-login` cuando aparece una
salida de audio y `bin/peripherals` para la batería del ratón.

## Compilar, instalar y probar

    cargo build --release
    install -Dm755 target/release/watchles ~/.local/bin/watchles     # y recargar la shell

    cargo test --release
    watchles --lista            # las fuentes que dan avisos
    watchles volume usb         # solo esas, para ver qué dicen
    watchles --barra            # lo que se le cuenta a irishell

No arrancar otro con la fuente `claude` mientras la shell está abierta: los dos se quitarían los avisos.
