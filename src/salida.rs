//! Lo que se le dice a la shell: una línea entera cada vez, aunque hablen varios hilos.

use serde_json::Value;
use std::io::Write;

/// Cómo termina una fuente: `Ok` = aquí no hace falta (y por qué); `Err` = falló y hay que volver a intentarlo.
pub type Fin = Result<String, String>;

pub fn aviso(fuente: &str, ev: Value) {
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
