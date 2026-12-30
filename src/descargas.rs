//! Una descarga terminó. Los navegadores escriben con otro nombre y lo cambian al acabar; `curl` y compañía escriben y cierran.

use crate::carpetas::{A_MEDIAS, LLEGA, Vigia, acaba_en, nombre};
use crate::limites::carpeta_de;
use crate::salida::{Fin, aviso, si_cambia};
use rustix::fs::inotify::WatchFlags;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

fn carpeta() -> PathBuf {
    std::env::var_os("OSD_DOWNLOAD_DIR")
        .map_or_else(|| carpeta_de("DOWNLOAD", "Downloads"), PathBuf::from)
}

pub fn vigila() -> Fin {
    let carpeta = carpeta();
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

/// Para la barra: las que van por la mitad. Con alguna en marcha se mide cada segundo; sin ninguna, se espera a que
/// aparezca un archivo.
pub fn vigila_a_medias() -> Fin {
    let carpeta = carpeta();
    if !carpeta.is_dir() {
        return Ok(format!("no existe {}", carpeta.display()));
    }
    let que = LLEGA | WatchFlags::CREATE | WatchFlags::MOVED_FROM | WatchFlags::DELETE;
    let mut vigia = Vigia::nuevo(std::slice::from_ref(&carpeta), que, false)?;
    let (mut van, mut antes): (Vec<AMedias>, _) = (Vec::new(), None);
    let inicio = Instant::now();
    loop {
        let archivos = a_medias(&carpeta);
        let hay = !archivos.is_empty();
        van = medir(&van, archivos, inicio.elapsed().as_secs_f64());
        si_cambia(
            "halves",
            &mut antes,
            van.iter().map(AMedias::json).collect(),
        );
        // Las que alguien dejó a medias hace tiempo podrían seguir, pero no corre prisa.
        let espera = if van.is_empty() { 10 } else { 1 };
        vigia.cambios(hay.then_some(Duration::from_secs(espera)))?;
    }
}

#[derive(Clone, Default, Debug, PartialEq)]
struct AMedias {
    archivo: String,
    bytes: u64,
    /// Por segundo.
    va: f64,
    /// Cuándo creció por última vez, y si hace rato de eso.
    en: f64,
    parada: bool,
}

impl AMedias {
    fn json(&self) -> Value {
        json!({"key": self.archivo, "name": bonito(&self.archivo), "bytes": self.bytes, "speed": self.va as u64, "still": self.parada})
    }
}

/// Los archivos a medias que hay: el nombre, lo que ocupan y hace cuántos segundos se escribió en ellos.
fn a_medias(carpeta: &Path) -> Vec<(String, u64, f64)> {
    let lista = std::fs::read_dir(carpeta).into_iter().flatten().flatten();
    let mut v: Vec<_> = lista
        .filter_map(|e| {
            let n = nombre(&e.path());
            acaba_en(&n, &[".crdownload", ".part", ".opdownload", ".aria2"]).then_some(())?;
            let m = e.metadata().ok().filter(|m| m.is_file())?;
            let hace = SystemTime::now().duration_since(m.modified().ok()?);
            Some((n, m.len(), hace.map_or(0.0, |d| d.as_secs_f64())))
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

fn medir(antes: &[AMedias], archivos: Vec<(String, u64, f64)>, t: f64) -> Vec<AMedias> {
    let una = |(archivo, bytes, hace): (String, u64, f64)| {
        let Some(a) = antes.iter().find(|a| a.archivo == archivo) else {
            // Lo que dejó una descarga cancelada no cuenta.
            return (hace <= 120.0).then(|| AMedias {
                archivo,
                bytes,
                en: t,
                ..Default::default()
            });
        };
        if bytes > a.bytes {
            let v = (bytes - a.bytes) as f64 / (t - a.en).max(0.5);
            let va = if a.va > 0.0 { a.va * 0.6 + v * 0.4 } else { v };
            return Some(AMedias {
                archivo,
                bytes,
                va,
                en: t,
                parada: false,
            });
        }
        let quieta = t - a.en;
        let parada = quieta > 8.0;
        let va = if parada { 0.0 } else { a.va };
        (quieta <= 600.0).then_some(AMedias {
            archivo,
            bytes,
            va,
            en: a.en,
            parada,
        })
    };
    archivos.into_iter().filter_map(una).collect()
}

/// Cómo se llamará, si se sabe: los navegadores a veces aún no lo dicen.
fn bonito(archivo: &str) -> &str {
    let n = archivo.rsplit_once('.').map_or(archivo, |p| p.0);
    let no_dice = ["Unconfirmed", "Sin confirmar", "No confirmado", "."];
    if no_dice.iter().any(|p| n.starts_with(p)) {
        "Descarga"
    } else {
        n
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
    fn una_a_medias_dice_lo_deprisa_que_va() {
        let v = |b, hace| vec![("a.iso.part".to_string(), b, hace)];
        assert!(medir(&[], v(5, 500.0), 0.0).is_empty()); // de una cancelada
        let a = medir(&[], v(1000, 0.0), 0.0);
        assert_eq!(
            (a[0].va, a[0].json()["name"].as_str()),
            (0.0, Some("a.iso"))
        );
        let b = medir(&a, v(3000, 0.0), 1.0);
        assert_eq!(b[0].va, 2000.0);
        let c = medir(&b, v(3000, 3.0), 4.0);
        assert_eq!((c[0].va, c[0].parada), (2000.0, false));
        let d = medir(&c, v(3000, 9.0), 10.0);
        assert_eq!((d[0].va, d[0].parada), (0.0, true));
        assert!(medir(&d, v(3000, 700.0), 700.0).is_empty());
        assert_eq!(bonito("Sin confirmar 1234.crdownload"), "Descarga");
    }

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
