//! Enterarse de lo que cambia en unas carpetas (inotify).

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use rustix::io::Errno;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub struct Vigia {
    fd: OwnedFd,
    carpetas: HashMap<i32, PathBuf>,
    que: WatchFlags,
    dentro: bool,
}

pub struct Cambio {
    pub ruta: PathBuf,
    pub salio: bool,
    /// Vino de otra carpeta (o con otro nombre), en vez de escribirse aquí.
    pub movido: bool,
}

impl Vigia {
    /// `dentro`: también las carpetas de dentro, y las que aparezcan después.
    pub fn nuevo(carpetas: &[PathBuf], que: WatchFlags, dentro: bool) -> Result<Vigia, String> {
        let fd = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)
            .map_err(|e| e.to_string())?;
        let mut v = Vigia {
            fd,
            carpetas: HashMap::new(),
            que,
            dentro,
        };
        for c in carpetas {
            v.anadir(c).map_err(|e| format!("{}: {e}", c.display()))?;
        }
        Ok(v)
    }

    fn anadir(&mut self, carpeta: &Path) -> rustix::io::Result<()> {
        let mut que = self.que | WatchFlags::ONLYDIR;
        if self.dentro {
            que |= WatchFlags::CREATE | WatchFlags::MOVED_TO | WatchFlags::MOVED_FROM;
        }
        let n = inotify::add_watch(&self.fd, carpeta, que)?;
        self.carpetas.insert(n, carpeta.to_path_buf());
        if self.dentro {
            for e in std::fs::read_dir(carpeta).into_iter().flatten().flatten() {
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    let _ = self.anadir(&e.path());
                }
            }
        }
        Ok(())
    }

    /// Una carpeta que se fue a otro sitio: su ruta ya no es la que se apuntó.
    fn olvidar(&mut self, carpeta: &Path) {
        let fuera: Vec<i32> = self
            .carpetas
            .iter()
            .filter(|c| c.1.starts_with(carpeta))
            .map(|c| *c.0)
            .collect();
        for n in fuera {
            let _ = inotify::remove_watch(&self.fd, n);
            self.carpetas.remove(&n);
        }
    }

    /// Los cambios que haya, esperando como mucho `espera` (sin ella, lo que haga falta). Vacío = se acabó el tiempo.
    pub fn cambios(&mut self, espera: Option<Duration>) -> Result<Vec<Cambio>, String> {
        let tiempo = espera.map(|d| Timespec {
            tv_sec: d.as_secs() as i64,
            tv_nsec: d.subsec_nanos() as i64,
        });
        match poll(&mut [PollFd::new(&self.fd, PollFlags::IN)], tiempo.as_ref()) {
            Ok(0) | Err(Errno::INTR) => return Ok(Vec::new()),
            Ok(_) => {}
            Err(e) => return Err(e.to_string()),
        }
        let mut crudos = Vec::new();
        let mut memoria = [std::mem::MaybeUninit::uninit(); 4096];
        let mut lector = inotify::Reader::new(&self.fd, &mut memoria);
        loop {
            match lector.next() {
                Ok(e) => crudos.push((
                    e.wd(),
                    e.events(),
                    e.file_name()
                        .map(|n| OsStr::from_bytes(n.to_bytes()).to_owned()),
                )),
                Err(Errno::AGAIN) => break,
                Err(Errno::INTR) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        let mut salida = Vec::new();
        for (n, e, nombre) in crudos {
            if e.contains(ReadFlags::IGNORED) {
                self.carpetas.remove(&n);
                if self.carpetas.is_empty() {
                    return Err("la carpeta ya no está".into());
                }
                continue;
            }
            let (Some(carpeta), Some(nombre)) = (self.carpetas.get(&n), nombre) else {
                continue;
            };
            let ruta = carpeta.join(nombre);
            if e.contains(ReadFlags::ISDIR) {
                if self.dentro && e.contains(ReadFlags::MOVED_FROM) {
                    self.olvidar(&ruta);
                } else if self.dentro && e.intersects(ReadFlags::CREATE | ReadFlags::MOVED_TO) {
                    let _ = self.anadir(&ruta);
                }
                continue;
            }
            if e.contains(ReadFlags::CREATE) {
                continue; // aún vacío: interesa cuando se termina de escribir
            }
            let salio = e.intersects(ReadFlags::MOVED_FROM | ReadFlags::DELETE);
            salida.push(Cambio {
                ruta,
                salio,
                movido: e.contains(ReadFlags::MOVED_TO),
            });
        }
        Ok(salida)
    }
}

/// Lo que llega entero a una carpeta: escrito y cerrado, o movido a ella.
pub const LLEGA: WatchFlags = WatchFlags::CLOSE_WRITE.union(WatchFlags::MOVED_TO);

pub fn nombre(ruta: &Path) -> String {
    ruta.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

pub fn acaba_en(nombre: &str, finales: &[&str]) -> bool {
    let n = nombre.to_lowercase();
    finales.iter().any(|f| n.ends_with(f))
}

/// Nombres de lo que aún se está descargando.
pub const A_MEDIAS: [&str; 6] = [
    ".part",
    ".crdownload",
    ".tmp",
    ".download",
    ".opdownload",
    ".aria2",
];

#[cfg(test)]
pub mod pruebas {
    use super::*;

    pub fn carpeta(nombre: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("watchles-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn vistos(v: &mut Vigia) -> Vec<(String, bool, bool)> {
        let mut s = Vec::new();
        loop {
            let c = v.cambios(Some(Duration::from_millis(60))).unwrap();
            if c.is_empty() {
                return s;
            }
            s.extend(c.iter().map(|c| (nombre(&c.ruta), c.salio, c.movido)));
        }
    }

    #[test]
    fn ve_lo_escrito_y_lo_movido_pero_no_lo_que_empieza() {
        let d = carpeta("vigia");
        let mut v = Vigia::nuevo(std::slice::from_ref(&d), LLEGA, false).unwrap();
        std::fs::write(d.join("a.part"), "x").unwrap();
        std::fs::rename(d.join("a.part"), d.join("a.png")).unwrap();
        std::fs::create_dir(d.join("sub")).unwrap();
        std::fs::write(d.join("sub/b"), "x").unwrap();
        assert_eq!(
            vistos(&mut v),
            [
                ("a.part".into(), false, false),
                ("a.png".into(), false, true)
            ]
        );
        std::fs::remove_dir_all(&d).unwrap();
        assert!(v.cambios(Some(Duration::from_millis(60))).is_err());
    }

    #[test]
    fn sigue_las_carpetas_nuevas_y_las_que_cambian_de_nombre() {
        let d = carpeta("dentro");
        std::fs::create_dir(d.join("uno")).unwrap();
        let mut v = Vigia::nuevo(std::slice::from_ref(&d), LLEGA, true).unwrap();
        std::fs::create_dir(d.join("dos")).unwrap();
        assert!(vistos(&mut v).is_empty());
        std::fs::write(d.join("uno/a"), "x").unwrap();
        std::fs::write(d.join("dos/b"), "x").unwrap();
        assert_eq!(vistos(&mut v).len(), 2);
        std::fs::rename(d.join("uno"), d.join("tres")).unwrap();
        assert!(vistos(&mut v).is_empty());
        std::fs::write(d.join("tres/c"), "x").unwrap();
        let c = v.cambios(Some(Duration::from_millis(60))).unwrap();
        assert_eq!(c[0].ruta, d.join("tres/c"));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
