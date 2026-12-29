//! Qué programa gasta más, para decirlo en los avisos de uso alto. Los hilos y ayudantes de un programa suman juntos.

use std::collections::HashMap;
use std::time::Duration;

/// Su propio nombre dice poco: vale más el del proceso.
const INTERPRETES: [&str; 7] = ["python", "wine", "bash", "node", "java", "electron", "perl"];

pub fn numeros() -> impl Iterator<Item = u32> {
    std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
}

pub fn leer(pid: u32, archivo: &str) -> Option<String> {
    std::fs::read(format!("/proc/{pid}/{archivo}"))
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

pub fn nombre_corto(pid: u32) -> Option<String> {
    leer(pid, "comm").map(|c| c.trim_end_matches('\n').to_string())
}

/// Los campos de `stat` después del nombre (que puede llevar espacios y paréntesis): el 0 es el estado.
pub fn campos(pid: u32) -> Option<Vec<String>> {
    Some(
        tras_nombre(&leer(pid, "stat")?)?
            .split_whitespace()
            .map(str::to_string)
            .collect(),
    )
}

/// Cuándo empezó un proceso, en milisegundos de reloj.
pub fn nacio(pid: u32) -> Option<u64> {
    let tics: f64 = campos(pid)?.get(19)?.parse().ok()?;
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    let encendido: f64 = stat
        .lines()
        .find_map(|l| l.strip_prefix("btime "))?
        .trim()
        .parse()
        .ok()?;
    // SAFETY: llamada sin punteros.
    let por_segundo = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
    Some(((encendido + tics / por_segundo) * 1000.0) as u64)
}

fn tras_nombre(stat: &str) -> Option<&str> {
    stat.rsplit_once(')').map(|p| p.1)
}

fn programas() -> Vec<(u32, String)> {
    numeros()
        .filter_map(|p| {
            let corto = nombre_corto(p)?.trim().to_string();
            let exe = std::fs::read_link(format!("/proc/{p}/exe")).ok();
            let exe = exe.and_then(|e| {
                Some(
                    e.file_name()?
                        .to_string_lossy()
                        .trim_end_matches(" (deleted)")
                        .to_string(),
                )
            });
            Some((p, elegir_nombre(exe, corto)))
        })
        .collect()
}

fn elegir_nombre(exe: Option<String>, corto: String) -> String {
    exe.filter(|e| !e.is_empty() && !INTERPRETES.iter().any(|i| e.starts_with(i)))
        .unwrap_or(corto)
}

/// (todo, parado) en tics desde que se encendió.
pub fn tics() -> Option<(u64, u64)> {
    sumar_tics(&std::fs::read_to_string("/proc/stat").ok()?)
}

fn sumar_tics(stat: &str) -> Option<(u64, u64)> {
    let f: Vec<u64> = stat
        .lines()
        .next()?
        .split_whitespace()
        .skip(1)
        .filter_map(|n| n.parse().ok())
        .collect();
    (f.len() >= 5).then(|| (f.iter().sum(), f[3] + f[4]))
}

/// «ffmpeg usa 71%»: el que más procesador usa en el próximo medio segundo. Vacío si ninguno destaca.
pub fn mas_procesador() -> String {
    let programas = programas();
    let gastado = || {
        let mut t: HashMap<&str, u64> = HashMap::new();
        for (p, n) in &programas {
            let Some(c) = campos(*p) else { continue };
            let tics = |i: usize| c.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            *t.entry(n).or_default() += tics(11) + tics(12);
        }
        t
    };
    let (antes, t0) = (gastado(), tics());
    std::thread::sleep(Duration::from_millis(500));
    let (luego, t1) = (gastado(), tics());
    let (Some(t0), Some(t1)) = (t0, t1) else {
        return String::new();
    };
    let todo = t1.0.saturating_sub(t0.0);
    let Some((nombre, usado)) = luego
        .iter()
        .map(|(n, t)| (*n, t.saturating_sub(antes.get(n).copied().unwrap_or(0))))
        .max_by_key(|x| x.1)
    else {
        return String::new();
    };
    let pct = 100.0 * usado as f64 / todo.max(1) as f64;
    if pct >= 1.0 {
        format!("{nombre} usa {pct:.0}%")
    } else {
        String::new()
    }
}

/// «helium usa 6,1 GB». La memoria compartida se reparte entre quienes la usan: un navegador no cuenta muchas veces.
pub fn mas_memoria() -> String {
    let mut grupos: HashMap<String, (u64, Vec<u32>)> = HashMap::new();
    for (p, n) in programas() {
        let paginas =
            leer(p, "statm").and_then(|s| s.split_whitespace().nth(1)?.parse::<u64>().ok());
        let g = grupos.entry(n).or_default();
        g.0 += paginas.unwrap_or(0);
        g.1.push(p);
    }
    let mut orden: Vec<_> = grupos.into_iter().collect();
    orden.sort_by_key(|g| std::cmp::Reverse(g.1.0));
    // Leer la parte exacta es lento: solo la de los que más parecen usar.
    let mejor = orden
        .into_iter()
        .take(4)
        .map(|(n, (_, pids))| {
            (
                n,
                pids.into_iter()
                    .filter_map(|p| parte(&leer(p, "smaps_rollup")?))
                    .sum::<u64>(),
            )
        })
        .max_by_key(|x| x.1);
    match mejor {
        Some((n, kb)) if kb > 104_857 => format!(
            "{n} usa {} GB",
            crate::sistema::coma(kb as f64 / 1_048_576.0)
        ),
        _ => String::new(),
    }
}

fn parte(rollup: &str) -> Option<u64> {
    rollup
        .lines()
        .find_map(|l| l.strip_prefix("Pss:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_nombre_puede_llevar_parentesis() {
        let c: Vec<_> = tras_nombre("12 (a (b) c) S 7 1")
            .unwrap()
            .split_whitespace()
            .collect();
        assert_eq!(c, ["S", "7", "1"]);
        assert_eq!(
            campos(std::process::id()).unwrap()[1],
            std::os::unix::process::parent_id().to_string()
        );
    }

    #[test]
    fn un_interprete_se_llama_como_su_proceso() {
        assert_eq!(
            elegir_nombre(Some("python3.13".into()), "yt-dlp".into()),
            "yt-dlp"
        );
        assert_eq!(
            elegir_nombre(Some("helium".into()), "Web Content".into()),
            "helium"
        );
        assert_eq!(elegir_nombre(None, "kworker".into()), "kworker");
    }

    #[test]
    fn suma_los_tics() {
        assert_eq!(
            sumar_tics("cpu  10 0 5 80 5 0 0 0 0 0\ncpu0 1"),
            Some((100, 85))
        );
        assert_eq!(sumar_tics(""), None);
        assert_eq!(parte("x\nRss: 9 kB\nPss:   42 kB\n"), Some(42));
    }
}
