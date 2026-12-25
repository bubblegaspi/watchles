//! Una descarga terminó. Los navegadores escriben con otro nombre y lo cambian al acabar; `curl` y compañía escriben y cierran.

use crate::carpetas::{A_MEDIAS, LLEGA, Vigia, acaba_en, nombre};
use crate::limites::casa;
use crate::salida::{Fin, aviso};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub fn vigila() -> Fin {
    let carpeta = std::env::var_os("OSD_DOWNLOAD_DIR")
        .map_or_else(|| PathBuf::from(casa()).join("Descargas"), PathBuf::from);
    if !carpeta.is_dir() {
        return Ok(format!("no existe {}", carpeta.display()));
    }
    let mut vigia = Vigia::nuevo(&[carpeta], LLEGA, false)?;
    let mut vistas = Vistas::default();
    loop {
        for c in vigia.cambios(None)? {
            if let Some(ev) = vistas.mirar(&c.ruta) {
                aviso("downloads", ev);
            }
        }
    }
}

/// Una misma descarga puede dar dos señales seguidas (se cierra y cambia de nombre).
#[derive(Default)]
struct Vistas(HashMap<PathBuf, Instant>);

impl Vistas {
    fn mirar(&mut self, ruta: &Path) -> Option<Value> {
        let n = nombre(ruta);
        let datos = std::fs::metadata(ruta).ok()?;
        // Firefox pone primero un archivo vacío y encima el de verdad.
        if n.starts_with('.') || acaba_en(&n, &A_MEDIAS) || !datos.is_file() || datos.len() == 0 {
            return None;
        }
        self.0.retain(|_, t| t.elapsed() < Duration::from_secs(3));
        self.0
            .insert(ruta.to_path_buf(), Instant::now())
            .is_none()
            .then(|| evento(&n, datos.len()))
    }
}

fn evento(nombre: &str, bytes: u64) -> Value {
    let ext = Path::new(nombre)
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_uppercase();
    let ext = if ext.chars().count() <= 5 && ext.chars().all(char::is_alphanumeric) {
        ext
    } else {
        String::new()
    };
    json!({"id": "download", "style": "download", "file": nombre, "ext": ext, "icon": "\u{f01da}",
        "text": "Descarga terminada", "subtitle": format!("Descarga terminada · {}", tamano(bytes)), "timeout": 2200})
}

fn tamano(bytes: u64) -> String {
    let (mut n, mut u) = (bytes as f64, 0);
    while n >= 1024.0 && u < 3 {
        n /= 1024.0;
        u += 1;
    }
    let unidad = ["B", "KB", "MB", "GB"][u];
    if u == 0 || n >= 10.0 {
        format!("{n:.0} {unidad}")
    } else {
        format!("{} {unidad}", crate::sistema::coma(n))
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn dice_el_tamano_como_se_lee() {
        for (b, s) in [
            (0, "0 B"),
            (900, "900 B"),
            (1536, "1,5 KB"),
            (20 << 20, "20 MB"),
            (5 << 40, "5120 GB"),
        ] {
            assert_eq!(tamano(b), s);
        }
    }

    #[test]
    fn solo_descargas_terminadas_y_una_vez() {
        let d = crate::carpetas::pruebas::carpeta("descargas");
        let mut v = Vistas::default();
        let mut con = |n: &str, t: &str| {
            std::fs::write(d.join(n), t).unwrap();
            v.mirar(&d.join(n))
        };
        assert!(con("a.zip.part", "x").is_none());
        assert!(con(".oculto", "x").is_none());
        assert!(con("vacio.zip", "").is_none());
        let e = con("Foto de ñandú.tar.gz", "xx").unwrap();
        assert_eq!(
            (e["ext"].as_str(), e["file"].as_str()),
            (Some("GZ"), Some("Foto de ñandú.tar.gz"))
        );
        assert!(con("Foto de ñandú.tar.gz", "xx").is_none());
        assert_eq!(con("sin extension", "x").unwrap()["ext"], "");
        assert_eq!(con("v1.2 final", "x").unwrap()["ext"], "");
        assert!(v.mirar(&d.join("no está")).is_none());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
