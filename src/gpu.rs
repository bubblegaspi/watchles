//! La tarjeta NVIDIA, preguntando a su biblioteca (la misma que usa `nvidia-smi`) sin arrancar ningún programa.

use std::ffi::{CStr, c_char, c_int, c_uint, c_ulonglong, c_void};

type Tarjeta = *mut c_void;

#[repr(C)]
#[derive(Default)]
struct Uso {
    gpu: c_uint,
    memoria: c_uint,
}

#[repr(C)]
#[derive(Default)]
struct Memoria {
    version: c_uint,
    total: c_ulonglong,
    reservada: c_ulonglong,
    libre: c_ulonglong,
    usada: c_ulonglong,
}

pub struct Gpu {
    tarjeta: Tarjeta,
    uso: unsafe extern "C" fn(Tarjeta, *mut Uso) -> c_int,
    memoria: unsafe extern "C" fn(Tarjeta, *mut Memoria) -> c_int,
    grados: unsafe extern "C" fn(Tarjeta, c_uint, *mut c_uint) -> c_int,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lectura {
    pub uso: u32,
    pub usada: u64, // MiB
    pub total: u64,
    pub grados: u32,
}

impl Gpu {
    /// `None` si no hay tarjeta NVIDIA o le falta el controlador.
    pub fn nueva() -> Option<Gpu> {
        // SAFETY: las firmas son las de nvml.h; la biblioteca no se cierra nunca, así que las funciones siguen valiendo.
        unsafe {
            let b = libc::dlopen(
                c"libnvidia-ml.so.1".as_ptr(),
                libc::RTLD_LAZY | libc::RTLD_LOCAL,
            );
            if b.is_null() {
                return None;
            }
            let f = |nombre: &CStr| {
                let p = libc::dlsym(b, nombre.as_ptr() as *const c_char);
                (!p.is_null()).then_some(p)
            };
            let iniciar: unsafe extern "C" fn() -> c_int = std::mem::transmute(f(c"nvmlInit_v2")?);
            let primera: unsafe extern "C" fn(c_uint, *mut Tarjeta) -> c_int =
                std::mem::transmute(f(c"nvmlDeviceGetHandleByIndex_v2")?);
            let mut g = Gpu {
                tarjeta: std::ptr::null_mut(),
                uso: std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(Tarjeta, *mut Uso) -> c_int,
                >(f(c"nvmlDeviceGetUtilizationRates")?),
                memoria: std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(Tarjeta, *mut Memoria) -> c_int,
                >(f(c"nvmlDeviceGetMemoryInfo_v2")?),
                grados: std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(Tarjeta, c_uint, *mut c_uint) -> c_int,
                >(f(c"nvmlDeviceGetTemperature")?),
            };
            (iniciar() == 0 && primera(0, &mut g.tarjeta) == 0).then_some(g)
        }
    }

    pub fn leer(&self) -> Option<Lectura> {
        let (mut u, mut t) = (Uso::default(), 0);
        let mut m = Memoria {
            version: size_of::<Memoria>() as c_uint | 2 << 24,
            ..Default::default()
        };
        // SAFETY: la tarjeta es la que dio NVML y los tres destinos están vivos.
        let bien = unsafe {
            (self.uso)(self.tarjeta, &mut u) == 0
                && (self.memoria)(self.tarjeta, &mut m) == 0
                && (self.grados)(self.tarjeta, 0, &mut t) == 0
        };
        bien.then_some(Lectura {
            uso: u.gpu,
            usada: m.usada >> 20,
            total: m.total >> 20,
            grados: t,
        })
    }
}
