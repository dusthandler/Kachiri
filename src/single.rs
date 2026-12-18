//! Un solo Kachiri abierto por carpeta de datos.
//!
//! Al arrancar se mira si ya hay un Kachiri usando la misma carpeta de datos. Si lo hay, se le
//! pasan los archivos con los que nos han abierto ("Abrir con…", doble clic) y este proceso
//! termina: el audio suena en la ventana que ya estaba, sin abrir otra ni cargar nada. Si no la
//! hay, este proceso pasa a ser el Kachiri abierto y queda escuchando a los siguientes.
//!
//! Además de ahorrar ventanas, evita que dos Kachiri escriban a la vez las mismas playlists,
//! estrellas y ajustes y una pise lo de la otra.
//!
//! Se usa un "local socket": una tubería con nombre en Windows y un socket Unix (espacio de
//! nombres abstracto) en Linux. No toca la red y desaparece solo al cerrarse Kachiri, aunque se
//! cierre mal.

use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

#[cfg(unix)]
use interprocess::local_socket::traits::StreamCommon as _;
use interprocess::local_socket::traits::{ListenerExt as _, Stream as _};
use interprocess::local_socket::{GenericNamespaced, ListenerOptions, Name, Stream, ToNsName};

const HELLO: &str = "KACHIRI1";
const MAX_PATHS: usize = 20_000;

pub enum Claim {
    /// Ya había un Kachiri abierto y se ha hecho cargo: este proceso no tiene nada más que hacer.
    Sent,
    /// Este es el Kachiri abierto (`listening` = los siguientes podrán pasarle archivos).
    Primary { listening: bool },
}

/// Mira si ya hay un Kachiri con esta carpeta de datos. Si lo hay, le pasa `args`; si no, se queda
/// escuchando y llama a `on_open` (desde otro hilo) cada vez que otro Kachiri le pase archivos.
pub fn claim(root: &Path, args: &[PathBuf], on_open: impl Fn(Vec<PathBuf>) + Send + Sync + 'static) -> Claim {
    let Ok(name) = socket_name(root) else { return Claim::Primary { listening: false } };
    // Varios Kachiri pueden arrancar a la vez (seleccionar cinco audios y pulsar Enter abre cinco):
    // una gana el nombre y las demás insisten un momento hasta que esa ya escucha.
    for attempt in 0..60 {
        if let Ok(conn) = Stream::connect(name.clone()) {
            // En su propio hilo y con un plazo: si quien contesta no es un Kachiri sano, no nos
            // quedamos esperando para siempre (las tuberías de Windows no tienen tiempo de espera).
            let (tx, rx) = mpsc::channel();
            let to_send = args.to_vec();
            let spawned = thread::Builder::new().name("avisar".into()).spawn(move || {
                let _ = tx.send(send(conn, &to_send));
            });
            if spawned.is_ok() && matches!(rx.recv_timeout(Duration::from_secs(3)), Ok(Ok(()))) {
                return Claim::Sent;
            }
        }
        match ListenerOptions::new().name(name.clone()).create_sync() {
            Ok(listener) => {
                let on_open = std::sync::Arc::new(on_open);
                let spawned = thread::Builder::new().name("instancia-unica".into()).spawn(move || {
                    for conn in listener.incoming().flatten() {
                        // Cada visita en su hilo: una que se quede colgada no bloquea a las demás.
                        let on_open = on_open.clone();
                        let _ = thread::Builder::new().name("visita".into()).spawn(move || {
                            if let Ok(paths) = receive(conn) {
                                on_open(paths);
                            }
                        });
                    }
                });
                return Claim::Primary { listening: spawned.is_ok() };
            }
            // El nombre está cogido pero aún no contestan: otro Kachiri está arrancando ahora mismo.
            Err(e) if matches!(e.kind(), io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied) => {}
            // No se puede escuchar en este sistema: seguir sin esta función.
            Err(_) if attempt >= 2 => break,
            Err(_) => {}
        }
        thread::sleep(Duration::from_millis(50));
    }
    Claim::Primary { listening: false }
}

/// Nombre propio de cada usuario y de cada carpeta de datos (dos copias portables en carpetas
/// distintas son dos Kachiri independientes).
fn socket_name(root: &Path) -> io::Result<Name<'static>> {
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut key = root.to_string_lossy().into_owned();
    if cfg!(windows) {
        key = key.to_lowercase();
    }
    // FNV-1a de 64 bits: basta para distinguir carpetas, no es seguridad.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{}-{}-{h:016x}", crate::app::ID, user_id()).to_ns_name::<GenericNamespaced>()
}

#[cfg(unix)]
fn own_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").map(|m| m.uid()).ok()
}

fn user_id() -> String {
    #[cfg(unix)]
    if let Some(uid) = own_uid() {
        return uid.to_string();
    }
    let name = std::env::var(if cfg!(windows) { "USERNAME" } else { "USER" }).unwrap_or_default();
    name.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Tiempos de espera donde el sistema los admite (en Windows estas tuberías no los tienen, y
/// pedirlos da error: por eso no se exige que funcionen; allí el plazo lo pone quien llama).
fn set_timeouts(conn: &Stream) {
    let _ = conn.set_send_timeout(Some(Duration::from_secs(2)));
    let _ = conn.set_recv_timeout(Some(Duration::from_secs(2)));
}

fn send(mut conn: Stream, args: &[PathBuf]) -> io::Result<()> {
    set_timeouts(&conn);
    let lines: Vec<Vec<u8>> = args.iter().map(|p| path_bytes(p)).filter(|b| !b.contains(&b'\n')).collect();
    let mut msg = format!("{HELLO}\n{}\n", lines.len()).into_bytes();
    for l in lines {
        msg.extend_from_slice(&l);
        msg.push(b'\n');
    }
    conn.write_all(&msg)?;
    // (El "recibido" de abajo es la confirmación; que el vaciado falle no dice nada por sí solo.)
    let _ = conn.flush();
    // Esperar el "recibido": así sabemos que de verdad era un Kachiri y que le ha llegado.
    let mut reply = String::new();
    BufReader::new(conn).read_line(&mut reply)?;
    if reply.trim() == "ok" { Ok(()) } else { Err(io::Error::other("sin respuesta")) }
}

fn receive(conn: Stream) -> io::Result<Vec<PathBuf>> {
    // Solo se atiende al mismo usuario (en Windows ya lo garantiza la propia tubería).
    #[cfg(unix)]
    {
        let peer = conn.peer_creds().ok().and_then(|c| c.euid());
        if peer.is_none() || peer != own_uid() {
            return Err(io::Error::other("otro usuario"));
        }
    }
    set_timeouts(&conn);
    let mut rd = BufReader::new(conn);
    let mut line = Vec::new();
    let read_line = |rd: &mut BufReader<Stream>, line: &mut Vec<u8>| -> io::Result<()> {
        line.clear();
        if rd.read_until(b'\n', line)? == 0 || line.last() != Some(&b'\n') {
            return Err(io::Error::other("mensaje cortado"));
        }
        line.pop();
        Ok(())
    };
    read_line(&mut rd, &mut line)?;
    if line != HELLO.as_bytes() {
        return Err(io::Error::other("no es Kachiri"));
    }
    read_line(&mut rd, &mut line)?;
    let n: usize = std::str::from_utf8(&line).ok().and_then(|s| s.parse().ok()).filter(|n| *n <= MAX_PATHS).ok_or_else(|| io::Error::other("mensaje raro"))?;
    let mut paths = Vec::with_capacity(n);
    for _ in 0..n {
        read_line(&mut rd, &mut line)?;
        paths.push(bytes_path(&line));
    }
    // El mensaje ya está entero: se atiende aunque el "recibido" no llegue a entregarse.
    let _ = rd.get_mut().write_all(b"ok\n");
    let _ = rd.get_mut().flush();
    Ok(paths)
}

#[cfg(unix)]
fn path_bytes(p: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    p.as_os_str().as_bytes().to_vec()
}
#[cfg(unix)]
fn bytes_path(b: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(b))
}
#[cfg(not(unix))]
fn path_bytes(p: &Path) -> Vec<u8> {
    p.to_string_lossy().into_owned().into_bytes()
}
#[cfg(not(unix))]
fn bytes_path(b: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(b).into_owned())
}
