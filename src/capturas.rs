//! Capturas y grabaciones guardadas, y cuándo empieza o termina de grabarse la pantalla.

use crate::carpetas::{LLEGA, Vigia, acaba_en};
use crate::limites::{carpeta_de, sesion};
use crate::procesos;
use crate::salida::{Fin, aviso};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

const IMAGENES: [&str; 4] = [".png", ".jpg", ".jpeg", ".webp"];
const VIDEOS: [&str; 4] = [".mp4", ".mkv", ".webm", ".mov"];
/// El nombre de un proceso se corta a 15 letras.
const GRABADORES: [&str; 3] = ["wf-recorder", "wl-screenrec", "gpu-screen-reco"];
const CADA: Duration = Duration::from_secs(1);

pub fn vigila() -> Fin {
    let dirs: Vec<PathBuf> = match std::env::var("OSD_CAPTURE_DIRS") {
        Ok(v) => v.split(':').map(PathBuf::from).collect(),
        Err(_) => vec![
            carpeta_de("PICTURES", "Pictures").join("Screenshots"),
            carpeta_de("VIDEOS", "Videos"),
        ],
    };
    let dirs: Vec<PathBuf> = dirs.into_iter().filter(|d| d.is_dir()).collect();
    let mut vigia = if dirs.is_empty() {
        None
    } else {
        Some(Vigia::nuevo(&dirs, LLEGA, false)?)
    };
    let mut grabadores = Grabadores::default();
    let mut grababa = grabadores.alguno();
    let mut mirado = Instant::now();
    loop {
        let falta = CADA.saturating_sub(mirado.elapsed());
        match &mut vigia {
            None => std::thread::sleep(falta),
            Some(v) => {
                for c in v.cambios(Some(falta))? {
                    std::thread::sleep(Duration::from_millis(200));
                    if std::fs::metadata(&c.ruta).is_ok_and(|m| m.len() > 0) {
                        guardado(&c.ruta)
                            .into_iter()
                            .for_each(|ev| aviso("capture", ev));
                    }
                }
            }
        }
        if mirado.elapsed() < CADA {
            continue;
        }
        mirado = Instant::now();
        let graba = grabadores.alguno();
        if graba != grababa {
            let (icono, texto) = if graba {
                ("\u{f044a}", "Grabando pantalla")
            } else {
                ("\u{f04db}", "Grabación detenida")
            };
            aviso(
                "capture",
                json!({"id": "capture", "icon": icono, "text": texto, "timeout": 1500}),
            );
            grababa = graba;
        }
    }
}

/// Solo se mira el nombre de los procesos nuevos.
#[derive(Default)]
struct Grabadores(HashMap<u32, bool>);

impl Grabadores {
    fn alguno(&mut self) -> bool {
        let mut ahora = HashMap::with_capacity(self.0.len() + 16);
        for p in procesos::numeros() {
            let es = self.0.get(&p).copied();
            let es =
                es.or_else(|| procesos::nombre_corto(p).map(|n| GRABADORES.contains(&n.as_str())));
            if let Some(es) = es {
                ahora.insert(p, es);
            }
        }
        self.0 = ahora;
        self.0.values().any(|es| *es)
    }
}

fn guardado(ruta: &Path) -> Option<Value> {
    let texto = ruta.to_string_lossy();
    if acaba_en(&texto, &IMAGENES) {
        return Some(
            json!({"id": "capture", "icon": "\u{f0100}", "text": "Captura guardada",
            "subtitle": "Clic para editarla", "timeout": 5000, "style": "capture", "image": texto, "edit": texto}),
        );
    }
    if !acaba_en(&texto, &VIDEOS) {
        return None;
    }
    let segundos = duracion(ruta);
    let sub = segundos.map_or("Clic para abrir la carpeta".into(), |s| {
        format!("{} · Clic para abrir", reloj(s))
    });
    let mut ev = json!({"id": "capture", "icon": "\u{f0567}", "text": "Grabación guardada", "subtitle": sub, "timeout": 3500,
        "open": ruta.parent().unwrap_or(ruta).to_string_lossy(), "style": "capture", "video": true});
    if let Some(foto) = fotograma(ruta, segundos.unwrap_or(0)) {
        ev["image"] = foto.to_string_lossy().into();
    }
    Some(ev)
}

fn reloj(s: u64) -> String {
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

fn duracion(ruta: &Path) -> Option<u64> {
    let mut o = Command::new("ffprobe");
    o.args([
        "-v",
        "error",
        "-show_entries",
        "format=duration",
        "-of",
        "csv=p=0",
    ])
    .arg(ruta);
    let s: f64 = correr(o)?.trim().parse().ok()?;
    s.is_finite().then_some(s.round().max(0.0) as u64)
}

/// Una imagen de la grabación. Cada una con otro nombre, o el aviso seguiría enseñando la anterior; la vieja se borra.
fn fotograma(ruta: &Path, segundos: u64) -> Option<PathBuf> {
    let carpeta = sesion();
    for e in std::fs::read_dir(&carpeta).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with("osd-capture-") && n.ends_with(".jpg") {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let ahora = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let foto = carpeta.join(format!("osd-capture-{ahora}.jpg"));
    let mut o = Command::new("ffmpeg");
    o.args([
        "-v",
        "error",
        "-y",
        "-ss",
        if segundos > 2 { "1" } else { "0" },
        "-i",
    ])
    .arg(ruta);
    correr(o.args(["-frames:v", "1", "-vf", "scale=480:-2"]).arg(&foto));
    foto.exists().then_some(foto)
}

/// Lo que escribe un programa, si termina bien y antes de 4 segundos.
fn correr(mut o: impl std::borrow::BorrowMut<Command>) -> Option<String> {
    crate::raton::salida_de(o.borrow_mut().stdin(Stdio::null()), Duration::from_secs(4))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_reloj_pone_horas_solo_si_hacen_falta() {
        assert_eq!(
            [reloj(4), reloj(84), reloj(3725)],
            ["0:04", "1:24", "1:02:05"]
        );
    }

    #[test]
    fn una_captura_se_puede_editar_y_lo_demas_no_avisa() {
        let e = guardado(Path::new("/x/Captura.PNG")).unwrap();
        assert_eq!(e["edit"], "/x/Captura.PNG");
        assert!(guardado(Path::new("/x/notas.txt")).is_none());
        let e = guardado(Path::new("/x/no existe.mp4")).unwrap();
        assert_eq!(
            (e["open"].as_str(), e["subtitle"].as_str()),
            (Some("/x"), Some("Clic para abrir la carpeta"))
        );
        assert!(e.get("image").is_none());
    }

    #[test]
    fn no_hay_nadie_grabando_en_las_pruebas_de_nombres() {
        let mut g = Grabadores::default();
        g.alguno();
        assert_eq!(g.0.get(&std::process::id()), Some(&false));
    }
}
