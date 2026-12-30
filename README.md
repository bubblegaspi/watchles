# watchles

Un solo programa, sin ventana, que vigila el equipo y se lo cuenta a una shell, una línea por novedad: volumen, micrófono,
música, red, procesador, gráfica, baterías, USB, descargas, capturas y más. Gasta unos 30 MB (26 son la biblioteca de
NVIDIA) y un 0,2 % de un núcleo.

*A small Linux daemon that watches the system and reports it to a desktop shell, one line per event. Messages are in
Spanish.*

Lo usa [irishell](https://github.com/bubblegaspi/irishell), que lo arranca solo; vale cualquier programa que lea líneas.

## Qué dice

Una línea por novedad, en la salida estándar:

| línea | qué es |
|---|---|
| `volume {"id":"volume",…}` | un aviso de esa fuente; JSON con `id`, `icon`, `text`, `subtitle`, `value`, `timeout`… |
| `sys cpu=3 mem=6.1 ip=… temp=48 rx=… tx=…` | datos de la barra, cada 2 s |
| `gpu gpu=12 used=900 total=8192 temp=45` | tarjeta NVIDIA, cada 2 s (sin tarjeta, no sale) |
| `caps 0` | Bloq Mayús |
| `sessions {"sessions":[…]}` | sesiones de Claude Code abiertas |
| `- usb retry motivo` / `+ usb` | una fuente falló y se reintenta (de 1 a 30 s) / ya funciona |
| `- media done motivo` | aquí no hace falta: no se reintenta |

Con `--barra` no da avisos, solo cuenta cómo está todo. Es lo que irishell usa para su barra.
Con `--barra --avisos` hace las dos cosas a la vez: así lo arranca irishell cuando nadie más da los avisos.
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
| `mouse_battery` | `raton.rs` | un ayudante, `peripherals` (abajo), cada 2 min |
| `usb` | `usb.rs` | udev |
| `capture`, `downloads`, `wallpapers`, `theme`, `claude` | `capturas.rs`, `descargas.rs`, `fondos.rs`, `tema.rs`, `claude.rs` | carpetas vigiladas (`carpetas.rs`) |

Los límites (batería, temperatura, uso) son los de `~/.config/osd-settings.json`, en `limits`, si existe.

Las capturas, los vídeos y las descargas se buscan en las carpetas de `~/.config/user-dirs.dirs` (`Screenshots` dentro de
la de imágenes). Se cambian con `OSD_CAPTURE_DIRS` y `OSD_DOWNLOAD_DIR`, y los fondos (`~/Fondos`) con `OSD_WALL_DIR`. Lo que
no exista no se vigila.

## Ayudantes (opcionales)

Se buscan en `bin/` dentro de la carpeta `WATCHLES_SHELL` (`~/.config/quickshell` si no se dice). Sin ellos, todo lo demás
funciona igual.

| ayudante | para qué |
|---|---|
| `peripherals status` | la batería de un ratón inalámbrico: `{"mouse": {"ok": true, "battery": 80, "charging": false}}` |
| `volume-login` | se llama cuando aparece una salida de audio, para ponerle su volumen |

El estado de un teclado (`cable`, `enlazado`, `perdido` o `receptor`) se lee de `$XDG_RUNTIME_DIR/teclado-estado`, si algo
lo escribe.

## Hace falta

Linux con PipeWire o PulseAudio (`libpulse`), `udev` y, para lo que corresponda, BlueZ, Hyprland, un reproductor con MPRIS,
`ffmpeg` (miniatura de las grabaciones) y una gráfica NVIDIA (sin ella no salen sus datos). Para compilar, Rust.

## Compilar, instalar y probar

    git clone https://github.com/bubblegaspi/watchles
    cd watchles
    cargo build --release
    install -Dm755 target/release/watchles ~/.local/bin/watchles

    cargo test --release
    watchles --lista            # las fuentes que dan avisos
    watchles volume usb         # solo esas, para ver qué dicen
    watchles --barra            # lo que se le cuenta a la barra

No arrancar otro con la fuente `claude` mientras otro está en marcha con ella: los dos se quitarían los avisos.

## Licencia

MIT.
