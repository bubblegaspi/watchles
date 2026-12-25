//! Se guardó un fondo en `~/Fondos`: dice la carpeta y el tamaño, y avisa si es pequeño para los monitores (Pixiv enseña sus
//! imágenes reducidas a 1200 px y es fácil guardar esa). Varios a la vez dan un solo aviso. No cuenta lo que solo cambia de
//! nombre o de carpeta, ni lo que descarga la propia galería (`wallhaven-*`).

use crate::carpetas::{A_MEDIAS, Cambio, LLEGA, Vigia, acaba_en, nombre};
use crate::limites::casa;
use crate::salida::{Fin, aviso};
use serde_json::{Value, json};
use std::io::{BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const IMAGENES: [&str; 6] = [".png", ".jpg", ".jpeg", ".webp", ".bmp", ".avif"];
const VIDEOS: [&str; 5] = [".mp4", ".webm", ".mkv", ".mov", ".gif"];
const CALMA: Duration = Duration::from_millis(800);

pub fn vigila() -> Fin {
    let dir = std::env::var_os("OSD_WALL_DIR").filter(|d| !d.is_empty());
    let dir = dir.map_or_else(|| PathBuf::from(casa()).join("Fondos"), PathBuf::from);
    let Ok(dir) = dir.canonicalize() else {
        return Ok(format!("no existe {}", dir.display()));
    };
    let mut vigia = Vigia::nuevo(std::slice::from_ref(&dir), LLEGA, true)?;
    let mut nuevos = Nuevos::default();
    loop {
        let cambios = vigia.cambios((!nuevos.rutas.is_empty()).then_some(CALMA))?;
        if cambios.is_empty() {
            // Un momento de calma: ya no viene nada más.
            if let Some(ev) = evento(&dir, std::mem::take(&mut nuevos.rutas), pantalla) {
                aviso("wallpapers", ev);
            }
        }
        cambios.iter().for_each(|c| nuevos.apuntar(c));
    }
}

#[derive(Default)]
struct Nuevos {
    rutas: Vec<PathBuf>,
    /// Cuándo algo que ya estaba aquí se quitó de su sitio.
    quitado: Option<Instant>,
}

impl Nuevos {
    fn apuntar(&mut self, c: &Cambio) {
        let n = nombre(&c.ruta).to_lowercase();
        if c.salio {
            self.quitado = (!acaba_en(&n, &A_MEDIAS)).then(Instant::now);
        } else if n.starts_with('.')
            || n.starts_with("wallhaven-")
            || !acaba_en(&n, &IMAGENES) && !acaba_en(&n, &VIDEOS)
        {
        } else if c.movido
            && self
                .quitado
                .take_if(|t| t.elapsed() < Duration::from_millis(500))
                .is_some()
        {
            // cambió de nombre o de carpeta
        } else {
            self.rutas.retain(|r| *r != c.ruta);
            self.rutas.push(c.ruta.clone());
        }
    }
}

fn evento(dir: &Path, mut rutas: Vec<PathBuf>, pantalla: fn() -> (f64, f64)) -> Option<Value> {
    rutas.retain(|r| std::fs::metadata(r).is_ok_and(|m| m.is_file() && m.len() > 0));
    let ruta = rutas.last()?;
    let carpeta = ruta
        .parent()?
        .strip_prefix(dir)
        .ok()?
        .to_string_lossy()
        .into_owned();
    let carpeta = if carpeta.is_empty() {
        "Fondos".into()
    } else {
        carpeta
    };
    let texto = ruta.to_string_lossy();
    let mut ev = json!({"id": "wallpaper", "style": "capture", "icon": "\u{f02e9}", "text": "Fondo guardado",
        "subtitle": format!("{carpeta} · Clic para verlo"), "timeout": 4000, "gallery": texto});
    let video = acaba_en(&texto, &VIDEOS);
    if !video {
        ev["image"] = texto.as_ref().into();
    }
    if rutas.len() > 1 {
        ev["text"] = format!("{} fondos guardados", rutas.len()).into();
    } else if let Some((w, h)) = if video { None } else { medida(ruta) } {
        let (pw, ph) = pantalla();
        ev["subtitle"] = format!("{carpeta} · {w} × {h}").into();
        // Habría que estirarlo más de una cuarta parte.
        if (pw / w as f64).max(ph / h as f64) > 1.25 {
            ev["text"] = format!("Fondo pequeño: {w} × {h}").into();
            ev["level"] = "warning".into();
            ev["timeout"] = 6000.into();
            let reducida = w.max(h) == 1200;
            let por = if reducida {
                "Puede ser la versión reducida de Pixiv".into()
            } else {
                format!("{carpeta} · se verá borroso")
            };
            ev["subtitle"] = por.into();
        }
    }
    Some(ev)
}

/// Ancho y alto tal como se ve: una foto puede venir girada.
fn medida(ruta: &Path) -> Option<(usize, usize)> {
    let m = imagesize::size(ruta)
        .ok()
        .filter(|m| m.width > 0 && m.height > 0)?;
    let girada = std::fs::File::open(ruta).ok().and_then(|f| {
        let e = exif::Reader::new()
            .read_from_container(&mut BufReader::new(f))
            .ok()?;
        e.get_field(exif::Tag::Orientation, exif::In::PRIMARY)?
            .value
            .get_uint(0)
    });
    Some(if girada.is_some_and(|g| (5..=8).contains(&g)) {
        (m.height, m.width)
    } else {
        (m.width, m.height)
    })
}

/// El monitor más grande, preguntando a Hyprland.
fn pantalla() -> (f64, f64) {
    let preguntar = || {
        let firma = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
        let mut s = UnixStream::connect(
            crate::limites::sesion()
                .join("hypr")
                .join(firma)
                .join(".socket.sock"),
        )
        .ok()?;
        s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
        s.write_all(b"j/monitors").ok()?;
        let mut t = Vec::new();
        s.read_to_end(&mut t).ok()?;
        mayor(&serde_json::from_slice(&t).ok()?)
    };
    preguntar().unwrap_or((1920.0, 1080.0))
}

fn mayor(monitores: &Value) -> Option<(f64, f64)> {
    let medidas = monitores
        .as_array()?
        .iter()
        .filter_map(|m| Some((m["width"].as_f64()?, m["height"].as_f64()?)));
    medidas.max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Un BMP vacío: basta su cabecera.
    fn bmp(ruta: &Path, w: i32, h: i32) {
        let mut b = vec![0u8; 54];
        b[..2].copy_from_slice(b"BM");
        b[14] = 40;
        b[18..22].copy_from_slice(&w.to_le_bytes());
        b[22..26].copy_from_slice(&h.to_le_bytes());
        std::fs::write(ruta, b).unwrap();
    }

    #[test]
    fn dice_la_medida_y_avisa_si_es_pequeno() {
        let d = crate::carpetas::pruebas::carpeta("fondos");
        std::fs::create_dir(d.join("Ai")).unwrap();
        let con = |n: &str, w, h| {
            bmp(&d.join(n), w, h);
            evento(&d, vec![d.join(n)], || (1920.0, 1080.0)).unwrap()
        };
        assert_eq!(con("Ai/a.bmp", 3840, 2160)["subtitle"], "Ai · 3840 × 2160");
        let e = con("b.bmp", 1200, 675);
        assert_eq!(
            (e["level"].as_str(), e["subtitle"].as_str()),
            (
                Some("warning"),
                Some("Puede ser la versión reducida de Pixiv")
            )
        );
        assert_eq!(
            con("c.bmp", 800, 600)["subtitle"],
            "Fondos · se verá borroso"
        );
        let e = evento(
            &d,
            vec![d.join("b.bmp"), d.join("c.bmp"), d.join("borrado.png")],
            || (1.0, 1.0),
        )
        .unwrap();
        assert_eq!(e["text"], "2 fondos guardados");
        assert!(evento(&d, vec![d.join("borrado.png")], || (1.0, 1.0)).is_none());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn mover_o_renombrar_dentro_no_cuenta() {
        let c = |r: &str, salio, movido| Cambio {
            ruta: r.into(),
            salio,
            movido,
        };
        let mut n = Nuevos::default();
        n.apuntar(&c("/f/a.png", true, false));
        n.apuntar(&c("/f/b.png", false, true));
        assert!(n.rutas.is_empty());
        n.apuntar(&c("/f/c.png", false, true)); // este sí viene de fuera
        n.apuntar(&c("/f/d.png.part", true, false));
        n.apuntar(&c("/f/d.png", false, true)); // una descarga que acaba
        n.apuntar(&c("/f/d.png", false, false));
        for no in ["/f/wallhaven-1.png", "/f/.x.png", "/f/x.txt"] {
            n.apuntar(&c(no, false, false));
        }
        assert_eq!(n.rutas, [PathBuf::from("/f/c.png"), "/f/d.png".into()]);
    }

    #[test]
    fn el_monitor_mas_grande() {
        let m = json!([{"width": 1920, "height": 1080}, {"width": 2560, "height": 1440}, {"x": 1}]);
        assert_eq!(mayor(&m), Some((2560.0, 1440.0)));
        assert_eq!(mayor(&json!([])), None);
    }
}
