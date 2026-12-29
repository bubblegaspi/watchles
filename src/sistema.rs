//! Procesador, memoria, red, tarjeta gráfica y temperaturas: los números de la barra (cada 2 s) y los avisos cuando algo pasa
//! de su límite. Cada aviso sale una vez, y otra si llega a crítico; vuelve a poder salir cuando baja 10 del límite.

use crate::gpu::{Gpu, Lectura};
use crate::limites::limite;
use crate::procesos;
use crate::salida::{Fin, aviso, con_avisos, linea, para_la_barra, si_cambia};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::ffi::CStr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const USO_CRITICO: f64 = 97.0;
const GRADOS_CRITICOS: f64 = 90.0;
const MARGEN: f64 = 10.0;
const BARRA: u64 = 2;
const AVISOS: u64 = 3;
const CALOR: u64 = 5;

/// Un número con una cifra decimal y coma.
pub fn coma(n: f64) -> String {
    format!("{n:.1}").replace('.', ",")
}

pub fn vigila() -> Fin {
    let gpu = Gpu::nueva();
    let sensor = sensor();
    let (mut red, mut tics_barra, mut tics_avisos) =
        (Red::default(), procesos::tics(), procesos::tics());
    red.medir(0.0);
    let (mut cpu, mut ram, mut uso_gpu) = (Alarma::default(), Alarma::default(), Alarma::default());
    let (mut calor_cpu, mut calor_gpu) = (Alarma::default(), Alarma::default());
    let (mut minuto_cpu, mut minuto_gpu) = (Minuto::cada(CALOR), Minuto::cada(AVISOS));
    let mut fallos_gpu = 0;
    let inicio = Instant::now();
    let (mut barra, mut avisos, mut calor) = (BARRA, AVISOS, 0);
    let mut medida = Instant::now();
    let mut grabando = None;
    loop {
        let toca = barra.min(avisos).min(calor);
        std::thread::sleep(Duration::from_secs(toca).saturating_sub(inicio.elapsed()));
        let ahora = inicio.elapsed().as_secs();
        // Tras una suspensión no se recuperan las vueltas perdidas.
        let siguiente = |cada: u64| (ahora / cada + 1) * cada;
        let leida = if barra <= toca || avisos <= toca {
            gpu.as_ref().and_then(Gpu::leer)
        } else {
            None
        };
        if let (Some(_), true) = (&gpu, barra <= toca || avisos <= toca) {
            fallos_gpu = if leida.is_some() { 0 } else { fallos_gpu + 1 };
            if fallos_gpu > 10 {
                return Err("la tarjeta gráfica dejó de responder".into());
            }
        }
        if barra <= toca {
            barra = siguiente(BARRA);
            let pct = usado(&mut tics_barra);
            red.medir(medida.elapsed().as_secs_f64());
            medida = Instant::now();
            let (total, libre) = memoria().unwrap_or((0, 0));
            linea(
                "sys",
                &format!(
                    "cpu={} mem={:.1} ip={} temp={} rx={} tx={}",
                    pct as u32,
                    total.saturating_sub(libre) as f64 / 1_048_576.0,
                    red.ip,
                    sensor.as_ref().and_then(grados).unwrap_or(0.0) as u32,
                    red.baja,
                    red.sube
                ),
            );
            if let Some(Lectura {
                uso,
                usada,
                total,
                grados,
            }) = leida
            {
                linea(
                    "gpu",
                    &format!("gpu={uso} used={usada} total={total} temp={grados}"),
                );
            }
        }
        if para_la_barra() && barra > toca {
            si_cambia("recorder", &mut grabando, grabacion());
        }
        if avisos <= toca {
            avisos = siguiente(AVISOS);
            if !con_avisos() {
                continue; // lo demás es para los avisos
            }
            let pct = usado(&mut tics_avisos);
            if cpu.suena(pct, limite("cpu", "OSD_CPU_LIMIT", 90.0), USO_CRITICO) {
                aviso(
                    "system",
                    uso("cpu", "\u{f2db}", "CPU", pct, &procesos::mas_procesador()),
                );
            }
            if let Some((total, libre)) = memoria() {
                let pct = 100.0 * (1.0 - libre as f64 / total.max(1) as f64);
                if ram.suena(pct, limite("ram", "OSD_RAM_LIMIT", 90.0), USO_CRITICO) {
                    aviso(
                        "system",
                        uso("ram", "\u{efc5}", "RAM", pct, &procesos::mas_memoria()),
                    );
                }
            }
            if let Some(l) = leida {
                let (pct, t, tope) = (
                    l.uso as f64,
                    l.grados as f64,
                    limite("temp", "OSD_TEMP_LIMIT", 75.0),
                );
                minuto_gpu.apuntar(t);
                if uso_gpu.suena(pct, limite("gpu", "OSD_GPU_LIMIT", 90.0), USO_CRITICO) {
                    aviso("system", uso("gpu", "\u{f08ae}", "GPU", pct, ""));
                }
                if calor_gpu.suena(t, tope, GRADOS_CRITICOS) {
                    aviso("system", caliente("GPU", t, tope, &minuto_gpu));
                }
            }
        }
        if calor <= toca {
            calor = siguiente(CALOR);
            if let Some(t) = sensor.as_ref().and_then(grados) {
                let tope = limite("temp", "OSD_TEMP_LIMIT", 75.0);
                minuto_cpu.apuntar(t);
                if calor_cpu.suena(t, tope, GRADOS_CRITICOS) {
                    aviso("temperature", caliente("CPU", t, tope, &minuto_cpu));
                }
            }
        }
    }
}

#[derive(Default)]
struct Alarma {
    /// 0 = nada dicho, 1 = se dijo que es alto, 2 = que es crítico.
    dicho: u8,
}

impl Alarma {
    fn suena(&mut self, valor: f64, limite: f64, critico: f64) -> bool {
        let nivel = if valor > limite.max(critico) {
            2
        } else {
            (valor > limite) as u8
        };
        if nivel > self.dicho {
            self.dicho = nivel;
            return true;
        }
        if valor < limite - MARGEN {
            self.dicho = 0;
        }
        false
    }
}

/// Las temperaturas del último minuto, para la línea del aviso.
struct Minuto {
    datos: VecDeque<f64>,
    caben: usize,
}

impl Minuto {
    fn cada(segundos: u64) -> Minuto {
        Minuto {
            datos: VecDeque::new(),
            caben: (60 / segundos + 1) as usize,
        }
    }

    fn apuntar(&mut self, grados: f64) {
        if self.datos.len() == self.caben {
            self.datos.pop_front();
        }
        self.datos.push_back((grados * 10.0).round() / 1000.0);
    }
}

fn uso(id: &str, icono: &str, que: &str, pct: f64, quien: &str) -> Value {
    let critico = pct > USO_CRITICO;
    json!({"id": id, "style": "load", "what": que, "icon": icono, "text": format!("Uso de {que} alto {pct:.0}%"),
        "subtitle": quien, "value": pct / 100.0, "level": if critico { "critical" } else { "warning" },
        "timeout": if critico { 4000 } else { 2200 }})
}

fn caliente(que: &str, t: f64, tope: f64, minuto: &Minuto) -> Value {
    let critico = t > GRADOS_CRITICOS;
    json!({"id": format!("temp-{}", que.to_lowercase()), "style": "temp", "what": que, "num": t.round(),
        "limit": tope / 100.0, "hist": minuto.datos, "icon": "\u{f050f}",
        "text": format!("{que} {}caliente", if critico { "muy " } else { "" }), "value": t / 100.0,
        "level": if critico { "critical" } else { "warning" }, "timeout": if critico { 4000 } else { 2200 }})
}

/// El programa que está grabando la pantalla: su número y desde cuándo (ms). `null` si no hay ninguno.
fn grabacion() -> Value {
    // El nombre corto no pasa de 15 letras.
    const GRABAN: [&str; 3] = ["wf-recorder", "wl-screenrec", "gpu-screen-reco"];
    let graba = |p: &u32| procesos::nombre_corto(*p).is_some_and(|n| GRABAN.contains(&n.as_str()));
    let Some(pid) = procesos::numeros().filter(graba).min() else {
        return Value::Null;
    };
    json!({"pid": pid, "since": procesos::nacio(pid)})
}

/// % de procesador desde la última vez que se preguntó.
fn usado(antes: &mut Option<(u64, u64)>) -> f64 {
    let ahora = procesos::tics();
    let pct = match (*antes, ahora) {
        (Some(a), Some(b)) if b.0 > a.0 => {
            100.0 * (1.0 - b.1.saturating_sub(a.1) as f64 / (b.0 - a.0) as f64)
        }
        _ => 0.0,
    };
    *antes = ahora;
    pct.clamp(0.0, 100.0)
}

/// (total, disponible) en KiB.
fn memoria() -> Option<(u64, u64)> {
    leer_memoria(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

fn leer_memoria(t: &str) -> Option<(u64, u64)> {
    let campo = |n: &str| {
        t.lines()
            .find_map(|l| l.strip_prefix(n)?.split_whitespace().next()?.parse().ok())
    };
    Some((campo("MemTotal:")?, campo("MemAvailable:")?))
}

fn sensor() -> Option<PathBuf> {
    std::fs::read_dir("/sys/class/hwmon")
        .ok()?
        .flatten()
        .find_map(|h| {
            let nombre = std::fs::read_to_string(h.path().join("name")).ok()?;
            let vale = ["k10temp", "coretemp", "zenpower", "cpu_thermal"].contains(&nombre.trim());
            Some(h.path().join("temp1_input")).filter(|r| vale && r.exists())
        })
}

fn grados(sensor: &PathBuf) -> Option<f64> {
    Some(
        std::fs::read_to_string(sensor)
            .ok()?
            .trim()
            .parse::<f64>()
            .ok()?
            / 1000.0,
    )
}

/// La red de la ruta por defecto: su dirección y lo que baja y sube por segundo.
#[derive(Default)]
struct Red {
    interfaz: String,
    ip: String,
    bytes: (u64, u64),
    baja: u64,
    sube: u64,
}

impl Red {
    fn medir(&mut self, segundos: f64) {
        let leer = |r| std::fs::read_to_string(r).unwrap_or_default();
        let interfaz = por_defecto(&leer("/proc/net/route")).unwrap_or_default();
        let bytes = trafico(&leer("/proc/net/dev"), &interfaz).unwrap_or_default();
        let otra = interfaz != self.interfaz; // cambió: los contadores empiezan de nuevo
        let ritmo = |a: u64, b: u64| {
            if otra || segundos <= 0.0 {
                0
            } else {
                (b.saturating_sub(a) as f64 / segundos) as u64
            }
        };
        (self.baja, self.sube) = (ritmo(self.bytes.0, bytes.0), ritmo(self.bytes.1, bytes.1));
        self.ip = if interfaz.is_empty() {
            String::new()
        } else {
            direccion(&interfaz).unwrap_or_default()
        };
        (self.interfaz, self.bytes) = (interfaz, bytes);
    }
}

fn por_defecto(rutas: &str) -> Option<String> {
    rutas
        .lines()
        .skip(1)
        .filter_map(|l| {
            let c: Vec<&str> = l.split_whitespace().collect();
            let activa = u32::from_str_radix(c.get(3)?, 16).ok()? & 1 == 1;
            (*c.get(1)? == "00000000" && *c.get(7)? == "00000000" && activa)
                .then(|| (c[6].parse::<u32>().unwrap_or(0), c[0]))
        })
        .min_by_key(|r| r.0)
        .map(|r| r.1.to_string())
}

fn trafico(dev: &str, interfaz: &str) -> Option<(u64, u64)> {
    let l = dev
        .lines()
        .find_map(|l| l.trim_start().strip_prefix(interfaz)?.strip_prefix(':'))?;
    let n: Vec<u64> = l
        .split_whitespace()
        .filter_map(|v| v.parse().ok())
        .collect();
    Some((*n.first()?, *n.get(8)?))
}

/// La dirección IPv4 con su máscara: «192.168.1.5/24».
fn direccion(interfaz: &str) -> Option<String> {
    let mut lista = std::ptr::null_mut();
    // SAFETY: getifaddrs da una lista enlazada válida hasta freeifaddrs; se miran los punteros antes de usarlos y la
    // familia antes de leer cada dirección como IPv4.
    unsafe {
        if libc::getifaddrs(&mut lista) != 0 {
            return None;
        }
        let mut p = lista;
        let mut hallada = None;
        while let Some(i) = p.as_ref() {
            if !i.ifa_addr.is_null()
                && (*i.ifa_addr).sa_family == libc::AF_INET as u16
                && CStr::from_ptr(i.ifa_name).to_bytes() == interfaz.as_bytes()
            {
                let ip = |d: *const libc::sockaddr| {
                    u32::from_be((*(d as *const libc::sockaddr_in)).sin_addr.s_addr)
                };
                let mascara = if i.ifa_netmask.is_null() {
                    32
                } else {
                    ip(i.ifa_netmask).count_ones()
                };
                hallada = Some(format!(
                    "{}/{mascara}",
                    std::net::Ipv4Addr::from(ip(i.ifa_addr))
                ));
                break;
            }
            p = i.ifa_next;
        }
        libc::freeifaddrs(lista);
        hallada
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn avisa_una_vez_y_otra_si_llega_a_critico() {
        let mut a = Alarma::default();
        let mut s = |v| a.suena(v, 90.0, 97.0);
        assert!(!s(90.0));
        assert!(s(92.0));
        assert!(!s(95.0));
        assert!(s(98.0));
        assert!(!s(99.0));
        assert!(!s(85.0)); // aún cerca del límite: no se rearma
        assert!(!s(93.0));
        assert!(!s(79.0));
        assert!(s(98.0)); // de golpe a crítico: un solo aviso
        assert!(!s(92.0));
    }

    #[test]
    fn con_el_limite_sobre_lo_critico_hay_un_solo_aviso() {
        let mut a = Alarma::default();
        assert!(!a.suena(98.0, 99.0, 97.0));
        assert!(a.suena(99.5, 99.0, 97.0));
        assert!(!a.suena(99.9, 99.0, 97.0));
    }

    #[test]
    fn guarda_solo_el_ultimo_minuto() {
        let mut m = Minuto::cada(5);
        (0..40).for_each(|g| m.apuntar(g as f64));
        assert_eq!(m.datos.len(), 13);
        assert_eq!(m.datos.back(), Some(&0.39));
    }

    #[test]
    fn la_ruta_por_defecto_es_la_de_menor_metrica() {
        let t = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\n\
            wlan0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\n\
            enp3s0\t00000000\t0101A8C0\t0003\t0\t0\t100\t00000000\t0\t0\t0\n\
            enp3s0\t0001A8C0\t00000000\t0001\t0\t0\t100\t00FFFFFF\t0\t0\t0\n";
        assert_eq!(por_defecto(t).as_deref(), Some("enp3s0"));
        assert_eq!(por_defecto("Iface\n"), None);
    }

    #[test]
    fn lee_lo_que_baja_y_lo_que_sube() {
        let t = "Inter-|\n face |\n    lo: 5 0 0 0 0 0 0 0 5 0\nenp3s0:1200 9 0 0 0 0 0 0 340 7 0 0 0 0 0 0\n";
        assert_eq!(trafico(t, "enp3s0"), Some((1200, 340)));
        assert_eq!(trafico(t, "enp3"), None);
        assert_eq!(direccion("lo").as_deref(), Some("127.0.0.1/8"));
        assert_eq!(
            leer_memoria("MemTotal: 100 kB\nMemAvailable:  40 kB\n"),
            Some((100, 40))
        );
    }

    #[test]
    fn los_avisos_llevan_lo_que_la_tarjeta_dibuja() {
        let e = uso("cpu", "x", "CPU", 98.4, "ffmpeg usa 71%");
        assert_eq!(
            (e["text"].as_str(), e["level"].as_str()),
            (Some("Uso de CPU alto 98%"), Some("critical"))
        );
        let mut m = Minuto::cada(5);
        m.apuntar(80.0);
        let e = caliente("CPU", 80.2, 75.0, &m);
        assert_eq!(
            (e["id"].as_str(), e["text"].as_str(), e["num"].as_f64()),
            (Some("temp-cpu"), Some("CPU caliente"), Some(80.0))
        );
        assert_eq!(coma(6.14), "6,1");
    }
}
