//! Claude Code: cuándo termina o necesita algo (`bin/claude-notify` deja un archivo por aviso), y qué sesiones hay abiertas.

use crate::carpetas::{LLEGA, Vigia, nombre};
use crate::limites::{casa, sesion};
use crate::procesos;
use crate::salida::{Fin, aviso, linea};
use rustix::fs::inotify::WatchFlags;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Su mascota: X = naranja, e = los ojos.
const DIBUJO: [&str; 7] = [
    "..XXXXXXXX..",
    "..XXXXXXXX..",
    "..XeXXXXeX..",
    "XXXeXXXXeXXX",
    "XXXXXXXXXXXX",
    "..XXXXXXXX..",
    "..X.X..X.X..",
];

pub fn vigila_avisos() -> Fin {
    let carpeta = sesion().join("osd-claude");
    std::fs::create_dir_all(&carpeta).map_err(|e| e.to_string())?;
    // Lo que quedó de cuando la shell no estaba ya es viejo.
    for e in std::fs::read_dir(&carpeta).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.ends_with(".json") || n.starts_with('.') {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let mut vigia = Vigia::nuevo(&[carpeta], WatchFlags::MOVED_TO, false)?;
    loop {
        for c in vigia.cambios(None)? {
            let Some(d) = std::fs::read(&c.ruta)
                .ok()
                .and_then(|t| serde_json::from_slice::<Value>(&t).ok())
            else {
                continue;
            };
            let _ = std::fs::remove_file(&c.ruta);
            aviso("claude", evento(&d));
        }
    }
}

fn evento(d: &Value) -> Value {
    let mut ev = json!({"id": "claude", "style": "claude", "ask": d["ask"] == true, "pixels": DIBUJO, "pixelColor": "#D97757",
        "text": d["text"].as_str().unwrap_or("Claude"), "timeout": 2500});
    if let Some(s) = d["subtitle"].as_str().filter(|s| !s.is_empty()) {
        ev["subtitle"] = s.into();
    }
    ev
}

pub fn vigila_sesiones() -> Fin {
    let base = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty());
    let carpeta = base
        .map_or_else(|| PathBuf::from(casa()).join(".claude"), PathBuf::from)
        .join("sessions");
    if !carpeta.is_dir() {
        return Ok("aquí no hay Claude Code".into());
    }
    let mut vigia = Vigia::nuevo(
        std::slice::from_ref(&carpeta),
        LLEGA | WatchFlags::DELETE,
        false,
    )?;
    let mut ultimo = None;
    loop {
        let ahora = abiertas(&carpeta);
        let hay = !ahora.is_empty();
        if ultimo.as_ref() != Some(&ahora) {
            linea("sessions", &json!({"sessions": ahora}).to_string());
            ultimo = Some(ahora);
        }
        // Una sesión que muere de golpe deja su archivo: con alguna abierta se vuelve a mirar de vez en cuando.
        vigia.cambios(hay.then_some(Duration::from_secs(10)))?;
    }
}

fn abiertas(carpeta: &Path) -> Vec<Value> {
    let archivos = std::fs::read_dir(carpeta)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path());
    let mut s: Vec<Value> = archivos
        .filter(|r| nombre(r).ends_with(".json"))
        .filter_map(|r| una(&r))
        .collect();
    s.sort_by_key(|s| s["pid"].as_u64());
    s
}

fn una(ruta: &Path) -> Option<Value> {
    let d: Value = serde_json::from_slice(&std::fs::read(ruta).ok()?).ok()?;
    let pid = u32::try_from(d["pid"].as_u64()?).ok()?;
    let campos = procesos::campos(pid)?;
    let nacio = campos.get(19)?;
    // Otro proceso puede tener ya ese número.
    let el_mismo = match &d["procStart"] {
        Value::Null => true,
        Value::String(s) => s == nacio,
        otro => &otro.to_string() == nacio,
    };
    if !el_mismo || d["kind"].as_str().unwrap_or("interactive") != "interactive" {
        return None;
    }
    let mut padres = vec![pid];
    let mut p: u32 = campos.get(1)?.parse().ok()?;
    while p > 1 && padres.len() < 12 {
        padres.push(p);
        p = procesos::campos(p)
            .and_then(|c| c.get(1)?.parse().ok())
            .unwrap_or(0);
    }
    let texto = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let lugar = texto(&d["cwd"])
        .map(|c| nombre(Path::new(&c)))
        .unwrap_or_default();
    let estado = d["status"]
        .as_str()
        .filter(|s| ["busy", "waiting"].contains(s))
        .unwrap_or("idle");
    let desde = d["statusUpdatedAt"]
        .as_f64()
        .filter(|n| *n > 0.0)
        .or(d["startedAt"].as_f64())
        .unwrap_or(0.0);
    let titulo = texto(&d["name"]).or_else(|| Some(lugar.clone()).filter(|l| !l.is_empty()));
    Some(
        json!({"pid": pid, "name": titulo.unwrap_or("Claude Code".into()), "folder": lugar, "state": estado,
        "since": desde as i64, "parents": padres}),
    )
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_aviso_lleva_su_texto_y_la_mascota() {
        let e = evento(&json!({"text": "Terminó", "subtitle": "", "ask": true}));
        assert_eq!(
            (e["text"].as_str(), e["ask"].as_bool()),
            (Some("Terminó"), Some(true))
        );
        assert!(e.get("subtitle").is_none());
        assert_eq!(e["pixels"].as_array().unwrap().len(), 7);
        assert_eq!(evento(&json!([]))["text"], "Claude");
    }

    #[test]
    fn solo_cuentan_las_sesiones_vivas_con_terminal() {
        let d = crate::carpetas::pruebas::carpeta("sesiones");
        let yo = std::process::id();
        let nacio = procesos::campos(yo).unwrap()[19].clone();
        let pon = |n: &str, v: Value| std::fs::write(d.join(n), v.to_string()).unwrap();
        pon(
            "a.json",
            json!({"pid": yo, "procStart": nacio, "cwd": "/casa/lienzo/", "status": "busy", "statusUpdatedAt": 5}),
        );
        pon("b.json", json!({"pid": yo, "procStart": "1"}));
        pon("c.json", json!({"pid": yo, "kind": "sdk"}));
        pon("d.json", json!({"pid": 4_000_000_000u32}));
        pon("e.txt", json!({"pid": yo}));
        std::fs::write(d.join("f.json"), "{").unwrap();
        let s = abiertas(&d);
        assert_eq!(s.len(), 1);
        assert_eq!(
            (
                s[0]["name"].as_str(),
                s[0]["state"].as_str(),
                s[0]["since"].as_i64()
            ),
            (Some("lienzo"), Some("busy"), Some(5))
        );
        assert_eq!(s[0]["parents"][0], yo);
        assert!(s[0]["parents"].as_array().unwrap().len() > 1);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
