//! El móvil conectado por cable: quién hay, y el hilo que habla con él.
//!
//! La forma de hablar con el móvil depende del sistema (`mtp_windows`, `mtp_linux`); lo de aquí es
//! común. El móvil lo lleva un hilo propio de principio a fin: lo abre, lo lee, prepara el plan
//! de lo que se haría (para enseñarlo antes) y lo hace si se le pide. La ventana solo le manda
//! órdenes y recibe cómo va.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::sync::{self, Mode, Outcome, PcSnapshot, Plan, Progress};
use crate::wake::Waker;

#[cfg(target_os = "linux")]
use crate::mtp_linux as mtp;
#[cfg(windows)]
use crate::mtp_windows as mtp;

/// Un móvil conectado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub id: String,
    pub name: String,
}

/// Por qué no se puede usar el móvil.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenError {
    /// Bloqueado: hasta que no se desbloquea, no enseña su almacenamiento.
    Locked,
    /// Conectado para otra cosa (fotos, solo cargar…).
    NotFileTransfer,
    /// Kachiri no se ha abierto nunca en él.
    NoApp,
    /// Otro programa lo está usando (en Linux solo puede uno a la vez). Si es el explorador de
    /// archivos, se le puede pedir que lo suelte.
    #[cfg_attr(windows, allow(dead_code))]
    Busy { by: String, file_manager: bool },
    /// El sistema no deja abrirlo (en Linux, sin systemd o por una sesión remota).
    #[cfg_attr(windows, allow(dead_code))]
    NoPermission,
    /// Desenchufado.
    Gone,
    Other(String),
}

// ------------------------------------------------------------------------- quién hay

/// Móviles conectados, puestos al día por los avisos del sistema.
#[derive(Clone, Default)]
pub struct Phones(Arc<Mutex<Vec<Found>>>);

impl Phones {
    /// Mira qué hay y se apunta a los avisos del sistema. No pregunta cada cierto tiempo.
    pub fn watch(waker: Waker) -> Phones {
        let phones = Phones::default();
        let (tx, rx) = mpsc::channel::<()>();
        let list = phones.0.clone();
        let spawned = thread::Builder::new().name("moviles".into()).spawn(move || {
            mtp::watch(move || {
                let _ = tx.send(());
            });
            loop {
                let now = mtp::list();
                let changed = {
                    let mut l = list.lock().unwrap();
                    let changed = *l != now;
                    *l = now;
                    changed
                };
                if changed {
                    waker.wake();
                }
                if rx.recv().is_err() {
                    // El sistema no puede avisar: se mirará al abrir la ventana de sincronizar.
                    return;
                }
                // Los avisos llegan en ráfagas (conectar un móvil son varios): se juntan.
                let until = Instant::now() + Duration::from_millis(400);
                while rx.recv_timeout(until.saturating_duration_since(Instant::now())).is_ok() {}
            }
        });
        if spawned.is_err() {
            eprintln!("no se pudo vigilar la conexión de móviles");
        }
        phones
    }

    pub fn list(&self) -> Vec<Found> {
        self.0.lock().unwrap().clone()
    }

    /// Vuelve a mirar ahora mismo.
    pub fn refresh(&self) {
        let now = mtp::list();
        *self.0.lock().unwrap() = now;
    }
}

// ------------------------------------------------------------------------- una sesión con un móvil

enum Order {
    Plan(Box<PcSnapshot>, Mode),
    Apply(Arc<Plan>),
}

/// Lo que cuenta el hilo del móvil.
pub enum News {
    /// Leído: listo para preparar el plan.
    Ready { model: String },
    Planned(Arc<Plan>),
    Progress(Progress),
    Done(Arc<Plan>, Box<Outcome>),
    Failed(OpenError),
}

pub struct Session {
    orders: mpsc::Sender<Order>,
    news: mpsc::Receiver<News>,
    cancel: Arc<AtomicBool>,
}

impl Session {
    /// Abre un móvil y empieza a leerlo. Si está bloqueado, espera a que se desbloquee. Con
    /// `release`, antes pide al explorador de archivos que lo suelte.
    pub fn open(id: String, release: bool, waker: Waker) -> Session {
        let (orders, order_rx) = mpsc::channel();
        let (news_tx, news) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let tell = {
            let tx = news_tx.clone();
            let waker = waker.clone();
            move |n: News| {
                let ok = tx.send(n).is_ok();
                waker.wake();
                ok
            }
        };
        let tell2 = tell.clone();
        let spawned = thread::Builder::new().name("movil".into()).spawn(move || {
            #[cfg(target_os = "linux")]
            if release {
                mtp::release(&id);
            }
            #[cfg(not(target_os = "linux"))]
            let _ = release;
            run(&id, order_rx, &tell, &stop)
        });
        if let Err(e) = spawned {
            tell2(News::Failed(OpenError::Other(e.to_string())));
        }
        Session { orders, news, cancel }
    }

    pub fn plan(&self, pc: PcSnapshot, mode: Mode) {
        let _ = self.orders.send(Order::Plan(Box::new(pc), mode));
    }

    pub fn apply(&self, plan: Arc<Plan>) {
        let _ = self.orders.send(Order::Apply(plan));
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn news(&self) -> Vec<News> {
        self.news.try_iter().collect()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Cerrar la ventana a mitad de una copia la corta (sin dejar medios archivos).
        self.cancel();
    }
}

fn run(id: &str, orders: mpsc::Receiver<Order>, tell: &dyn Fn(News) -> bool, stop: &AtomicBool) {
    // Bloqueado: se avisa una vez y se espera a que lo desbloqueen (solo mientras esa ventana está
    // abierta: al cerrarla, `stop`).
    let mut told = false;
    let mut dev = loop {
        match mtp::open(id) {
            Ok(d) => break d,
            Err(OpenError::Locked) if !stop.load(Ordering::Relaxed) => {
                if !told {
                    told = true;
                    tell(News::Failed(OpenError::Locked));
                }
                thread::sleep(Duration::from_millis(1500));
            }
            Err(e) => {
                tell(News::Failed(e));
                return;
            }
        }
    };
    let phone = match sync::read_phone(&mut dev) {
        Ok(p) => p,
        Err(e) => {
            use sync::Device;
            tell(News::Failed(match e.as_str() {
                "no-app" => OpenError::NoApp,
                _ if !dev.alive() => OpenError::Gone,
                _ => OpenError::Other(e),
            }));
            return;
        }
    };
    let model = {
        use sync::Device;
        if phone.model.is_empty() { dev.name() } else { phone.model.clone() }
    };
    tell(News::Ready { model });
    while let Ok(order) = orders.recv() {
        match order {
            Order::Plan(pc, mode) => {
                let plan = sync::plan(&pc, &phone, mode);
                if !tell(News::Planned(Arc::new(plan))) {
                    return;
                }
            }
            Order::Apply(plan) => {
                let mut last = Instant::now() - Duration::from_secs(1);
                let out = sync::apply(&mut dev, &plan, &mut |p| {
                    // La ventana no necesita más de unas pocas noticias por segundo.
                    if last.elapsed() >= Duration::from_millis(120) {
                        last = Instant::now();
                        tell(News::Progress(p.clone()));
                    }
                    !stop.load(Ordering::Relaxed)
                });
                tell(News::Done(plan, Box::new(out)));
                // Lo leído del móvil ya no vale: para otra sincronización se abre otra sesión.
                return;
            }
        }
    }
}

/// Lo que tiene que saber hacer cualquier móvil, sea de verdad (Windows, con cable) o simulado
/// (Linux, `tools/fake_phone.py`). Solo escribe en `Music/Kachiri-prueba`, y lo borra al terminar.
#[cfg(test)]
pub mod testing {
    use std::io;
    use std::time::Instant;

    use crate::sync::Device;

    pub fn exercise(d: &mut dyn Device) {
        let t0 = Instant::now();
        println!("abierto: {} · libre {:?}", d.name(), d.free_space());
        assert!(d.free_space().is_some_and(|n| n > 0));
        let songs = d.list("Music/Kachiri").unwrap().unwrap_or_default();
        println!("{:?} · {} canciones; {:?}", t0.elapsed(), songs.len(), songs.first());
        println!("device.txt: {:?}", d.read("Android/media/com.dusthandler.kachiri/sync/device.txt").unwrap().map(|b| String::from_utf8_lossy(&b).into_owned()));
        assert!(d.list("Music/no existe").unwrap().is_none());
        assert!(d.read("Music/no existe.txt").unwrap().is_none());

        let dir = "Music/Kachiri-prueba";
        let deep = format!("{dir}/Señor Ñandú/Año «2026»/01 canción 🎵.txt");
        d.write(&deep, "hola".as_bytes()).unwrap();
        assert_eq!(d.read(&deep).unwrap().as_deref(), Some("hola".as_bytes()));
        d.write(&deep, "adiós, más largo".as_bytes()).unwrap();
        assert_eq!(d.read(&deep).unwrap().as_deref(), Some("adiós, más largo".as_bytes()));

        // Tamaños que acaban justo al borde de un paquete o de un trozo, y sus vecinos.
        for n in [0usize, 1, 499, 500, 501, 512, 1012, 1024, 131059, 131060, 131061, 131072, 262132] {
            let data: Vec<u8> = (0..n).map(|i| (i * 7 % 251) as u8).collect();
            let f = format!("{dir}/borde {n}.bin");
            d.write(&f, &data).unwrap_or_else(|e| panic!("{n}: {e}"));
            assert!(d.read(&f).unwrap().unwrap() == data, "{n}");
            d.delete(&f).unwrap();
        }

        // 40 MB, con la fecha del original, de ida y vuelta.
        let tmp = std::env::temp_dir().join("kachiri-mtp.flac");
        let back = std::env::temp_dir().join("kachiri-mtp-vuelta.flac");
        let data: Vec<u8> = (0..40u32 << 20).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
        std::fs::write(&tmp, &data).unwrap();
        let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_720_000_000);
        std::fs::File::options().write(true).open(&tmp).unwrap().set_modified(when).unwrap();
        let song = format!("{dir}/larga.flac");
        let t = Instant::now();
        let mut steps = 0;
        d.upload(&tmp, &song, data.len() as u64, &mut |_| { steps += 1; true }).unwrap();
        println!("subir 40 MB: {:?} en {steps} pasos", t.elapsed());
        let t = Instant::now();
        d.download(&song, &back, &mut |_| true).unwrap();
        println!("bajar 40 MB: {:?}", t.elapsed());
        assert!(std::fs::read(&back).unwrap() == data);
        let l = d.list(dir).unwrap().unwrap();
        assert_eq!(l.iter().find(|f| f.path == song).unwrap().mtime, 1_720_000_000);

        // Cancelar a mitad no deja nada.
        let cut = format!("{dir}/cortada.flac");
        let e = d.upload(&tmp, &cut, data.len() as u64, &mut |n| n < 10 << 20).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
        assert!(d.alive());
        let e = d.download(&song, &back, &mut |n| n < 10 << 20).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
        // Un archivo que cambia mientras se copia tampoco, y el móvil sigue atendiendo.
        assert!(d.upload(&tmp, &cut, data.len() as u64 + 1000, &mut |_| true).is_err());
        let l = d.list(dir).unwrap().unwrap();
        assert!(!l.iter().any(|f| f.path == cut), "{l:?}");

        // Limpiar.
        assert!(!d.remove_if_empty(dir).unwrap());
        d.delete(&song).unwrap();
        d.delete(&deep).unwrap();
        for x in [format!("{dir}/Señor Ñandú/Año «2026»"), format!("{dir}/Señor Ñandú"), dir.to_string()] {
            assert!(d.remove_if_empty(&x).unwrap(), "{x}");
        }
        let _ = std::fs::remove_file(tmp);
        let _ = std::fs::remove_file(back);
        println!("{:?} · bien", t0.elapsed());
    }
}
