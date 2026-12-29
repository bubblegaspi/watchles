//! El volumen y el silencio de la salida, el micrófono, y a qué salida va el sonido. Habla con PipeWire como lo hace `pactl`,
//! por una sola conexión.

use crate::limites::ayudante;
use crate::salida::{Fin, aviso, para_la_barra, si_cambia};
use libpulse_binding as pulse;
use pulse::callbacks::ListResult;
use pulse::context::subscribe::{Facility, InterestMaskSet, Operation};
use pulse::context::{Context, FlagSet, State};
use pulse::mainloop::standard::Mainloop;
use pulse::time::MicroSeconds;
use pulse::volume::Volume;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Lo que se sabe del sonido en un momento.
#[derive(Clone, Default, Debug, PartialEq)]
struct Foto {
    salida: Option<Salida>,
    /// El micrófono de verdad está silenciado (`None` = no hay ninguno).
    mudo: Option<bool>,
}

#[derive(Clone, Default, Debug, PartialEq)]
struct Salida {
    /// Distinto cada vez que aparece, aunque sea la misma: al cambiar de perfil, unos audífonos se van y vuelven.
    indice: u32,
    nombre: String,
    titulo: String,
    forma: String,
    /// En centésimas: 100 = 100 %.
    volumen: u32,
    muda: bool,
}

#[derive(Default)]
struct Leido {
    salida: String,
    entrada: String,
    foto: Foto,
    entradas: Vec<(String, bool)>,
    /// Para la barra: cómo se llama cada entrada para quien la lee, y qué programas están escuchando.
    titulos: Vec<String>,
    oyen: Vec<String>,
}

pub fn vigila() -> Fin {
    let mut bucle = Mainloop::new().ok_or("sin memoria")?;
    let contexto = Rc::new(RefCell::new(
        Context::new(&bucle, "watchles").ok_or("sin memoria")?,
    ));
    let fallo = |que: &str| format!("{que} con el servidor de sonido");
    contexto
        .borrow_mut()
        .connect(None, FlagSet::NOAUTOSPAWN, None)
        .map_err(|_| fallo("no hay conexión"))?;
    // Espera a que pase algo, o a la hora dicha.
    let mut girar = |c: &Contexto, hasta: Option<Instant>| {
        let falta = hasta.map(|h| {
            let t = h.saturating_duration_since(Instant::now());
            MicroSeconds(t.as_micros() as u64 + 1)
        });
        let vuelta = bucle
            .prepare(falta)
            .and_then(|_| bucle.poll())
            .and_then(|_| bucle.dispatch());
        match (vuelta, c.borrow().get_state()) {
            (Err(_), _) | (_, State::Failed | State::Terminated) => {
                Err(fallo("se cortó la conexión"))
            }
            (_, e) => Ok(e),
        }
    };
    while girar(&contexto, None)? != State::Ready {}

    let cambio = Rc::new(Cell::new(true));
    {
        let (cambio, mut c) = (cambio.clone(), contexto.borrow_mut());
        c.set_subscribe_callback(Some(Box::new(move |que, como, _| {
            if (que, como) == (Some(Facility::Sink), Some(Operation::New)) {
                volumen_seguro();
            }
            cambio.set(true);
        })));
        let mut que = InterestMaskSet::SINK | InterestMaskSet::SOURCE | InterestMaskSet::SERVER;
        if para_la_barra() {
            que |= InterestMaskSet::SOURCE_OUTPUT;
        }
        c.subscribe(que, |_| {});
    }
    volumen_seguro();
    let mut antes: Option<Foto> = None;
    let mut espera: Espera = None;
    let mut contado = None;
    // Mientras se pregunta pueden llegar más cambios: se vuelve a preguntar al acabar, y así una rueda rápida no hace cola.
    loop {
        let hora = espera.map(|e| e.1);
        if !cambio.replace(false) && hora.is_none_or(|h| Instant::now() < h) {
            girar(&contexto, hora)?;
            continue;
        }
        let (leido, listo) = preguntar(&contexto);
        while !listo.get() {
            girar(&contexto, None)?;
        }
        let mut foto = leido.borrow().foto.clone();
        asentar(antes.as_ref(), &mut foto, &mut espera, Instant::now());
        if para_la_barra() {
            si_cambia("sound", &mut contado, como_esta(&foto, &leido.borrow()));
        }
        for (fuente, ev) in novedades(antes.as_ref(), &foto) {
            aviso(fuente, ev);
        }
        antes = Some(juntar(antes, foto));
    }
}

type Contexto = Rc<RefCell<Context>>;

/// Lo que tiene que durar una salida nueva para contarla.
const ASIENTO: Duration = Duration::from_millis(400);

/// La salida nueva (su índice) que todavía no se cuenta, y a qué hora se contará si sigue ahí.
type Espera = Option<(u32, Instant)>;

/// Unos audífonos Bluetooth que cambian de perfil (al silenciar el micrófono) desaparecen un momento, y el sonido pasa por
/// otra salida hasta que vuelven. Mientras una salida nueva no se asienta, la foto sigue con la de antes.
fn asentar(antes: Option<&Foto>, foto: &mut Foto, espera: &mut Espera, ahora: Instant) {
    let vieja = antes.and_then(|a| a.salida.as_ref());
    let (Some(a), Some(s)) = (vieja, &foto.salida) else {
        *espera = None;
        return;
    };
    if a.indice == s.indice {
        *espera = None;
        return;
    }
    match *espera {
        Some((i, hora)) if i == s.indice && ahora >= hora => {
            *espera = None;
            return;
        }
        Some((i, _)) if i == s.indice => {}
        _ => *espera = Some((s.indice, ahora + ASIENTO)),
    }
    foto.salida = Some(a.clone());
}

/// Pregunta quién es la salida y la entrada por defecto, y después cómo están. `listo` se pone a cierto al final.
fn preguntar(c: &Contexto) -> (Rc<RefCell<Leido>>, Rc<Cell<bool>>) {
    let (leido, listo) = (
        Rc::new(RefCell::new(Leido::default())),
        Rc::new(Cell::new(false)),
    );
    let (l, fin, cc) = (leido.clone(), listo.clone(), c.clone());
    c.borrow().introspect().get_server_info(move |s| {
        let texto =
            |t: &Option<std::borrow::Cow<str>>| t.as_deref().unwrap_or_default().to_string();
        l.borrow_mut().salida = texto(&s.default_sink_name);
        l.borrow_mut().entrada = texto(&s.default_source_name);
        let (l2, l3, fin) = (l.clone(), l.clone(), fin.clone());
        let nombre = l.borrow().salida.clone();
        // Las respuestas llegan en orden: la lista de entradas es la última.
        let i = cc.borrow().introspect();
        if para_la_barra() {
            let l = l.clone();
            i.get_source_output_info_list(move |r| {
                if let ListResult::Item(s) = r {
                    let quien = s.proplist.get_str("application.name");
                    let quien = quien.or_else(|| s.name.as_deref().map(str::to_string));
                    l.borrow_mut().oyen.push(quien.unwrap_or_default());
                }
            });
        }
        i.get_sink_info_by_name(&nombre, move |r| {
            if let ListResult::Item(s) = r {
                let titulo = s
                    .description
                    .as_deref()
                    .or(s.name.as_deref())
                    .unwrap_or_default()
                    .to_string();
                l2.borrow_mut().foto.salida = Some(Salida {
                    indice: s.index,
                    nombre: s.name.as_deref().unwrap_or_default().to_string(),
                    titulo,
                    forma: s.proplist.get_str("device.form_factor").unwrap_or_default(),
                    volumen: centesimas(s.volume.max()),
                    muda: s.mute,
                });
            }
        });
        i.get_source_info_list(move |r| match r {
            ListResult::Item(s) => {
                let n = s.name.as_deref().unwrap_or_default().to_string();
                let titulo = s.description.as_deref().unwrap_or(&n).to_string();
                l3.borrow_mut().titulos.push(titulo);
                l3.borrow_mut().entradas.push((n, s.mute));
            }
            _ => {
                let mut l = l3.borrow_mut();
                l.foto.mudo = microfono(&l.entrada, &l.entradas).map(|i| l.entradas[i].1);
                fin.set(true);
            }
        });
    });
    (leido, listo)
}

fn centesimas(v: Volume) -> u32 {
    (v.0 as f64 * 100.0 / Volume::NORMAL.0 as f64).round() as u32
}

/// El micrófono de verdad, nunca el inventado por Easy Effects, que pasa a ser el de por defecto cuando no están los
/// audífonos: la misma elección que `bin/mic`.
fn microfono(defecto: &str, entradas: &[(String, bool)]) -> Option<usize> {
    let falso = defecto.is_empty()
        || defecto.starts_with("easyeffects_")
        || defecto.ends_with(".monitor")
        || defecto.starts_with('@');
    let es = |f: &dyn Fn(&str) -> bool| entradas.iter().position(|e| f(&e.0));
    if !falso {
        return es(&|n| n == defecto);
    }
    es(&|n| n.starts_with("bluez_input.")).or_else(|| es(&|n| n.starts_with("alsa_input.")))
}

/// Lo que se le cuenta a la barra: la salida, y el micrófono con si alguien lo está usando.
fn como_esta(foto: &Foto, l: &Leido) -> Value {
    let salida = foto.salida.as_ref().map(|s| {
        json!({"id": s.nombre, "name": s.titulo, "volume": s.volumen as f64 / 100.0, "muted": s.muda})
    });
    let micro = microfono(&l.entrada, &l.entradas).map(|i| {
        let (id, mudo) = &l.entradas[i];
        json!({"id": id, "name": l.titulos[i], "muted": mudo, "used": !mudo && l.oyen.iter().any(|o| usa(o))})
    });
    json!({"sink": salida, "mic": micro})
}

/// Los que escuchan para medir o para pintar no están usando el micrófono.
fn usa(quien: &str) -> bool {
    const NO: [&str; 7] = [
        "easyeffects",
        "easy effects",
        "quickshell",
        "pavucontrol",
        "peak detect",
        "volume control",
        "cava",
    ];
    let q = quien.to_lowercase();
    !NO.iter().any(|n| q.contains(n))
}

/// Sin salida o sin micrófono en este momento (PipeWire se reinicia…) se guarda lo último que se supo.
fn juntar(antes: Option<Foto>, foto: Foto) -> Foto {
    let antes = antes.unwrap_or_default();
    Foto {
        salida: foto.salida.or(antes.salida),
        mudo: foto.mudo.or(antes.mudo),
    }
}

/// La primera foto no dice nada: es como estaba todo al empezar.
fn novedades(antes: Option<&Foto>, foto: &Foto) -> Vec<(&'static str, Value)> {
    let mut v = Vec::new();
    let Some(antes) = antes else { return v };
    if let (Some(a), Some(s)) = (&antes.salida, &foto.salida) {
        if a.nombre != s.nombre {
            v.push(("audio_output", evento_salida(s)));
        }
        // cada salida (y cada perfil de unos audífonos) tiene su volumen: que sea otro al aparecer no es un cambio
        if a.indice == s.indice && (a.volumen, a.muda) != (s.volumen, s.muda) {
            v.push(("volume", evento_volumen(s)));
        }
    }
    if let (Some(a), Some(m)) = (antes.mudo, foto.mudo)
        && a != m
    {
        let (icono, texto, sub) = if m {
            ("\u{f036d}", "Micrófono silenciado", "Nadie te escucha")
        } else {
            ("\u{f036c}", "Micrófono activado", "Te escuchan")
        };
        v.push(("mic", json!({"id": "mic", "style": "toggle", "icon": icono, "text": texto, "subtitle": sub, "muted": m, "timeout": 1200})));
    }
    v
}

fn evento_salida(s: &Salida) -> Value {
    let audifonos = ["headphone", "headset", "hands-free"].contains(&s.forma.as_str())
        || s.nombre.contains("bluez");
    json!({"id": "audio_output", "icon": if audifonos { "\u{f02cb}" } else { "\u{f04c3}" }, "text": s.titulo,
        "subtitle": "Salida de audio", "timeout": 1800})
}

fn evento_volumen(s: &Salida) -> Value {
    let icono = match s.volumen {
        v if s.muda || v == 0 => "\u{f075f}",
        0..34 => "\u{f057f}",
        34..67 => "\u{f0580}",
        _ => "\u{f057e}",
    };
    // Pasado el 100 % el aviso se hace notar más.
    let (texto, tiempo) = if s.volumen > 100 {
        (format!("Sobrecarga {}%", s.volumen), 1700)
    } else {
        (format!("Volumen {}%", s.volumen), 1000)
    };
    json!({"id": "volume", "style": "volume", "icon": icono, "text": if s.muda { "Silenciado".into() } else { texto },
        "subtitle": s.titulo, "value": s.volumen as f64 / 100.0, "muted": s.muda, "timeout": tiempo})
}

/// La primera vez que aparece cada salida desde que se encendió el equipo: si quedó por encima de 100 %, a 30 %.
fn volumen_seguro() {
    let orden = Command::new(ayudante("volume-login"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Ok(mut hijo) = orden {
        std::thread::spawn(move || hijo.wait());
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn salida(nombre: &str, volumen: u32, muda: bool) -> Option<Salida> {
        Some(Salida {
            nombre: nombre.into(),
            titulo: "Parlantes \"A\"".into(),
            volumen,
            muda,
            ..Default::default()
        })
    }

    fn fuentes(a: &Foto, b: &Foto) -> Vec<&'static str> {
        novedades(Some(a), b).iter().map(|n| n.0).collect()
    }

    #[test]
    fn avisa_solo_de_lo_que_cambio() {
        let a = Foto {
            salida: salida("alsa", 40, false),
            mudo: Some(false),
        };
        assert!(novedades(None, &a).is_empty());
        assert!(fuentes(&a, &a).is_empty());
        assert_eq!(
            fuentes(
                &a,
                &Foto {
                    salida: salida("alsa", 42, false),
                    ..a.clone()
                }
            ),
            ["volume"]
        );
        assert_eq!(
            fuentes(
                &a,
                &Foto {
                    salida: salida("bluez", 40, false),
                    ..a.clone()
                }
            ),
            ["audio_output"]
        );
        assert_eq!(
            fuentes(
                &a,
                &Foto {
                    mudo: Some(true),
                    ..a.clone()
                }
            ),
            ["mic"]
        );
        // sin nada por un momento: ni avisa ni olvida
        assert!(fuentes(&a, &Foto::default()).is_empty());
        assert_eq!(juntar(Some(a.clone()), Foto::default()), a);
    }

    #[test]
    fn una_salida_que_se_va_un_momento_no_se_cuenta() {
        let foto = |indice, nombre, volumen| {
            let mut s = salida(nombre, volumen, false).unwrap();
            s.indice = indice;
            Foto {
                salida: Some(s),
                mudo: None,
            }
        };
        let t = Instant::now();
        let ms = Duration::from_millis;
        let audifonos = foto(1, "bluez", 94);
        // se va, pasa por otra y vuelve con otro volumen: nada que decir, y queda la nueva
        let mut espera = None;
        for (f, cuando) in [(foto(9, "alsa", 39), 0), (foto(2, "bluez", 50), 70)] {
            let mut f = f;
            asentar(Some(&audifonos), &mut f, &mut espera, t + ms(cuando));
            assert_eq!(f, audifonos);
        }
        let mut f = foto(2, "bluez", 50);
        asentar(Some(&audifonos), &mut f, &mut espera, t + ms(400));
        assert_eq!(f, audifonos); // la cuenta empezó otra vez al volver
        let mut f = foto(2, "bluez", 50);
        asentar(Some(&audifonos), &mut f, &mut espera, t + ms(470));
        assert_eq!((f.clone(), espera), (foto(2, "bluez", 50), None));
        assert!(fuentes(&audifonos, &f).is_empty());
        // y desde ahí el volumen se cuenta como siempre
        assert_eq!(fuentes(&f, &foto(2, "bluez", 52)), ["volume"]);
        // un cambio de verdad se cuenta al asentarse, sin el volumen
        let mut f = foto(9, "alsa", 39);
        asentar(Some(&audifonos), &mut f, &mut espera, t);
        assert!(fuentes(&audifonos, &f).is_empty());
        let mut f = foto(9, "alsa", 39);
        asentar(Some(&audifonos), &mut f, &mut espera, t + ASIENTO);
        assert_eq!(fuentes(&audifonos, &f), ["audio_output"]);
    }

    #[test]
    fn la_barra_sabe_si_alguien_usa_el_microfono() {
        let foto = Foto {
            salida: salida("alsa", 45, false),
            mudo: Some(false),
        };
        let mut l = Leido {
            entrada: "alsa_input.b".into(),
            entradas: vec![("alsa_input.b".into(), false)],
            titulos: vec!["Micro".into()],
            oyen: vec!["cava".into(), "Easy Effects".into()],
            ..Default::default()
        };
        let e = como_esta(&foto, &l);
        assert_eq!(
            (&e["sink"]["volume"], &e["sink"]["id"]),
            (&json!(0.45), &json!("alsa"))
        );
        assert_eq!(
            (&e["mic"]["used"], &e["mic"]["name"]),
            (&json!(false), &json!("Micro"))
        );
        l.oyen.push("Discord".into());
        assert_eq!(como_esta(&foto, &l)["mic"]["used"], true);
        l.entradas[0].1 = true; // silenciado no lo oye nadie
        assert_eq!(como_esta(&foto, &l)["mic"]["used"], false);
        l.entradas.clear();
        assert!(como_esta(&foto, &l)["mic"].is_null());
    }

    #[test]
    fn el_texto_y_el_icono_siguen_al_volumen() {
        let e = |v, m| evento_volumen(&salida("a", v, m).unwrap());
        assert_eq!(e(0, false)["icon"], "\u{f075f}");
        assert_eq!(e(33, false)["icon"], "\u{f057f}");
        assert_eq!(e(66, false)["icon"], "\u{f0580}");
        assert_eq!(e(67, false)["icon"], "\u{f057e}");
        assert_eq!(
            (
                e(120, false)["text"].as_str(),
                e(120, false)["timeout"].as_i64()
            ),
            (Some("Sobrecarga 120%"), Some(1700))
        );
        assert_eq!(
            (e(50, true)["text"].as_str(), e(50, true)["value"].as_f64()),
            (Some("Silenciado"), Some(0.5))
        );
        assert_eq!(centesimas(Volume(Volume::NORMAL.0 * 2 / 5)), 40);
    }

    #[test]
    fn el_microfono_nunca_es_el_de_easy_effects() {
        let e = |l: &[(&str, bool)]| l.iter().map(|x| (x.0.to_string(), x.1)).collect::<Vec<_>>();
        let todas = e(&[
            ("alsa_output.a.monitor", false),
            ("alsa_input.b", false),
            ("bluez_input.c", true),
            ("easyeffects_source", false),
        ]);
        assert_eq!(microfono("easyeffects_source", &todas), Some(2));
        assert_eq!(microfono("alsa_input.b", &todas), Some(1));
        assert_eq!(microfono("", &todas[..2]), Some(1));
        assert_eq!(microfono("alsa_output.a.monitor", &todas[..1]), None);
    }
}
