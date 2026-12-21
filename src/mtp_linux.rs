//! El móvil por cable en Linux.
//!
//! - Qué móviles hay: lo que cuenta el sistema en `/sys/bus/usb`, sin tocarlos.
//! - Cuándo cambian: los avisos del propio kernel (netlink). No se pregunta cada cierto tiempo.
//! - Hablar con ellos: MTP (`mtp`) sobre usbfs (`/dev/bus/usb`). systemd ya da permiso sobre los
//!   móviles a quien está sentado delante del equipo; no hace falta instalar nada.
//!
//! Solo un programa a la vez puede hablar con el móvil. Si lo tiene el explorador de archivos, se
//! dice cuál es y se le puede pedir que lo suelte (`release`).

use std::ffi::{c_uint, c_void};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use crate::i18n::tr;
use crate::mtp::{self, Data, Link, MtpDevice, Reply};
use crate::phone::{Found, OpenError};

const SYS: &str = "/sys/bus/usb/devices";

// ------------------------------------------------------------------------- qué móviles hay

fn attr(dir: &Path, name: &str) -> String {
    fs::read_to_string(dir.join(name)).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// La parte MTP de un dispositivo USB: Android la llama siempre así ("MTP").
fn mtp_interface(dev: &Path) -> Option<PathBuf> {
    fs::read_dir(dev).ok()?.flatten().map(|e| e.path()).find(|p| {
        p.join("bInterfaceNumber").exists() && attr(p, "interface").to_ascii_uppercase().contains("MTP")
    })
}

/// Móviles conectados ahora mismo en modo "Transferencia de archivos".
pub fn list() -> Vec<Found> {
    let mut out: Vec<Found> = fs::read_dir(SYS)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let dir = e.path();
            let port = e.file_name().into_string().ok()?;
            // 05ac es Apple: el iPhone solo enseña sus fotos y no hay Kachiri para él.
            if port.contains(':') || attr(&dir, "idVendor") == "05ac" {
                return None;
            }
            mtp_interface(&dir)?;
            let name = attr(&dir, "product").replace('_', " ");
            // Algunos fabricantes no dicen el modelo ("SAMSUNG_Android"): ya lo dirá la app.
            let name = if name.is_empty() || name.contains("Android") { "Android".into() } else { name };
            // Con el número que le toca al enchufarlo: si se vuelve a conectar, es otro.
            Some(Found { id: format!("{port}/{}", attr(&dir, "devnum")), name })
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Llama a `f` cuando se conecta o desconecta algo por USB.
pub fn watch(f: impl Fn() + Send + Sync + 'static) {
    let sock = unsafe {
        let fd = libc::socket(libc::AF_NETLINK, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, libc::NETLINK_KOBJECT_UEVENT);
        if fd < 0 {
            return;
        }
        let sock = OwnedFd::from_raw_fd(fd);
        let mut addr: libc::sockaddr_nl = std::mem::zeroed();
        addr.nl_family = libc::AF_NETLINK as u16;
        addr.nl_groups = 1; // los avisos del kernel
        let size = std::mem::size_of_val(&addr) as libc::socklen_t;
        if libc::bind(fd, &raw const addr as *const libc::sockaddr, size) != 0 {
            return;
        }
        sock
    };
    let _ = thread::Builder::new().name("usb".into()).spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            let n = unsafe { libc::recv(sock.as_raw_fd(), buf.as_mut_ptr() as *mut c_void, buf.len(), 0) };
            if n < 0 {
                match io::Error::last_os_error().raw_os_error() {
                    Some(libc::EINTR) => continue,
                    // Tantos avisos juntos que se ha perdido alguno: se mira por si acaso.
                    Some(libc::ENOBUFS) => f(),
                    _ => return,
                }
                continue;
            }
            // "add@/devices/…" y después CLAVE=valor, separados por ceros.
            if buf[..n as usize].split(|&b| b == 0).any(|s| s == b"SUBSYSTEM=usb") {
                f();
            }
        }
    });
}

// ------------------------------------------------------------------------- quién lo tiene abierto

fn node_of(id: &str) -> Option<(PathBuf, PathBuf)> {
    let (port, num) = id.split_once('/')?;
    let dir = Path::new(SYS).join(port);
    // Desenchufado (o vuelto a enchufar) desde que se vio.
    if attr(&dir, "devnum") != num {
        return None;
    }
    let bus: u32 = attr(&dir, "busnum").parse().ok()?;
    let dev: u32 = num.parse().ok()?;
    Some((dir, PathBuf::from(format!("/dev/bus/usb/{bus:03}/{dev:03}"))))
}

/// Programas que tienen abierto un dispositivo: (proceso, nombre).
fn holders(node: &Path) -> Vec<(i32, String)> {
    let me = std::process::id() as i32;
    fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok())
        .filter(|&pid| pid != me)
        .filter(|pid| {
            fs::read_dir(format!("/proc/{pid}/fd"))
                .is_ok_and(|d| d.flatten().any(|f| fs::read_link(f.path()).is_ok_and(|l| l == node)))
        })
        .map(|pid| (pid, attr(Path::new(&format!("/proc/{pid}")), "comm")))
        .collect()
}

/// Los servicios de los exploradores de archivos, que lo abren solos y se vuelven a abrir solos
/// cuando hacen falta: el de GNOME y compañía (gvfs) y el de KDE (kio).
fn is_file_manager(name: &str) -> bool {
    name == "gvfsd-mtp" || name.starts_with("kiod") || name.starts_with("kioslave") || name.starts_with("kioworker")
}

fn busy(node: &Path) -> OpenError {
    let who = holders(node);
    OpenError::Busy {
        file_manager: !who.is_empty() && who.iter().all(|(_, n)| is_file_manager(n)),
        by: who.into_iter().map(|(_, n)| n).find(|n| !is_file_manager(n)).unwrap_or_default(),
    }
}

/// Pide al explorador de archivos que suelte el móvil. Solo a sus servicios, nunca a otro programa.
pub fn release(id: &str) {
    let Some((dir, node)) = node_of(id) else { return };
    let who = holders(&node);
    if who.iter().any(|(_, n)| n == "gvfsd-mtp") {
        // Lo mismo que "Expulsar" en el explorador: si está copiando algo, se niega.
        let serial = attr(&dir, "serial");
        let text = Command::new("gio").args(["mount", "-l"]).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        let mounts: Vec<&str> = text.split_whitespace().filter(|w| w.starts_with("mtp://")).collect();
        let mine: Vec<&str> = mounts.iter().copied().filter(|m| !serial.is_empty() && m.contains(&serial)).collect();
        for m in if mine.is_empty() { mounts } else { mine } {
            let _ = Command::new("gio").args(["mount", "-u", m]).output();
        }
    }
    for (pid, name) in &who {
        // KDE no tiene un "Expulsar" para móviles: se cierra su servicio, que vuelve cuando se usa.
        if is_file_manager(name) && name != "gvfsd-mtp" {
            unsafe { libc::kill(*pid, libc::SIGTERM) };
        }
    }
    let until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < until && !holders(&node).is_empty() {
        thread::sleep(Duration::from_millis(100));
    }
}

// ------------------------------------------------------------------------- usbfs

const fn ioc(dir: u32, nr: u32, size: usize) -> u32 {
    (dir << 30) | ((size as u32) << 16) | ((b'U' as u32) << 8) | nr
}

#[repr(C)]
struct Control {
    kind: u8,
    request: u8,
    value: u16,
    index: u16,
    len: u16,
    timeout: u32,
    data: *mut c_void,
}

#[repr(C)]
struct Bulk {
    ep: c_uint,
    len: c_uint,
    timeout: c_uint,
    data: *mut c_void,
}

const CONTROL: u32 = ioc(3, 0, std::mem::size_of::<Control>());
const BULK: u32 = ioc(3, 2, std::mem::size_of::<Bulk>());
const CLAIM: u32 = ioc(2, 15, 4);
const RELEASE: u32 = ioc(2, 16, 4);
const RESET: u32 = ioc(0, 20, 0);
const CLEAR_HALT: u32 = ioc(2, 21, 4);

/// Trozo de cada envío. Múltiplo de cualquier tamaño de paquete USB.
const CHUNK: usize = 128 * 1024;
const HEAD: usize = 12;
/// Lo que se espera a que el móvil conteste. Borrar o guardar un archivo grande le puede llevar.
const WAIT: u32 = 30_000;

const COMMAND: u16 = 1;
const DATA: u16 = 2;
const RESPONSE: u16 = 3;

pub struct Usb {
    fd: File,
    interface: u32,
    ep_in: u8,
    ep_out: u8,
    packet_in: usize,
    packet_out: usize,
    transaction: u32,
    timeout: u32,
    buf: Vec<u8>,
}

fn usb_err(e: io::Error) -> io::Error {
    match e.raw_os_error() {
        Some(libc::ENODEV | libc::ESHUTDOWN | libc::ENOENT | libc::EPROTO) => io::Error::new(io::ErrorKind::NotConnected, tr("se ha desconectado el móvil")),
        Some(libc::ETIMEDOUT) => io::Error::new(io::ErrorKind::TimedOut, tr("el móvil no contesta")),
        _ => e,
    }
}

impl Usb {
    fn ioctl<T>(&self, op: u32, arg: *mut T) -> io::Result<usize> {
        loop {
            let r = unsafe { libc::ioctl(self.fd.as_raw_fd(), op as _, arg) };
            if r >= 0 {
                return Ok(r as usize);
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(e);
            }
        }
    }

    fn bulk(&self, ep: u8, data: *mut u8, len: usize, timeout: u32) -> io::Result<usize> {
        let go = || self.ioctl(BULK, &mut Bulk { ep: ep as c_uint, len: len as c_uint, timeout, data: data as *mut c_void });
        match go() {
            // El móvil ha cortado este canal: se reabre y se repite una vez.
            Err(e) if e.raw_os_error() == Some(libc::EPIPE) => {
                let mut n = ep as c_uint;
                self.ioctl(CLEAR_HALT, &mut n).map_err(usb_err)?;
                go().map_err(usb_err)
            }
            r => r.map_err(usb_err),
        }
    }

    fn write(&self, data: &[u8]) -> io::Result<()> {
        let mut at = 0;
        while at < data.len() {
            at += self.bulk(self.ep_out, data[at..].as_ptr() as *mut u8, data.len() - at, self.timeout)?;
        }
        Ok(())
    }

    fn control(&self, kind: u8, request: u8, data: &mut [u8]) -> io::Result<usize> {
        let mut c = Control {
            kind,
            request,
            value: 0,
            index: self.interface as u16,
            len: data.len() as u16,
            timeout: 1000,
            data: data.as_mut_ptr() as *mut c_void,
        };
        self.ioctl(CONTROL, &mut c)
    }

    /// Tira lo que el móvil tuviera a medio decir a otro programa.
    fn drain(&mut self) {
        let _ = self.control(0x21, 0x66, &mut []); // "olvida lo que estuvieras haciendo"
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            let (ep, p) = (self.ep_in, self.buf.as_mut_ptr());
            if self.bulk(ep, p, CHUNK, 150).is_err() {
                break;
            }
        }
    }

    fn header(&self, kind: u16, code: u16, len: u64) -> [u8; HEAD] {
        let mut h = [0u8; HEAD];
        h[..4].copy_from_slice(&u32::try_from(len).unwrap_or(u32::MAX).to_le_bytes());
        h[4..6].copy_from_slice(&kind.to_le_bytes());
        h[6..8].copy_from_slice(&code.to_le_bytes());
        h[8..].copy_from_slice(&self.transaction.to_le_bytes());
        h
    }

    fn send_data(&mut self, op: u16, size: u64, from: &mut dyn Read, progress: &mut dyn FnMut(u64)) -> io::Result<()> {
        let head = self.header(DATA, op, HEAD as u64 + size);
        let mut buf = std::mem::take(&mut self.buf);
        buf.resize(CHUNK, 0);
        buf[..HEAD].copy_from_slice(&head);
        let mut fill = HEAD;
        let mut left = size;
        let r = (|| {
            loop {
                while fill < CHUNK && left > 0 {
                    let want = left.min((CHUNK - fill) as u64) as usize;
                    match from.read(&mut buf[fill..fill + want]) {
                        Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                        Ok(n) => {
                            fill += n;
                            left -= n as u64;
                        }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                        Err(e) => return Err(e),
                    }
                }
                self.write(&buf[..fill])?;
                progress(size - left);
                if left == 0 {
                    // Justo hasta el borde de un paquete: uno vacío dice que ya está todo.
                    if fill % self.packet_out == 0 {
                        self.bulk(self.ep_out, buf.as_mut_ptr(), 0, self.timeout)?;
                    }
                    return Ok(());
                }
                fill = 0;
            }
        })();
        self.buf = buf;
        r
    }

    /// Lee un bloque: cabecera y, si son datos, su contenido a `to`. Devuelve (tipo, código, resto).
    fn receive(&mut self, mut to: Option<(&mut dyn io::Write, &mut dyn FnMut(u64))>) -> io::Result<(u16, u16, Vec<u8>)> {
        let mut buf = std::mem::take(&mut self.buf);
        buf.resize(CHUNK, 0);
        let r = (|| {
            // El primer paquete trae la cabecera. Uno vacío es el final de lo anterior.
            let mut n = 0;
            for _ in 0..3 {
                n = self.bulk(self.ep_in, buf.as_mut_ptr(), self.packet_in, self.timeout)?;
                if n > 0 {
                    break;
                }
            }
            if n < HEAD {
                return Err(io::Error::other(tr("el móvil ha contestado algo que no se entiende")));
            }
            let total = u32::from_le_bytes(buf[..4].try_into().unwrap());
            let kind = u16::from_le_bytes([buf[4], buf[5]]);
            let code = u16::from_le_bytes([buf[6], buf[7]]);
            if kind != DATA {
                return Ok((kind, code, buf[HEAD..n.min(total as usize).max(HEAD)].to_vec()));
            }
            let mut done = (n - HEAD) as u64;
            // Si no cabe en 32 bits, se lee hasta el primer paquete que no venga lleno.
            let size = if total == u32::MAX { u64::MAX } else { (total as u64).saturating_sub(HEAD as u64) };
            let mut full = n == self.packet_in;
            let mut write_err = None;
            let mut give = |part: &[u8], done: u64| {
                if let Some((w, progress)) = &mut to {
                    // Si el PC no puede guardarlo (disco lleno), se sigue leyendo para no dejar al
                    // móvil a medias, y se dice al final.
                    if write_err.is_none() {
                        write_err = w.write_all(part).err();
                    }
                    progress(done);
                }
            };
            give(&buf[HEAD..n], done);
            while done < size && full {
                // Se pide lo justo (redondeado a paquetes): si no, un final exacto se quedaría
                // esperando, o se llevaría por delante la respuesta que viene detrás.
                let want = (size - done).min(CHUNK as u64) as usize;
                let want = want.div_ceil(self.packet_in) * self.packet_in;
                let n = self.bulk(self.ep_in, buf.as_mut_ptr(), want, self.timeout)?;
                done += n as u64;
                full = n == want;
                give(&buf[..n], done);
            }
            match write_err {
                Some(e) => Err(e),
                None if size != u64::MAX && done != size => Err(io::Error::other(tr("el móvil ha enviado menos de lo que dijo"))),
                None => Ok((kind, code, Vec::new())),
            }
        })();
        self.buf = buf;
        r
    }

    fn begin(&mut self) -> io::Result<()> {
        self.timeout = 5000;
        let mut last = io::Error::other("");
        for attempt in 0..3 {
            match attempt {
                0 => {}
                1 => self.drain(),
                // Último recurso: como si se desenchufara y se volviera a enchufar.
                _ => {
                    self.ioctl(RESET, std::ptr::null_mut::<c_void>()).map_err(usb_err)?;
                    let mut n = self.interface;
                    self.ioctl(CLAIM, &mut n).map_err(usb_err)?;
                }
            }
            self.transaction = 0;
            let r = self.transact(mtp::OPEN_SESSION, &[1], Data::None);
            match r {
                Ok(r) if r.code == mtp::OK => {
                    self.timeout = WAIT;
                    return Ok(());
                }
                // La dejó abierta el último que habló con él: se cierra y se abre otra.
                Ok(r) if r.code == mtp::SESSION_ALREADY_OPEN => {
                    let _ = self.transact(mtp::CLOSE_SESSION, &[], Data::None);
                    self.transaction = 0;
                    if self.transact(mtp::OPEN_SESSION, &[1], Data::None).is_ok_and(|r| r.code == mtp::OK) {
                        self.timeout = WAIT;
                        return Ok(());
                    }
                }
                Ok(r) => last = io::Error::other(format!("0x{:04X}", r.code)),
                Err(e) if e.kind() == io::ErrorKind::NotConnected => return Err(e),
                Err(e) => last = e,
            }
        }
        Err(last)
    }
}

impl Link for Usb {
    fn transact(&mut self, op: u16, params: &[u32], data: Data) -> io::Result<Reply> {
        let mut cmd = self.header(COMMAND, op, (HEAD + params.len() * 4) as u64).to_vec();
        params.iter().for_each(|p| cmd.extend(p.to_le_bytes()));
        self.write(&cmd)?;
        let mut answer = None;
        let mut failed = None;
        match data {
            Data::None => {}
            Data::Out { size, from, progress } => self.send_data(op, size, from, progress)?,
            Data::In { to, progress } => match self.receive(Some((to, progress))) {
                // Sin datos: ha contestado directamente que no.
                Ok((RESPONSE, code, rest)) => answer = Some((code, rest)),
                Ok(_) => {}
                // Lo que ha fallado es guardarlo aquí: la respuesta del móvil viene igual.
                Err(e) if e.kind() != io::ErrorKind::NotConnected && e.kind() != io::ErrorKind::TimedOut => failed = Some(e),
                Err(e) => return Err(e),
            },
        }
        let (code, rest) = match answer {
            Some(a) => a,
            None => match self.receive(None)? {
                (RESPONSE, code, rest) => (code, rest),
                _ => return Err(io::Error::other(tr("el móvil ha contestado algo que no se entiende"))),
            },
        };
        self.transaction = self.transaction.wrapping_add(1).max(1);
        match failed {
            Some(e) => Err(e),
            None => Ok(Reply { code, params: rest.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect() }),
        }
    }
}

impl Drop for Usb {
    fn drop(&mut self) {
        self.timeout = 1000;
        let _ = self.transact(mtp::CLOSE_SESSION, &[], Data::None);
        let mut n = self.interface;
        let _ = self.ioctl(RELEASE, &mut n);
    }
}

/// Abre un móvil de los que da `list`.
pub fn open(id: &str) -> Result<MtpDevice<Usb>, OpenError> {
    let (dir, node) = node_of(id).ok_or(OpenError::Gone)?;
    let iface = mtp_interface(&dir).ok_or(OpenError::NotFileTransfer)?;
    let hex = |s: String| u32::from_str_radix(&s, 16).unwrap_or(0);
    let mut usb = Usb {
        // systemd tarda un momento en dar permiso al recién enchufado.
        fd: open_node(&node)?,
        interface: hex(attr(&iface, "bInterfaceNumber")),
        ep_in: 0,
        ep_out: 0,
        packet_in: 512,
        packet_out: 512,
        transaction: 0,
        timeout: WAIT,
        buf: Vec::new(),
    };
    for ep in fs::read_dir(&iface).into_iter().flatten().flatten().map(|e| e.path()) {
        if attr(&ep, "type") != "Bulk" {
            continue;
        }
        let address = hex(attr(&ep, "bEndpointAddress")) as u8;
        let packet = (hex(attr(&ep, "wMaxPacketSize")) & 0x7FF).max(8) as usize;
        if address & 0x80 != 0 {
            (usb.ep_in, usb.packet_in) = (address, packet);
        } else {
            (usb.ep_out, usb.packet_out) = (address, packet);
        }
    }
    if usb.ep_in == 0 || usb.ep_out == 0 {
        return Err(OpenError::NotFileTransfer);
    }
    let mut n = usb.interface;
    if let Err(e) = usb.ioctl(CLAIM, &mut n) {
        return Err(match e.raw_os_error() {
            Some(libc::EBUSY) => busy(&node),
            Some(libc::ENODEV) => OpenError::Gone,
            _ => OpenError::Other(e.to_string()),
        });
    }
    usb.begin().map_err(|e| if e.kind() == io::ErrorKind::NotConnected { OpenError::Gone } else { OpenError::Other(e.to_string()) })?;
    let name = list().into_iter().find(|f| f.id == id).map(|f| f.name).unwrap_or_else(|| "Android".into());
    MtpDevice::new(usb, name)
}

fn open_node(node: &Path) -> Result<File, OpenError> {
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        match File::options().read(true).write(true).open(node) {
            Ok(f) => return Ok(f),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied && Instant::now() < until => thread::sleep(Duration::from_millis(100)),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return Err(OpenError::NoPermission),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(OpenError::Gone),
            Err(e) => return Err(OpenError::Other(e.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Con `tools/fake_phone.py` (o un móvil de verdad) conectado:
    /// `cargo test fake_phone -- --ignored --nocapture --test-threads 1`.
    #[test]
    #[ignore]
    fn fake_phone() {
        let found = list();
        println!("{found:?}");
        let mut d = open(&found[0].id).unwrap_or_else(|e| panic!("{e:?}"));
        crate::phone::testing::exercise(&mut d);
    }

    /// Qué dice de lo que haya conectado, tal cual.
    #[test]
    #[ignore]
    fn fake_phone_state() {
        let found = list();
        println!("ESTADO {:?} {:?}", found, found.first().map(|f| open(&f.id).map(|_| "abierto")));
    }

    #[test]
    #[ignore]
    fn fake_phone_release() {
        let id = list()[0].id.clone();
        release(&id);
        println!("ESTADO {:?}", open(&id).map(|_| "abierto"));
    }

    /// Avisa al conectar y desconectar, sin preguntar. Escucha 6 segundos.
    #[test]
    #[ignore]
    fn fake_phone_watch() {
        let (tx, rx) = std::sync::mpsc::channel();
        watch(move || {
            let _ = tx.send(());
        });
        let mut last = list();
        println!("AVISO {last:?}");
        let until = Instant::now() + Duration::from_secs(6);
        while rx.recv_timeout(until.saturating_duration_since(Instant::now())).is_ok() {
            let now = list();
            if now != last {
                println!("AVISO {now:?}");
                last = now;
            }
        }
    }
}
