//! Buscar altavoces y teles con Google Cast en la red local (mDNS).
//!
//! Solo se busca mientras está abierto el menú de emitir: se pregunta por toda la red unas pocas
//! veces y se escuchan las respuestas. El resto del tiempo no hay nada en marcha.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::Speaker;

const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const PORT: u16 = 5353;
const SERVICE: &str = "_googlecast._tcp.local";

const A: u16 = 1;
const PTR: u16 = 12;
const TXT: u16 = 16;
const SRV: u16 = 33;

/// La pregunta: quién ofrece Google Cast. `direct`: que contesten solo a quien pregunta.
fn question(direct: bool) -> Vec<u8> {
    let mut q = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in SERVICE.split('.') {
        q.push(label.len() as u8);
        q.extend(label.as_bytes());
    }
    q.push(0);
    q.extend(PTR.to_be_bytes());
    q.extend(if direct { 0x8001u16 } else { 1 }.to_be_bytes());
    q
}

/// Lee un nombre (con los saltos atrás que usa DNS para no repetir). Devuelve dónde sigue.
fn name(p: &[u8], mut at: usize) -> Option<(String, usize)> {
    let mut out = String::new();
    let mut end = None;
    for _ in 0..64 {
        let n = *p.get(at)? as usize;
        match n {
            0 => return Some((out, end.unwrap_or(at + 1))),
            n if n & 0xC0 == 0xC0 => {
                end.get_or_insert(at + 2);
                at = (n & 0x3F) << 8 | *p.get(at + 1)? as usize;
            }
            n => {
                if !out.is_empty() {
                    out.push('.');
                }
                out.push_str(&String::from_utf8_lossy(p.get(at + 1..at + 1 + n)?));
                at += 1 + n;
            }
        }
    }
    None
}

/// Los altavoces que cuenta una respuesta. `from` es quien la envía.
fn parse(p: &[u8], from: IpAddr) -> Option<Vec<Speaker>> {
    let u16_at = |i: usize| p.get(i..i + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    if u16_at(2)? & 0x8000 == 0 {
        return None; // otra pregunta, no una respuesta
    }
    let mut at = 12;
    for _ in 0..u16_at(4)? {
        at = name(p, at)?.1 + 4;
    }
    let total = u16_at(6)? as usize + u16_at(8)? as usize + u16_at(10)? as usize;
    let mut names: Vec<String> = Vec::new();
    let mut srv: HashMap<String, (u16, String)> = HashMap::new();
    let mut txt: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut hosts: HashMap<String, Ipv4Addr> = HashMap::new();
    for _ in 0..total {
        let Some((who, next)) = name(p, at) else { break };
        let (Some(kind), Some(len)) = (u16_at(next), u16_at(next + 8)) else { break };
        let (a, b) = (next + 10, next + 10 + len as usize);
        let Some(data) = p.get(a..b) else { break };
        match kind {
            PTR if who.eq_ignore_ascii_case(SERVICE) => names.extend(name(p, a).map(|n| n.0)),
            SRV if len > 6 => {
                if let (Some(port), Some((host, _))) = (u16_at(a + 4), name(p, a + 6)) {
                    srv.insert(who, (port, host));
                }
            }
            TXT => {
                let mut map = HashMap::new();
                let mut i = 0;
                while i < data.len() {
                    let n = data[i] as usize;
                    if let Some(s) = data.get(i + 1..i + 1 + n) {
                        if let Some((k, v)) = String::from_utf8_lossy(s).split_once('=') {
                            map.insert(k.to_string(), v.to_string());
                        }
                    }
                    i += 1 + n;
                }
                txt.insert(who, map);
            }
            A if len == 4 => {
                hosts.insert(who, Ipv4Addr::new(data[0], data[1], data[2], data[3]));
            }
            _ => {}
        }
        at = b;
    }
    // Hay quien manda los detalles sin repetir el nombre del servicio.
    for k in srv.keys().filter(|k| k.to_ascii_lowercase().ends_with(SERVICE)) {
        if !names.contains(k) {
            names.push(k.clone());
        }
    }
    let list = names
        .into_iter()
        .filter_map(|n| {
            let (port, host) = srv.get(&n)?;
            let t = txt.get(&n).cloned().unwrap_or_default();
            let ip = hosts.get(host).map(|&a| IpAddr::V4(a)).unwrap_or(from);
            let plain = n.split('.').next().unwrap_or_default().to_string();
            Some(Speaker {
                id: t.get("id").cloned().unwrap_or_else(|| plain.clone()),
                name: t.get("fn").filter(|s| !s.is_empty()).cloned().unwrap_or(plain),
                model: t.get("md").cloned().unwrap_or_default(),
                addr: SocketAddr::new(ip, *port),
            })
        })
        .collect();
    Some(list)
}

/// Busca durante unos segundos, por todas las redes del equipo a la vez. `found` recibe cada
/// altavoz (puede que repetido); `stop` corta la búsqueda.
pub fn search(found: impl Fn(Speaker) + Send + Sync + 'static, stop: Arc<AtomicBool>) {
    let found = Arc::new(found);
    let nets = if_addrs::get_if_addrs().unwrap_or_default();
    for ip in nets.into_iter().filter(|n| !n.is_loopback()).filter_map(|n| match n.ip() {
        IpAddr::V4(ip) => Some(ip),
        IpAddr::V6(_) => None,
    }) {
        // Desde un puerto cualquiera: la respuesta viene directa, sin pelearse por el 5353 con el
        // servicio del sistema.
        let direct = UdpSocket::bind((ip, 0)).ok();
        // Y en Linux también como un vecino más, con la respuesta para todos: es lo único que dejan
        // pasar cortafuegos como ufw o firewalld.
        #[cfg(target_os = "linux")]
        let shared = shared_socket(ip).ok();
        #[cfg(not(target_os = "linux"))]
        let shared: Option<UdpSocket> = None;
        for (s, direct) in [(direct, true), (shared, false)] {
            let Some(s) = s else { continue };
            let (found, stop) = (found.clone(), stop.clone());
            let _ = thread::Builder::new().name("altavoces".into()).spawn(move || ask(&s, direct, &*found, &stop));
        }
    }
}

fn ask(s: &UdpSocket, direct: bool, found: &dyn Fn(Speaker), stop: &AtomicBool) {
    let _ = s.set_multicast_ttl_v4(255);
    let start = Instant::now();
    let mut asks = [0u64, 700, 2000, 4500].into_iter().map(Duration::from_millis).peekable();
    let mut buf = [0u8; 9000];
    while start.elapsed() < Duration::from_secs(8) && !stop.load(Ordering::Relaxed) {
        if asks.next_if(|t| start.elapsed() >= *t).is_some() && s.send_to(&question(direct), (GROUP, PORT)).is_err() {
            return; // una red sin salida
        }
        let wait = asks.peek().map(|t| t.saturating_sub(start.elapsed())).unwrap_or(Duration::from_millis(500));
        let _ = s.set_read_timeout(Some(wait.clamp(Duration::from_millis(10), Duration::from_millis(500))));
        if let Ok((n, from)) = s.recv_from(&mut buf) {
            parse(&buf[..n], from.ip()).unwrap_or_default().into_iter().for_each(found);
        }
    }
}

/// Un hueco en el puerto 5353, compartido con el servicio del sistema (Avahi, systemd-resolved).
#[cfg(target_os = "linux")]
fn shared_socket(ip: Ipv4Addr) -> std::io::Result<UdpSocket> {
    use std::io::Error;
    use std::os::fd::{AsRawFd, FromRawFd};
    // SAFETY: llamadas del sistema con punteros a valores vivos y sus tamaños; el descriptor pasa a
    // ser del `UdpSocket` nada más crearlo, que lo cierra pase lo que pase.
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0);
        if fd < 0 {
            return Err(Error::last_os_error());
        }
        let s = UdpSocket::from_raw_fd(fd);
        let on: libc::c_int = 1;
        for opt in [libc::SO_REUSEADDR, libc::SO_REUSEPORT] {
            libc::setsockopt(fd, libc::SOL_SOCKET, opt, (&raw const on).cast(), size_of_val(&on) as u32);
        }
        let mut addr: libc::sockaddr_in = std::mem::zeroed();
        addr.sin_family = libc::AF_INET as u16;
        addr.sin_port = PORT.to_be();
        if libc::bind(fd, (&raw const addr).cast(), size_of_val(&addr) as u32) != 0 {
            return Err(Error::last_os_error());
        }
        let from = libc::in_addr { s_addr: u32::from(ip).to_be() };
        if libc::setsockopt(s.as_raw_fd(), libc::IPPROTO_IP, libc::IP_MULTICAST_IF, (&raw const from).cast(), size_of_val(&from) as u32) != 0 {
            return Err(Error::last_os_error());
        }
        s.join_multicast_v4(&GROUP, &ip)?;
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rr(out: &mut Vec<u8>, name: &[u8], kind: u16, data: &[u8]) {
        out.extend(name);
        out.extend(kind.to_be_bytes());
        out.extend([0x80, 1, 0, 0, 0, 120]);
        out.extend((data.len() as u16).to_be_bytes());
        out.extend(data);
    }

    #[test]
    fn reads_an_answer_with_jumps() {
        let mut p = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 3];
        let service = p.len();
        let mut svc = Vec::new();
        for l in SERVICE.split('.') {
            svc.push(l.len() as u8);
            svc.extend(l.as_bytes());
        }
        svc.push(0);
        let mut inst = vec![7];
        inst.extend(b"Home-12");
        inst.extend([0xC0, service as u8]);
        rr(&mut p, &svc, PTR, &inst);
        let inst_at = p.len() - inst.len();
        let to_inst = [0xC0, inst_at as u8];
        let mut t = Vec::new();
        for kv in ["id=abc", "md=Google Home Mini", "fn=Salón"] {
            t.push(kv.len() as u8);
            t.extend(kv.as_bytes());
        }
        rr(&mut p, &to_inst, TXT, &t);
        rr(&mut p, &to_inst, SRV, &[0, 0, 0, 0, 0x1F, 0x49, 4, b'c', b'a', b's', b'a', 0]);
        rr(&mut p, &[4, b'c', b'a', b's', b'a', 0], A, &[192, 168, 1, 7]);
        let s = parse(&p, "10.0.0.1".parse().unwrap()).unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].name.as_str(), s[0].id.as_str(), s[0].model.as_str()), ("Salón", "abc", "Google Home Mini"));
        assert_eq!(s[0].addr, "192.168.1.7:8009".parse().unwrap());
        // Cortada por cualquier sitio, no falla.
        for n in 0..p.len() {
            let _ = parse(&p[..n], "10.0.0.1".parse().unwrap());
        }
        assert!(parse(&question(true), "10.0.0.1".parse().unwrap()).is_none());
    }
}
