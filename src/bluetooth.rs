//! Aparatos Bluetooth que se conectan o se van, y los que se quedan sin batería (BlueZ, por D-Bus).

use crate::limites::limite;
use crate::raton::{Poca, evento as poca_bateria};
use crate::salida::{Fin, aviso, si_cambia};
use serde_json::{Value as Json, json};
use std::collections::HashMap;
use std::time::Duration;
use zbus::blocking::fdo::{DBusProxy, ObjectManagerProxy};
use zbus::blocking::{Connection, MessageIterator};
use zbus::zvariant::{OwnedValue, Value};
use zbus::{MatchRule, message::Type};

const APARATO: &str = "org.bluez.Device1";
const CADA: Duration = Duration::from_secs(60);

fn mal(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub fn vigila() -> Fin {
    let bus = Connection::system().map_err(mal)?;
    let regla = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.bluez")
        .and_then(|r| r.interface("org.freedesktop.DBus.Properties"))
        .and_then(|r| r.member("PropertiesChanged"))
        .and_then(|r| r.path_namespace("/org/bluez"))
        .and_then(|r| r.arg(0, APARATO))
        .map_err(mal)?
        .build();
    for m in MessageIterator::for_match_rule(regla, &bus, Some(64)).map_err(mal)? {
        let m = m.map_err(mal)?;
        let cuerpo = m.body();
        let Ok((_, cambios, _)) =
            cuerpo.deserialize::<(String, HashMap<String, Value>, Vec<String>)>()
        else {
            continue;
        };
        let Some(Value::Bool(si)) = cambios.get("Connected") else {
            continue;
        };
        let ruta = m.header().path().map(|p| p.to_string()).unwrap_or_default();
        let alias = zbus::blocking::Proxy::new(&bus, "org.bluez", ruta.as_str(), APARATO)
            .and_then(|p| p.get_property::<String>("Alias"))
            .ok()
            .filter(|a| !a.is_empty());
        let nombre =
            alias.unwrap_or_else(|| ruta.rsplit('/').next().unwrap_or_default().to_string());
        aviso(
            "bluetooth",
            json!({"id": "bluetooth", "icon": if *si { "\u{f00b1}" } else { "\u{f00b2}" }, "timeout": 1800,
                "text": format!("{nombre} {}", if *si { "conectado" } else { "desconectado" })}),
        );
    }
    Err("se cortó la conexión con D-Bus".into())
}

/// Para la barra: los conectados que dicen su batería. BlueZ avisa de cada cambio.
pub fn vigila_aparatos() -> Fin {
    let bus = Connection::system().map_err(mal)?;
    let nombres = DBusProxy::new(&bus).map_err(mal)?;
    let senales = MessageIterator::from(&bus);
    let de_bluez = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.bluez")
        .map_err(mal)?;
    let se_va = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")
        .and_then(|r| r.member("NameOwnerChanged"))
        .and_then(|r| r.arg(0, "org.bluez"))
        .map_err(mal)?;
    for r in [de_bluez.build(), se_va.build()] {
        nombres.add_match_rule(r).map_err(mal)?;
    }
    let mut antes = None;
    si_cambia("bt", &mut antes, aparatos(&bus, &nombres));
    for m in senales {
        let m = m.map_err(mal)?;
        let cabecera = m.header();
        let importa = match cabecera.member().map(|n| n.as_str()) {
            Some("NameOwnerChanged" | "InterfacesAdded" | "InterfacesRemoved") => true,
            // Mientras se buscan aparatos, cada uno cuenta sin parar con qué fuerza llega.
            Some("PropertiesChanged") => m
                .body()
                .deserialize::<(String, HashMap<String, Value>, Vec<String>)>()
                .is_ok_and(|(que, cambios, _)| {
                    que == "org.bluez.Battery1"
                        || que == APARATO
                            && ["Connected", "Alias"]
                                .iter()
                                .any(|c| cambios.contains_key(*c))
                }),
            _ => false,
        };
        if importa {
            si_cambia("bt", &mut antes, aparatos(&bus, &nombres));
        }
    }
    Err("se cortó la conexión con D-Bus".into())
}

fn aparatos(bus: &Connection, nombres: &DBusProxy) -> Json {
    // Preguntarle a BlueZ lo arrancaría: solo si ya está.
    let esta = "org.bluez"
        .try_into()
        .is_ok_and(|n| nombres.name_has_owner(n).unwrap_or(false));
    if !esta {
        return json!([]);
    }
    let todo = ObjectManagerProxy::builder(bus)
        .destination("org.bluez")
        .and_then(|p| p.path("/"))
        .and_then(|p| p.build())
        .and_then(|p| p.get_managed_objects().map_err(Into::into))
        .unwrap_or_default();
    let mut v: Vec<_> = todo
        .values()
        .filter_map(|i| {
            let dato = |a: &str, b: &str| i.iter().find(|x| x.0.as_str() == a)?.1.get(b);
            let (mac, nombre, pct) = bateria(dato)?;
            let icono = dato(APARATO, "Icon").and_then(|v| v.downcast_ref::<String>().ok());
            Some((mac, nombre, pct, icono.unwrap_or_default()))
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v.iter()
        .map(|(mac, nombre, pct, icono)| json!({"mac": mac, "name": nombre, "level": pct / 100.0, "icon": icono}))
        .collect()
}

pub fn vigila_bateria() -> Fin {
    let bus = Connection::system().map_err(mal)?;
    let nombres = DBusProxy::new(&bus).map_err(mal)?;
    let mut avisados: HashMap<String, Poca> = HashMap::new();
    loop {
        // Preguntarle a BlueZ lo arrancaría: solo si ya está.
        let baterias = if nombres
            .name_has_owner("org.bluez".try_into().map_err(mal)?)
            .map_err(mal)?
        {
            ObjectManagerProxy::builder(&bus)
                .destination("org.bluez")
                .and_then(|p| p.path("/"))
                .and_then(|p| p.build())
                .and_then(|p| p.get_managed_objects().map_err(Into::into))
                .map(|o| {
                    o.values()
                        .filter_map(|i| {
                            bateria(|a, b| i.iter().find(|x| x.0.as_str() == a)?.1.get(b))
                        })
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        // Al desconectarse se olvida: si vuelve y sigue baja, avisa de nuevo.
        avisados.retain(|m, _| baterias.iter().any(|b| b.0 == *m));
        let tope = limite("btBattery", "OSD_BT_BATTERY_LIMIT", 20.0);
        for (mac, nombre, pct) in baterias {
            if avisados
                .entry(mac.clone())
                .or_default()
                .suena(pct, tope, false)
            {
                aviso(
                    "bt_battery",
                    poca_bateria(&format!("btbat-{mac}"), "\u{f007a}", &nombre, pct),
                );
            }
        }
        std::thread::sleep(CADA);
    }
}

/// (dirección, nombre, %) de un aparato conectado que dice su batería.
fn bateria<'a>(
    dato: impl Fn(&str, &str) -> Option<&'a OwnedValue>,
) -> Option<(String, String, f64)> {
    let texto = |n| dato(APARATO, n)?.downcast_ref::<String>().ok();
    dato(APARATO, "Connected")?
        .downcast_ref::<bool>()
        .ok()?
        .then_some(())?;
    let pct = dato("org.bluez.Battery1", "Percentage")?
        .downcast_ref::<u8>()
        .ok()?;
    let mac = texto("Address")?;
    Some((
        mac.clone(),
        texto("Alias").filter(|a| !a.is_empty()).unwrap_or(mac),
        pct as f64,
    ))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn solo_los_conectados_que_dicen_su_bateria() {
        let v = |v: Value<'static>| OwnedValue::try_from(v).unwrap();
        let con = |conectado: bool, pct: Option<u8>| {
            let mut d = HashMap::from([
                ((APARATO, "Connected"), v(conectado.into())),
                ((APARATO, "Address"), v("AA:BB".into())),
                ((APARATO, "Alias"), v("Audífonos".into())),
            ]);
            pct.map(|p| d.insert(("org.bluez.Battery1", "Percentage"), v(p.into())));
            bateria(|a, b| d.iter().find(|x| *x.0 == (a, b)).map(|x| x.1))
        };
        assert_eq!(
            con(true, Some(15)),
            Some(("AA:BB".into(), "Audífonos".into(), 15.0))
        );
        assert_eq!(con(false, Some(15)), None);
        assert_eq!(con(true, None), None);
    }
}
