//! Se aplicó un tema: `bin/theme` escribe `applied.json` (no al recuperar el tema cuando se inicia la sesión).

use crate::carpetas::{LLEGA, Vigia, nombre};
use crate::limites::casa;
use crate::salida::{Fin, aviso};
use serde_json::{Value, json};
use std::path::PathBuf;

pub fn vigila() -> Fin {
    let carpeta = PathBuf::from(casa()).join(".cache/osd-theme");
    std::fs::create_dir_all(&carpeta).map_err(|e| e.to_string())?;
    let mut vigia = Vigia::nuevo(std::slice::from_ref(&carpeta), LLEGA, false)?;
    loop {
        if vigia
            .cambios(None)?
            .iter()
            .any(|c| nombre(&c.ruta) == "applied.json")
            && let Some(ev) = std::fs::read(carpeta.join("applied.json"))
                .ok()
                .and_then(|t| evento(&t))
        {
            aviso("theme", ev);
        }
    }
}

fn evento(texto: &[u8]) -> Option<Value> {
    let d: Value = serde_json::from_slice(texto).ok()?;
    d.is_object().then_some(())?;
    let hecho: Vec<&str> = d["applied"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    Some(
        json!({"id": "theme", "style": "theme", "icon": "\u{f03d8}", "timeout": 2200,
        "text": format!("Tema «{}» aplicado", d["name"].as_str().unwrap_or("?")), "subtitle": hecho.join(" · ")}),
    )
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn dice_el_tema_y_lo_que_cambio() {
        let e =
            evento(r#"{"name": "Navidad", "applied": ["fondos", "kitty"]}"#.as_bytes()).unwrap();
        assert_eq!(
            (e["text"].as_str(), e["subtitle"].as_str()),
            (Some("Tema «Navidad» aplicado"), Some("fondos · kitty"))
        );
        assert!(evento(b"[]").is_none());
        assert!(evento(b"{\"name\"").is_none());
    }
}
