//! Desde cuándo avisar: `limits.*` de los ajustes de la shell, o una variable de entorno, o el valor de siempre.
//! El archivo se vuelve a leer solo cuando cambia.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

static LEIDO: Mutex<Option<(SystemTime, Value)>> = Mutex::new(None);

pub fn limite(clave: &str, variable: &str, normal: f64) -> f64 {
    let ruta = PathBuf::from(casa()).join(".config/osd-settings.json");
    let mut leido = LEIDO.lock().unwrap_or_else(|e| e.into_inner());
    match std::fs::metadata(&ruta).and_then(|m| m.modified()) {
        Err(_) => *leido = None,
        Ok(cuando) if leido.as_ref().is_none_or(|l| l.0 != cuando) => {
            // A medio escribir: se queda con lo último que se entendió.
            if let Some(v) = std::fs::read(&ruta)
                .ok()
                .and_then(|t| serde_json::from_slice::<Value>(&t).ok())
            {
                *leido = Some((cuando, v["limits"].clone()));
            }
        }
        Ok(_) => {}
    }
    elegir(
        leido.as_ref().map(|l| &l.1[clave]),
        std::env::var(variable).ok().as_deref(),
        normal,
    )
}

fn elegir(ajuste: Option<&Value>, variable: Option<&str>, normal: f64) -> f64 {
    let vale = |v: &f64| v.is_finite() && *v > 0.0;
    ajuste
        .and_then(Value::as_f64)
        .filter(vale)
        .or_else(|| variable?.trim().parse().ok().filter(vale))
        .unwrap_or(normal)
}

pub fn casa() -> String {
    std::env::var("HOME").unwrap_or_else(|_| "/".into())
}

/// Una carpeta del usuario («PICTURES», «VIDEOS», «DOWNLOAD»), como la diga `user-dirs.dirs`; si no dice nada, `si_no`
/// en casa.
pub fn carpeta_de(cual: &str, si_no: &str) -> PathBuf {
    let casa = PathBuf::from(casa());
    let config =
        std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| casa.join(".config"), PathBuf::from);
    let texto = std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    de_user_dirs(&texto, cual, &casa).unwrap_or_else(|| casa.join(si_no))
}

/// La línea `XDG_<cual>_DIR="$HOME/…"`. Solo valen las rutas enteras, y la casa sola quiere decir que no hay.
fn de_user_dirs(texto: &str, cual: &str, casa: &Path) -> Option<PathBuf> {
    let clave = format!("XDG_{cual}_DIR=");
    let valor = texto
        .lines()
        .rev()
        .find_map(|l| l.trim().strip_prefix(&clave))?
        .trim_matches('"');
    let ruta = match valor.strip_prefix("$HOME") {
        Some(resto) => casa.join(resto.trim_start_matches('/')),
        None => PathBuf::from(valor),
    };
    (ruta.is_absolute() && ruta != casa).then_some(ruta)
}

/// La carpeta de la sesión, donde van los archivos que no sobreviven a un reinicio.
pub fn sesion() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(|| "/tmp".into(), PathBuf::from)
}

/// Un programa de la carpeta `bin` de la shell.
pub fn ayudante(nombre: &str) -> PathBuf {
    let shell = std::env::var_os("WATCHLES_SHELL").map(PathBuf::from);
    shell
        .unwrap_or_else(|| PathBuf::from(casa()).join(".config/quickshell"))
        .join("bin")
        .join(nombre)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use serde_json::json;

    #[test]
    fn las_carpetas_salen_de_user_dirs() {
        let casa = Path::new("/home/x");
        let texto = "XDG_PICTURES_DIR=\"$HOME/Fotos\"\nXDG_VIDEOS_DIR=\"/mnt/v\"\nXDG_MUSIC_DIR=\"$HOME/\"\n";
        let de = |cual| de_user_dirs(texto, cual, casa);
        assert_eq!(de("PICTURES"), Some("/home/x/Fotos".into()));
        assert_eq!(de("VIDEOS"), Some("/mnt/v".into()));
        assert_eq!((de("MUSIC"), de("DOWNLOAD")), (None, None));
    }

    #[test]
    fn manda_el_ajuste_luego_la_variable_y_luego_lo_normal() {
        assert_eq!(elegir(Some(&json!(80)), Some("70"), 90.0), 80.0);
        assert_eq!(elegir(Some(&Value::Null), Some("70"), 90.0), 70.0);
        assert_eq!(elegir(None, None, 90.0), 90.0);
        for malo in [json!(0), json!(-3), json!(true), json!("80")] {
            assert_eq!(elegir(Some(&malo), None, 90.0), 90.0);
        }
        assert_eq!(elegir(None, Some("nan"), 90.0), 90.0);
        assert_eq!(elegir(None, Some("mucho"), 90.0), 90.0);
    }
}
