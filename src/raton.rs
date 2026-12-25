//! Al ratón ATK le queda poca batería. Hablar con él es cosa de `bin/peripherals`, que ya sabe su idioma: aquí se le pregunta
//! cada dos minutos.

use crate::limites::{ayudante, limite};
use crate::salida::{Fin, aviso};
use serde_json::{Value, json};
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CADA: Duration = Duration::from_secs(120);

pub fn vigila() -> Fin {
    let programa = ayudante("peripherals");
    if !programa.exists() {
        return Ok(format!("no está {}", programa.display()));
    }
    let mut poca = Poca::default();
    loop {
        let dicho = salida_de(
            Command::new(&programa).arg("status").stdin(Stdio::null()),
            Duration::from_secs(20),
        );
        if let Some((pct, cargando)) = dicho.as_deref().and_then(leer)
            && poca.suena(
                pct,
                limite("mouseBattery", "OSD_MOUSE_BATTERY_LIMIT", 20.0),
                cargando,
            )
        {
            aviso(
                "mouse_battery",
                evento("mousebat", "\u{f037d}", "Mouse", pct),
            );
        }
        std::thread::sleep(CADA);
    }
}

/// (porcentaje, cargando), o nada mientras el ratón no contesta (dormido o desenchufado).
fn leer(dicho: &str) -> Option<(f64, bool)> {
    let r = &serde_json::from_str::<Value>(dicho).ok()?["mouse"];
    (r["ok"] == true).then_some(())?;
    Some((r["battery"].as_f64()?, r["charging"].as_bool()?))
}

/// Avisa una vez, y otra solo después de cargarse 10 puntos por encima del límite.
#[derive(Default)]
pub struct Poca(bool);

impl Poca {
    pub fn suena(&mut self, pct: f64, limite: f64, cargando: bool) -> bool {
        if cargando || pct > limite + 10.0 {
            self.0 = false;
        } else if pct <= limite && !self.0 {
            self.0 = true;
            return true;
        }
        false
    }
}

pub fn evento(id: &str, icono: &str, quien: &str, pct: f64) -> Value {
    let casi = pct <= 10.0;
    json!({"id": id, "style": "battery", "icon": icono, "text": if casi { "Casi sin batería" } else { "Batería baja" },
        "subtitle": quien, "value": pct / 100.0, "level": if casi { "critical" } else { "warning" }, "timeout": 2500})
}

/// Lo que escribe un programa, si termina bien antes de `plazo`; si no, se para.
pub fn salida_de(orden: &mut Command, plazo: Duration) -> Option<String> {
    let mut hijo = orden
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut sale = hijo.stdout.take()?;
    let lector = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = sale.read_to_end(&mut b);
        b
    });
    let desde = Instant::now();
    let bien = loop {
        match hijo.try_wait() {
            Ok(Some(e)) => break e.success(),
            Ok(None) if desde.elapsed() < plazo => std::thread::sleep(Duration::from_millis(15)),
            _ => {
                let _ = hijo.kill();
                let _ = hijo.wait();
                return None;
            }
        }
    };
    let b = lector.join().ok()?;
    bien.then(|| String::from_utf8_lossy(&b).into_owned())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn entiende_lo_que_dice_el_raton() {
        assert_eq!(
            leer(r#"{"mouse": {"ok": true, "battery": 18, "charging": false, "mv": 3700}}"#),
            Some((18.0, false))
        );
        assert_eq!(
            leer(r#"{"mouse": {"ok": false, "error": "dormido"}}"#),
            None
        );
        assert_eq!(leer(r#"{"error": "x"}"#), None);
        assert_eq!(leer(""), None);
    }

    #[test]
    fn avisa_una_vez_hasta_que_se_carga() {
        let mut p = Poca::default();
        assert!(!p.suena(21.0, 20.0, false));
        assert!(p.suena(20.0, 20.0, false));
        assert!(!p.suena(15.0, 20.0, false));
        assert!(!p.suena(25.0, 20.0, false));
        assert!(!p.suena(19.0, 20.0, false));
        assert!(!p.suena(19.0, 20.0, true));
        assert!(p.suena(19.0, 20.0, false));
        assert_eq!(evento("a", "", "Mouse", 9.0)["level"], "critical");
    }

    #[test]
    fn un_programa_que_no_termina_se_para() {
        let sh = |c: &str| {
            salida_de(
                Command::new("sh").args(["-c", c]),
                Duration::from_millis(300),
            )
        };
        assert_eq!(sh("echo hola").as_deref(), Some("hola\n"));
        assert_eq!(sh("echo hola; exit 3"), None);
        let t = Instant::now();
        assert_eq!(sh("exec sleep 5"), None);
        assert!(t.elapsed() < Duration::from_secs(2));
        assert_eq!(salida_de(&mut Command::new("/no/existe"), CADA), None);
    }
}
