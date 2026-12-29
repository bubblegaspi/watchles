//! Lo que se le dice a la shell: una línea entera cada vez, aunque hablen varios hilos.

use serde_json::Value;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

/// Cómo termina una fuente: `Ok` = aquí no hace falta (y por qué); `Err` = falló y hay que volver a intentarlo.
pub type Fin = Result<String, String>;

/// Se cuenta cómo está todo, para la barra.
pub static BARRA: AtomicBool = AtomicBool::new(false);

/// Se dan los avisos.
pub static AVISOS: AtomicBool = AtomicBool::new(true);

pub fn para_la_barra() -> bool {
    BARRA.load(Ordering::Relaxed)
}

pub fn con_avisos() -> bool {
    AVISOS.load(Ordering::Relaxed)
}

/// Cuenta algo de la barra si ha cambiado.
pub fn si_cambia(nombre: &str, antes: &mut Option<Value>, ahora: Value) {
    if antes.as_ref() != Some(&ahora) {
        linea(nombre, &ahora.to_string());
        *antes = Some(ahora);
    }
}

pub fn aviso(fuente: &str, ev: Value) {
    if !con_avisos() {
        return;
    }
    linea(fuente, &ev.to_string());
}

pub fn linea(nombre: &str, datos: &str) {
    let mut s = std::io::stdout().lock();
    if writeln!(s, "{nombre} {}", datos.replace(['\n', '\r'], " "))
        .and_then(|_| s.flush())
        .is_err()
    {
        std::process::exit(0); // ya no hay nadie escuchando
    }
}

pub fn parada(nombre: &str, estado: &str, motivo: &str) {
    linea("-", &format!("{nombre} {estado} {motivo}"));
}

pub fn vuelve(nombre: &str) {
    linea("+", nombre);
}
