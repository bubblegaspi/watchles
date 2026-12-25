//! Se enchufó o se quitó un aparato USB (udev).

use crate::salida::{Fin, aviso};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::os::fd::AsFd;
use udev::EventType;

pub fn vigila() -> Fin {
    let oido = udev::MonitorBuilder::new()
        .and_then(|m| m.match_subsystem_devtype("usb", "usb_device"))
        .and_then(|m| m.listen())
        .map_err(|e| e.to_string())?;
    // Al quitarlo, udev puede no saber ya cómo se llamaba.
    let mut nombres = HashMap::new();
    loop {
        match poll(
            &mut [PollFd::from_borrowed_fd(oido.as_fd(), PollFlags::IN)],
            None,
        ) {
            Ok(_) | Err(Errno::INTR) => {}
            Err(e) => return Err(e.to_string()),
        }
        for e in oido.iter() {
            let dato = |n: &str| {
                e.property_value(n)
                    .map(|v| v.to_string_lossy().into_owned())
            };
            let entra = match e.event_type() {
                EventType::Add => true,
                EventType::Remove => false,
                _ => continue,
            };
            aviso(
                "usb",
                evento(
                    &mut nombres,
                    &e.devpath().to_string_lossy(),
                    entra,
                    nombre(dato),
                ),
            );
        }
    }
}

fn nombre(dato: impl Fn(&str) -> Option<String>) -> String {
    let uno = |de_lista: &str, propio: &str| {
        dato(de_lista)
            .filter(|v| !v.is_empty())
            .or_else(|| dato(propio).map(|v| v.replace('_', " ")))
            .filter(|v| !v.is_empty())
    };
    uno("ID_MODEL_FROM_DATABASE", "ID_MODEL")
        .or_else(|| uno("ID_VENDOR_FROM_DATABASE", "ID_VENDOR"))
        .unwrap_or("Dispositivo USB".into())
}

fn evento(
    nombres: &mut HashMap<String, String>,
    sitio: &str,
    entra: bool,
    nombre: String,
) -> Value {
    let texto = if entra {
        nombres.insert(sitio.into(), nombre.clone());
        nombre
    } else {
        nombres.remove(sitio).unwrap_or(nombre)
    };
    json!({"id": "usb", "icon": "\u{f0553}", "text": texto, "muted": !entra, "timeout": 1800,
        "subtitle": if entra { "USB conectado" } else { "USB desconectado" }})
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_nombre_sale_de_donde_haya() {
        let con =
            |d: &[(&str, &str)]| nombre(|n| d.iter().find(|x| x.0 == n).map(|x| x.1.to_string()));
        assert_eq!(
            con(&[("ID_MODEL", "Cruzer_Blade"), ("ID_VENDOR", "SanDisk")]),
            "Cruzer Blade"
        );
        assert_eq!(
            con(&[("ID_MODEL_FROM_DATABASE", "Blade"), ("ID_MODEL", "x")]),
            "Blade"
        );
        assert_eq!(
            con(&[
                ("ID_MODEL", ""),
                ("ID_VENDOR_FROM_DATABASE", "SanDisk Corp.")
            ]),
            "SanDisk Corp."
        );
        assert_eq!(con(&[]), "Dispositivo USB");
    }

    #[test]
    fn al_quitarlo_recuerda_como_se_llamaba() {
        let mut n = HashMap::new();
        evento(&mut n, "/d/1", true, "Blade".into());
        let e = evento(&mut n, "/d/1", false, "Dispositivo USB".into());
        assert_eq!(
            (e["text"].as_str(), e["muted"].as_bool()),
            (Some("Blade"), Some(true))
        );
        assert!(n.is_empty());
    }
}
