//! Cambio de canción, pausa y reanudación (MPRIS). Los navegadores no cuentan, salvo que `OSD_MEDIA_IGNORE` diga otra cosa.

use crate::salida::{Fin, aviso};
use serde_json::{Value as Json, json};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use zbus::blocking::fdo::DBusProxy;
use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::zvariant::{OwnedValue, Value};
use zbus::{MatchRule, message::Type};

const PREFIJO: &str = "org.mpris.MediaPlayer2.";
const RUTA: &str = "/org/mpris/MediaPlayer2";
const INTERFAZ: &str = "org.mpris.MediaPlayer2.Player";

fn mal(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Clone, Default, Debug, PartialEq)]
struct Cancion {
    estado: String,
    titulo: String,
    artista: String,
    caratula: String,
    /// Microsegundos.
    largo: f64,
}

pub fn vigila() -> Fin {
    let ignorar =
        std::env::var("OSD_MEDIA_IGNORE").unwrap_or("chromium,chrome,firefox,brave".into());
    let cuenta = |nombre: &str| {
        nombre.strip_prefix(PREFIJO).is_some_and(|n| {
            !ignorar
                .split(',')
                .any(|i| i == n.split('.').next().unwrap_or(n))
        })
    };
    let bus = Connection::session().map_err(mal)?;
    let nombres = DBusProxy::new(&bus).map_err(mal)?;
    // Las dos señales por un solo camino, para que lleguen en orden.
    let senales = MessageIterator::from(&bus);
    let propiedades = MatchRule::builder()
        .msg_type(Type::Signal)
        .path(RUTA)
        .and_then(|r| r.interface("org.freedesktop.DBus.Properties"))
        .and_then(|r| r.member("PropertiesChanged"))
        .and_then(|r| r.arg(0, INTERFAZ))
        .map_err(mal)?
        .build();
    let duenos = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")
        .and_then(|r| r.member("NameOwnerChanged"))
        .and_then(|r| r.arg0ns("org.mpris.MediaPlayer2"))
        .map_err(mal)?
        .build();
    nombres.add_match_rule(propiedades).map_err(mal)?;
    nombres.add_match_rule(duenos).map_err(mal)?;

    // Por el nombre único de cada uno en el bus, que es el que firma las señales.
    let mut suenan: HashMap<String, Cancion> = HashMap::new();
    for n in nombres
        .list_names()
        .map_err(mal)?
        .iter()
        .filter(|n| cuenta(n.as_str()))
    {
        if let Ok(d) = nombres.get_name_owner(n.as_ref()) {
            suenan.insert(d.to_string(), leer(&bus, d.as_str()));
        }
    }
    let mut oido = Oido::default();
    if std::env::var_os("OSD_MEDIA_ANNOUNCE_START").is_none_or(|v| v.is_empty()) {
        let primera = suenan.iter().max_by_key(|c| c.1.estado == "Playing");
        primera
            .into_iter()
            .for_each(|(quien, c)| oido.callar(quien, c));
    }
    for m in senales {
        let m = m.map_err(mal)?;
        let cabecera = m.header();
        let cuerpo = m.body();
        match cabecera.member().map(|n| n.as_str()) {
            Some("NameOwnerChanged") => {
                let Ok((nombre, viejo, nuevo)) = cuerpo.deserialize::<(String, String, String)>()
                else {
                    continue;
                };
                if !cuenta(&nombre) {
                    continue;
                }
                suenan.remove(&viejo);
                oido.se_fue(&viejo);
                if !nuevo.is_empty() {
                    let c = leer(&bus, &nuevo);
                    decir(&bus, &nuevo, oido.oir(&nuevo, &c, Instant::now()), &c);
                    suenan.insert(nuevo, c);
                }
            }
            Some("PropertiesChanged") if cabecera.path().is_some_and(|p| p.as_str() == RUTA) => {
                let Some(quien) = cabecera.sender().map(|s| s.to_string()) else {
                    continue;
                };
                let Some(c) = suenan.get_mut(&quien) else {
                    continue;
                };
                let Ok((_, cambios, sin_valor)) =
                    cuerpo.deserialize::<(String, HashMap<String, Value>, Vec<String>)>()
                else {
                    continue;
                };
                let antes = c.clone();
                if sin_valor
                    .iter()
                    .any(|p| p == "Metadata" || p == "PlaybackStatus")
                {
                    *c = leer(&bus, &quien);
                }
                if let Some(Value::Str(e)) = cambios.get("PlaybackStatus") {
                    c.estado = e.to_string();
                }
                if let Some(Value::Dict(d)) = cambios.get("Metadata") {
                    c.poner(|n| dato_de(d, n));
                }
                if *c != antes {
                    decir(&bus, &quien, oido.oir(&quien, c, Instant::now()), c);
                }
            }
            _ => {}
        }
    }
    Err("se cortó la conexión con D-Bus".into())
}

fn leer(bus: &Connection, quien: &str) -> Cancion {
    let mut c = Cancion::default();
    let Ok(p) = reproductor(bus, quien) else {
        return c;
    };
    c.estado = p.get_property("PlaybackStatus").unwrap_or_default();
    if let Ok(d) = p.get_property::<HashMap<String, OwnedValue>>("Metadata") {
        c.poner(|n| d.get(n).and_then(|v| v.try_clone().ok()).map(Value::from));
    }
    c
}

/// Dentro de un diccionario cada valor viene envuelto en otro.
fn dato_de<'a>(d: &zbus::zvariant::Dict<'a, 'a>, nombre: &str) -> Option<Value<'a>> {
    let v = d
        .iter()
        .find(|(k, _)| matches!(k, Value::Str(s) if s == nombre))?
        .1
        .try_clone()
        .ok()?;
    Some(if let Value::Value(dentro) = v {
        *dentro
    } else {
        v
    })
}

/// Sin guardar copias de sus propiedades: aquí solo se pregunta de vez en cuando.
fn reproductor<'a>(bus: &Connection, quien: &'a str) -> zbus::Result<Proxy<'a>> {
    zbus::blocking::proxy::Builder::new(bus)
        .destination(quien)?
        .path(RUTA)?
        .interface(INTERFAZ)?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
}

impl Cancion {
    fn poner<'a>(&mut self, dato: impl Fn(&str) -> Option<Value<'a>>) {
        let texto = |n: &str| match dato(n) {
            Some(Value::Str(s)) => s.to_string(),
            Some(Value::Array(a)) => {
                let v: Vec<&str> = a
                    .iter()
                    .filter_map(|v| {
                        if let Value::Str(s) = v {
                            Some(s.as_str())
                        } else {
                            None
                        }
                    })
                    .collect();
                v.join(", ")
            }
            _ => String::new(),
        };
        self.titulo = texto("xesam:title");
        self.artista = texto("xesam:artist");
        self.caratula = texto("mpris:artUrl");
        // Cada reproductor la da con el tipo de número que quiere.
        self.largo = match dato("mpris:length") {
            Some(Value::I64(n)) => n as f64,
            Some(Value::U64(n)) => n as f64,
            Some(Value::I32(n)) => n as f64,
            Some(Value::U32(n)) => n as f64,
            Some(Value::F64(n)) => n,
            _ => 0.0,
        };
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Novedad {
    Nueva,
    Pausa,
    Sigue,
    /// La carátula suele llegar un momento después que el título: se pone en el aviso que aún se ve.
    Caratula,
}

/// Lo último que se dijo, y de quién.
#[derive(Default)]
struct Oido {
    quien: String,
    cancion: Cancion,
    anunciada: Option<Instant>,
}

impl Oido {
    fn callar(&mut self, quien: &str, c: &Cancion) {
        if !c.titulo.is_empty() {
            (self.quien, self.cancion) = (quien.into(), c.clone());
        }
    }

    fn se_fue(&mut self, quien: &str) {
        if self.quien == quien {
            self.quien.clear();
        }
    }

    fn oir(&mut self, quien: &str, c: &Cancion, ahora: Instant) -> Option<Novedad> {
        let suena = c.estado == "Playing";
        // Con dos abiertos manda el que suena: lo que haga otro en pausa no interesa.
        let otro = !self.quien.is_empty() && self.quien != quien;
        if c.titulo.is_empty() || !suena && (c.estado != "Paused" || otro) {
            return None;
        }
        let misma = (&c.titulo, &c.artista) == (&self.cancion.titulo, &self.cancion.artista);
        let reciente = self
            .anunciada
            .is_some_and(|t| ahora.duration_since(t) <= Duration::from_secs(2));
        let que = if !misma {
            suena.then_some(Novedad::Nueva)
        } else if c.estado != self.cancion.estado {
            Some(if suena {
                Novedad::Sigue
            } else {
                Novedad::Pausa
            })
        } else {
            (c.caratula != self.cancion.caratula && suena && reciente).then_some(Novedad::Caratula)
        };
        if que == Some(Novedad::Nueva) {
            self.anunciada = Some(ahora);
        }
        (self.quien, self.cancion) = (quien.into(), c.clone());
        que
    }
}

fn decir(bus: &Connection, quien: &str, que: Option<Novedad>, c: &Cancion) {
    let Some(que) = que else { return };
    // Una canción nueva empieza en 0, aunque el reproductor aún diga por dónde iba la otra.
    let va = if que == Novedad::Nueva {
        None
    } else {
        reproductor(bus, quien)
            .ok()
            .and_then(|p| p.get_property::<i64>("Position").ok())
    };
    aviso("media", evento(que, c, va.unwrap_or(0) as f64));
}

fn evento(que: Novedad, c: &Cancion, va: f64) -> Json {
    let (icono, tiempo) = match que {
        Novedad::Nueva | Novedad::Caratula => ("\u{f0386}", 2500),
        Novedad::Pausa => ("\u{f03e4}", 1800),
        Novedad::Sigue => ("\u{f040a}", 1500),
    };
    let segundos = |n: f64| {
        if n.is_finite() && n > 0.0 {
            (n / 1e5).round() / 10.0
        } else {
            0.0
        }
    };
    let mut ev = json!({"id": "media", "style": "media", "icon": icono, "text": c.titulo, "subtitle": c.artista,
        "playing": que != Novedad::Pausa, "at": segundos(va), "len": segundos(c.largo), "timeout": tiempo});
    if ["file://", "http://", "https://"]
        .iter()
        .any(|p| c.caratula.starts_with(p))
    {
        ev["art"] = c.caratula.as_str().into();
    }
    ev
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn c(estado: &str, titulo: &str) -> Cancion {
        Cancion {
            estado: estado.into(),
            titulo: titulo.into(),
            artista: "Ai".into(),
            ..Default::default()
        }
    }

    #[test]
    fn dice_cancion_nueva_pausa_y_reanudacion() {
        let (mut o, t) = (Oido::default(), Instant::now());
        assert_eq!(o.oir("a", &c("Paused", "Idol"), t), None); // abierto en pausa: no suena nada
        assert_eq!(o.oir("a", &c("Playing", "Idol"), t), Some(Novedad::Sigue));
        assert_eq!(
            o.oir("a", &c("Playing", "Mephisto"), t),
            Some(Novedad::Nueva)
        );
        assert_eq!(o.oir("a", &c("Playing", "Mephisto"), t), None);
        assert_eq!(
            o.oir("a", &c("Paused", "Mephisto"), t),
            Some(Novedad::Pausa)
        );
        assert_eq!(o.oir("a", &c("Stopped", "Mephisto"), t), None);
        assert_eq!(o.oir("a", &c("Playing", ""), t), None);
    }

    #[test]
    fn lo_que_ya_sonaba_al_empezar_no_se_anuncia() {
        let mut o = Oido::default();
        o.callar("a", &c("Playing", "Idol"));
        assert_eq!(o.oir("a", &c("Playing", "Idol"), Instant::now()), None);
        assert_eq!(
            o.oir("a", &c("Playing", "Otra"), Instant::now()),
            Some(Novedad::Nueva)
        );
    }

    #[test]
    fn manda_el_que_suena() {
        let (mut o, t) = (Oido::default(), Instant::now());
        o.oir("a", &c("Playing", "Idol"), t);
        assert_eq!(o.oir("b", &c("Paused", "Video"), t), None);
        assert_eq!(o.oir("b", &c("Playing", "Video"), t), Some(Novedad::Nueva));
        o.se_fue("b");
        assert_eq!(o.oir("a", &c("Paused", "Idol"), t), None);
    }

    #[test]
    fn la_caratula_tarde_solo_cuenta_un_momento() {
        let (mut o, t) = (Oido::default(), Instant::now());
        let con = |u: &str| Cancion {
            caratula: u.into(),
            ..c("Playing", "Idol")
        };
        o.oir("a", &con(""), t);
        assert_eq!(
            o.oir("a", &con("file:///1.png"), t + Duration::from_secs(1)),
            Some(Novedad::Caratula)
        );
        assert_eq!(
            o.oir("a", &con("file:///2.png"), t + Duration::from_secs(9)),
            None
        );
    }

    #[test]
    fn entiende_los_datos_de_cada_reproductor() {
        let d: HashMap<&str, Value> = HashMap::from([
            ("xesam:title", "Idol".into()),
            ("xesam:artist", vec!["YOASOBI", "Ai"].into()),
            ("mpris:length", 213_000_000u64.into()),
            ("mpris:artUrl", "data:image/png;x".into()),
        ]);
        let mut x = Cancion::default();
        x.poner(|n| d.get(n).and_then(|v| v.try_clone().ok()));
        assert_eq!((x.artista.as_str(), x.largo), ("YOASOBI, Ai", 213e6));
        let e = evento(Novedad::Pausa, &x, 61_240_000.0);
        assert_eq!(
            (e["at"].as_f64(), e["len"].as_f64(), e["playing"].as_bool()),
            (Some(61.2), Some(213.0), Some(false))
        );
        assert!(e.get("art").is_none());
        // tal como llega dentro de una señal
        let dentro: HashMap<&str, Value> = HashMap::from([
            ("xesam:title", Value::new("Otra")),
            ("mpris:length", 5i64.into()),
        ]);
        let Value::Dict(dentro) = Value::new(dentro) else {
            panic!("no es un diccionario")
        };
        x.poner(|n| dato_de(&dentro, n));
        assert_eq!((x.titulo.as_str(), x.largo), ("Otra", 5.0));
        x.poner(|_| None);
        assert_eq!(x, Cancion::default());
    }
}
