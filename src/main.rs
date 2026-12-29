//! Un solo proceso que vigila el equipo y se lo cuenta a la shell, una línea por novedad:
//!
//!   volume {"id":"volume",…}      un aviso de la fuente «volume»
//!   sys cpu=3 mem=6.1 …           datos para la barra (sys, gpu, caps, sessions)
//!   - usb retry motivo            una fuente se paró: done (aquí no hace falta) o retry (se vuelve a intentar)
//!   + usb                         y ya funciona otra vez
//!
//! `watchles --barra` no da avisos: solo cuenta cómo está todo, con más cosas (sound, bt, mouse, keyboard, recorder, halves).
//! `watchles --barra --avisos` hace las dos cosas.
//! `watchles --lista` dice qué fuentes dan avisos. `watchles usb volume` arranca solo esas, para probar.

mod bluetooth;
mod capturas;
mod carpetas;
mod claude;
mod descargas;
mod fondos;
mod gpu;
mod limites;
mod luces;
mod musica;
mod procesos;
mod raton;
mod salida;
mod sistema;
mod sonido;
mod tema;
mod usb;

use salida::Fin;
use std::time::{Duration, Instant};

type Fuente = fn() -> Fin;

/// Cada hilo con lo que da. Un hilo puede ser varias fuentes a la vez: comparten lo que leen.
const HILOS: &[(&[&str], Fuente)] = &[
    (&["volume", "mic", "audio_output"], sonido::vigila),
    (&["locks"], luces::vigila),
    (&["system", "temperature"], sistema::vigila),
    (&["media"], musica::vigila),
    (&["bluetooth"], bluetooth::vigila),
    (&["bt_battery"], bluetooth::vigila_bateria),
    (&["mouse_battery"], raton::vigila),
    (&["usb"], usb::vigila),
    (&["capture"], capturas::vigila),
    (&["downloads"], descargas::vigila),
    (&["wallpapers"], fondos::vigila),
    (&["theme"], tema::vigila),
    (&["claude"], claude::vigila_avisos),
    (&["sessions"], claude::vigila_sesiones),
];

/// Los de `--barra`.
const DE_LA_BARRA: &[(&[&str], Fuente)] = &[
    (&["sound"], sonido::vigila),
    (&["caps"], luces::vigila),
    (&["sys", "gpu", "recorder"], sistema::vigila),
    (&["sessions"], claude::vigila_sesiones),
    (&["bt"], bluetooth::vigila_aparatos),
    (&["mouse"], raton::vigila_carga),
    (&["keyboard"], raton::vigila_teclado),
    (&["halves"], descargas::vigila_a_medias),
];

/// De `HILOS`, los que ya están en `DE_LA_BARRA` con otro nombre: el mismo hilo da también sus avisos.
const COMPARTIDOS: [&str; 4] = ["volume", "locks", "system", "sessions"];

fn main() {
    let pedidas: Vec<String> = std::env::args().skip(1).collect();
    if pedidas.iter().any(|a| a == "--lista") {
        let mut nombres: Vec<_> = HILOS
            .iter()
            .flat_map(|h| h.0)
            .filter(|n| **n != "sessions")
            .collect();
        nombres.sort();
        nombres.iter().for_each(|n| println!("{n}"));
        return;
    }
    let (barra, avisos) = match pedidas.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--barra"] => (true, false),
        ["--barra", "--avisos"] => (true, true),
        _ => (false, true),
    };
    salida::BARRA.store(barra, std::sync::atomic::Ordering::Relaxed);
    salida::AVISOS.store(avisos, std::sync::atomic::Ordering::Relaxed);
    let elegidos: Vec<_> = if barra { DE_LA_BARRA } else { HILOS }
        .iter()
        .filter(|h| {
            barra || pedidas.is_empty() || h.0.iter().any(|n| pedidas.iter().any(|p| p == n))
        })
        .chain(
            HILOS
                .iter()
                .filter(|h| barra && avisos && !COMPARTIDOS.contains(&h.0[0])),
        )
        .collect();
    if elegidos.is_empty() {
        eprintln!(
            "watchles: no conozco «{}» (mira watchles --lista)",
            pedidas.join(" ")
        );
        std::process::exit(2);
    }
    morir_con_la_shell();
    // Una sola reserva de memoria para todos los hilos: hacen poco y casi nunca a la vez.
    // SAFETY: antes de crear ningún hilo.
    unsafe { libc::mallopt(libc::M_ARENA_MAX, 1) };
    // Un fallo dentro de una fuente se cuenta por la salida, como los demás.
    std::panic::set_hook(Box::new(|_| {}));
    let hilos: Vec<_> = elegidos
        .into_iter()
        .map(|&(nombres, fuente)| {
            std::thread::Builder::new()
                .name(nombres[0].into())
                .stack_size(512 * 1024)
                .spawn(move || sostener(nombres, fuente))
                .expect("no se pudo crear un hilo")
        })
        .collect();
    for h in hilos {
        let _ = h.join();
    }
    // Todas terminaron porque aquí no hacen falta: se queda quieto, para que la shell no lo arranque otra vez.
    loop {
        std::thread::park();
    }
}

/// Si la shell se cierra, aunque sea de golpe, este proceso también.
fn morir_con_la_shell() {
    let madre = std::os::unix::process::parent_id();
    // SAFETY: llamada sin punteros.
    unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) };
    if std::os::unix::process::parent_id() != madre {
        std::process::exit(0);
    }
}

/// Mantiene una fuente en marcha: si falla la vuelve a arrancar, cada vez con más calma (de 1 a 30 s).
fn sostener(nombres: &[&str], fuente: Fuente) {
    let mut fallos = 0u32;
    loop {
        let desde = Instant::now();
        let fin = std::panic::catch_unwind(fuente).unwrap_or_else(|p| {
            let que = p
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()));
            Err(format!("fallo interno: {}", que.unwrap_or_default()))
        });
        let motivo = match fin {
            Ok(no_hace_falta) => {
                return nombres
                    .iter()
                    .for_each(|n| salida::parada(n, "done", &no_hace_falta));
            }
            Err(motivo) => motivo,
        };
        nombres
            .iter()
            .for_each(|n| salida::parada(n, "retry", &motivo));
        fallos = if desde.elapsed() > Duration::from_secs(60) {
            1
        } else {
            fallos + 1
        };
        std::thread::sleep(espera(fallos));
        nombres.iter().for_each(|n| salida::vuelve(n));
    }
}

fn espera(fallos: u32) -> Duration {
    Duration::from_secs((1u64 << (fallos.clamp(1, 6) - 1)).min(30))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn cada_fallo_espera_mas_hasta_medio_minuto() {
        let s: Vec<u64> = (1..9).map(|n| espera(n).as_secs()).collect();
        assert_eq!(s, [1, 2, 4, 8, 16, 30, 30, 30]);
    }

    #[test]
    fn ningun_hilo_se_arranca_dos_veces() {
        for h in HILOS {
            let esta = DE_LA_BARRA.iter().any(|b| std::ptr::fn_addr_eq(b.1, h.1));
            assert_eq!(esta, COMPARTIDOS.contains(&h.0[0]), "{}", h.0[0]);
        }
    }

    #[test]
    fn ninguna_fuente_esta_repetida() {
        for hilos in [HILOS, DE_LA_BARRA] {
            let mut n: Vec<_> = hilos.iter().flat_map(|h| h.0).collect();
            let antes = n.len();
            n.sort();
            n.dedup();
            assert_eq!(n.len(), antes);
        }
    }
}
