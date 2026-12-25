//! Bloq Mayús y Bloq Num. Las luces del teclado no avisan de sus cambios, así que se miran cada 150 ms; los archivos quedan
//! abiertos para que mirar cueste casi nada.

use crate::salida::{Fin, aviso, linea};
use serde_json::{Value, json};
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::time::{Duration, Instant};

const CADA: Duration = Duration::from_millis(150);
const TECLADOS: Duration = Duration::from_secs(3); // por si se enchufa otro

struct Luz {
    clave: &'static str,
    archivos: Vec<File>,
}

impl Luz {
    fn buscar(&mut self) {
        self.archivos = abrir(Path::new("/sys/class/leds"), self.clave);
    }

    /// Encendida en algún teclado. `None` si alguno se desenchufó.
    fn encendida(&self) -> Option<bool> {
        let mut b = [0u8; 8];
        let mut si = false;
        for a in &self.archivos {
            let n = a.read_at(&mut b, 0).ok()?;
            si |= b[..n].iter().any(|c| (b'1'..=b'9').contains(c));
        }
        Some(si)
    }
}

fn abrir(carpeta: &Path, clave: &str) -> Vec<File> {
    let fin = format!("::{clave}");
    let Ok(lista) = std::fs::read_dir(carpeta) else {
        return Vec::new();
    };
    lista
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(&fin))
        .filter_map(|e| File::open(e.path().join("brightness")).ok())
        .collect()
}

pub fn vigila() -> Fin {
    let mut luces = ["capslock", "numlock"].map(|clave| Luz {
        clave,
        archivos: Vec::new(),
    });
    let mut antes: [Option<bool>; 2] = [None, None];
    let mut buscado: Option<Instant> = None;
    loop {
        if buscado.is_none_or(|b| b.elapsed() >= TECLADOS) {
            luces.iter_mut().for_each(Luz::buscar);
            buscado = Some(Instant::now());
        }
        for (luz, antes) in luces.iter().zip(&mut antes) {
            let Some(ahora) = luz.encendida() else {
                buscado = None;
                continue;
            };
            if *antes == Some(ahora) {
                continue;
            }
            if luz.clave == "capslock" {
                linea("caps", if ahora { "1" } else { "0" });
            }
            if antes.replace(ahora).is_some() {
                aviso("locks", evento(luz.clave, ahora));
            }
        }
        std::thread::sleep(CADA);
    }
}

fn evento(clave: &str, si: bool) -> Value {
    let (icono, nombre) = if clave == "capslock" {
        ("\u{f030e}", "Bloq Mayús")
    } else {
        ("\u{f03a0}", "Bloq Num")
    };
    json!({"id": clave, "style": "locks", "lock": clave.trim_end_matches("lock"), "icon": icono,
        "text": format!("{nombre} {}", if si { "activado" } else { "desactivado" }), "muted": !si, "timeout": 1000})
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn basta_con_un_teclado_encendido() {
        let d = std::env::temp_dir().join(format!("watchles-luces-{}", std::process::id()));
        for (t, v) in [
            ("input1::capslock", "0\n"),
            ("input2::capslock", "1\n"),
            ("input1::numlock", "0\n"),
        ] {
            std::fs::create_dir_all(d.join(t)).unwrap();
            std::fs::write(d.join(t).join("brightness"), v).unwrap();
        }
        let luz = |clave| Luz {
            clave,
            archivos: abrir(&d, clave),
        };
        assert_eq!(luz("capslock").archivos.len(), 2);
        assert_eq!(luz("capslock").encendida(), Some(true));
        assert_eq!(luz("numlock").encendida(), Some(false));
        assert_eq!(luz("scrolllock").encendida(), Some(false));
        // el archivo abierto ve el cambio
        let mayus = luz("capslock");
        std::fs::write(d.join("input2::capslock/brightness"), "0\n").unwrap();
        assert_eq!(mayus.encendida(), Some(false));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn el_aviso_dice_cual_y_como() {
        let e = evento("capslock", false);
        assert_eq!(
            (e["lock"].as_str(), e["text"].as_str()),
            (Some("caps"), Some("Bloq Mayús desactivado"))
        );
        assert_eq!(e["muted"], true);
    }
}
