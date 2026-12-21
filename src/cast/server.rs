//! El servidor del que el altavoz se descarga las canciones.
//!
//! El altavoz no recibe el sonido de este equipo, sino una dirección (`http://…`) de la que coge la
//! canción por su cuenta. El servidor solo está en marcha mientras se emite, solo escucha en la
//! red del altavoz, y las direcciones llevan una clave al azar: nadie más puede pedir archivos.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use super::convert::Wav;

const MAX_CONNECTIONS: usize = 24;

pub enum Body {
    File(PathBuf),
    Wav(Wav),
}

pub struct Item {
    pub body: Body,
    pub mime: &'static str,
    pub cover: Option<(String, Vec<u8>)>,
}

struct Shared {
    key: String,
    items: Mutex<Vec<(u64, Arc<Item>)>>,
    peers: Mutex<HashMap<u64, TcpStream>>,
    stop: AtomicBool,
    asked: AtomicBool,
}

pub struct Server {
    addr: SocketAddr,
    shared: Arc<Shared>,
}

impl Server {
    pub fn start(ip: IpAddr) -> io::Result<Server> {
        let listener = TcpListener::bind((ip, 0))?;
        let addr = listener.local_addr()?;
        let mut key = [0u8; 16];
        super::conn::crypto().secure_random.fill(&mut key).map_err(|_| io::Error::other("azar"))?;
        let shared = Arc::new(Shared {
            key: key.iter().map(|b| format!("{b:02x}")).collect(),
            items: Mutex::default(),
            peers: Mutex::default(),
            stop: AtomicBool::new(false),
            asked: AtomicBool::new(false),
        });
        let s = shared.clone();
        thread::Builder::new().name("servidor".into()).spawn(move || {
            for n in 0u64.. {
                let Ok((c, _)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(100));
                    continue;
                };
                if s.stop.load(Ordering::Relaxed) {
                    return;
                }
                let Ok(copy) = c.try_clone() else { continue };
                {
                    let mut peers = s.peers.lock().unwrap();
                    if peers.len() >= MAX_CONNECTIONS {
                        continue;
                    }
                    peers.insert(n, copy);
                }
                let s2 = s.clone();
                let run = thread::Builder::new().name("servir".into()).spawn(move || {
                    let _ = serve(&s2, c);
                    s2.peers.lock().unwrap().remove(&n);
                });
                if run.is_err() {
                    s.peers.lock().unwrap().remove(&n);
                }
            }
        })?;
        Ok(Server { addr, shared })
    }

    /// Pone una canción a disposición del altavoz (y conserva la anterior, por si aún la pide).
    pub fn offer(&self, id: u64, item: Item) -> (String, Option<String>) {
        let ext = match item.mime {
            "audio/mpeg" => "mp3",
            "audio/mp4" => "m4a",
            "audio/aac" => "aac",
            "audio/flac" => "flac",
            "audio/ogg" => "ogg",
            _ => "wav",
        };
        let cover = item.cover.is_some().then(|| format!("{}i/{id}", self.base()));
        let url = format!("{}a/{id}.{ext}", self.base());
        self.shared.asked.store(false, Ordering::Relaxed);
        let mut items = self.shared.items.lock().unwrap();
        items.push((id, Arc::new(item)));
        let extra = items.len().saturating_sub(2);
        items.drain(..extra);
        (url, cover)
    }

    pub fn base(&self) -> String {
        format!("http://{}/{}/", self.addr, self.shared.key)
    }

    /// Si el altavoz ha llegado a pedir la última canción. Si no, es que algo le corta el paso.
    pub fn was_asked(&self) -> bool {
        self.shared.asked.load(Ordering::Relaxed)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.items.lock().unwrap().clear();
        for c in self.shared.peers.lock().unwrap().values() {
            let _ = c.shutdown(Shutdown::Both);
        }
        // Una conexión propia, para que deje de esperar.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(500));
    }
}

fn head(c: &mut TcpStream) -> io::Result<String> {
    let mut buf = Vec::new();
    let mut part = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = c.read(&mut part)?;
        if n == 0 || buf.len() > 16 * 1024 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        buf.extend(&part[..n]);
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn answer(c: &mut TcpStream, status: &str, extra: &str, len: u64) -> io::Result<()> {
    c.write_all(
        format!(
            "HTTP/1.1 {status}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: Range, Content-Type\r\n\
             Access-Control-Allow-Methods: GET, HEAD, OPTIONS\r\nCache-Control: no-cache\r\nConnection: close\r\n{extra}Content-Length: {len}\r\n\r\n"
        )
        .as_bytes(),
    )
}

/// El trozo pedido (`bytes=a-b`, `bytes=a-` o `bytes=-n`), primero y último incluidos.
fn range(spec: &str, total: u64) -> Option<(u64, u64)> {
    let (a, b) = spec.trim().strip_prefix("bytes=")?.split(',').next()?.split_once('-')?;
    let (a, b) = (a.trim(), b.trim());
    let last = total.checked_sub(1)?;
    let (start, end) = if a.is_empty() {
        (total.saturating_sub(b.parse().ok().filter(|&n| n > 0)?), last)
    } else {
        (a.parse().ok()?, if b.is_empty() { last } else { b.parse::<u64>().ok()?.min(last) })
    };
    (start <= end).then_some((start, end))
}

fn serve(s: &Shared, mut c: TcpStream) -> io::Result<()> {
    c.set_read_timeout(Some(Duration::from_secs(20)))?;
    c.set_nodelay(true)?;
    let head = head(&mut c)?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (method, target) = (first.next().unwrap_or_default(), first.next().unwrap_or_default());
    if method == "OPTIONS" {
        return answer(&mut c, "204 No Content", "", 0);
    }
    if method != "GET" && method != "HEAD" {
        return answer(&mut c, "405 Method Not Allowed", "", 0);
    }
    let path = target.split('?').next().unwrap_or_default();
    let mut parts = path.trim_start_matches('/').splitn(3, '/');
    let (key, kind, file) = (parts.next(), parts.next(), parts.next().unwrap_or_default());
    let id = file.split('.').next().and_then(|n| n.parse::<u64>().ok());
    let item = (key == Some(s.key.as_str())).then(|| s.items.lock().unwrap().iter().find(|(i, _)| Some(*i) == id).map(|(_, it)| it.clone())).flatten();
    let (Some(item), Some(kind)) = (item, kind) else {
        return answer(&mut c, "404 Not Found", "", 0);
    };
    if kind == "i" {
        let Some((mime, data)) = &item.cover else { return answer(&mut c, "404 Not Found", "", 0) };
        answer(&mut c, "200 OK", &format!("Content-Type: {mime}\r\n"), data.len() as u64)?;
        return if method == "HEAD" { Ok(()) } else { c.write_all(data) };
    }
    s.asked.store(true, Ordering::Relaxed);
    let total = match &item.body {
        Body::Wav(w) => w.total,
        Body::File(p) => match std::fs::metadata(p) {
            Ok(m) => m.len(),
            Err(_) => return answer(&mut c, "404 Not Found", "", 0),
        },
    };
    let asked = lines.find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("range")).map(|(_, v)| v));
    let mut extra = format!("Content-Type: {}\r\nAccept-Ranges: bytes\r\n", item.mime);
    let (status, start, end) = match asked {
        None => ("200 OK", 0, total.saturating_sub(1)),
        Some(r) => match range(r, total) {
            Some((a, b)) => {
                extra.push_str(&format!("Content-Range: bytes {a}-{b}/{total}\r\n"));
                ("206 Partial Content", a, b)
            }
            None => return answer(&mut c, "416 Range Not Satisfiable", &format!("Content-Range: bytes */{total}\r\n"), 0),
        },
    };
    let len = if total == 0 { 0 } else { end - start + 1 };
    let mut from: Box<dyn Read> = match &item.body {
        Body::Wav(w) => Box::new(w.reader(start)?),
        Body::File(p) => {
            let mut f = File::open(p)?;
            f.seek(SeekFrom::Start(start))?;
            Box::new(f)
        }
    };
    answer(&mut c, status, &extra, len)?;
    if method == "GET" {
        // Sin límite de tiempo: en pausa, el altavoz deja de leer con la conexión abierta.
        let mut buf = vec![0u8; 64 * 1024];
        let mut left = len;
        while left > 0 && !s.stop.load(Ordering::Relaxed) {
            let want = left.min(buf.len() as u64) as usize;
            let n = from.read(&mut buf[..want])?;
            if n == 0 {
                break;
            }
            c.write_all(&buf[..n])?;
            left -= n as u64;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(range("bytes=0-", 100), Some((0, 99)));
        assert_eq!(range("bytes=10-19", 100), Some((10, 19)));
        assert_eq!(range("bytes=90-500", 100), Some((90, 99)));
        assert_eq!(range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(range("bytes=100-", 100), None);
        assert_eq!(range("bytes=5-2", 100), None);
        assert_eq!(range("bytes=0-", 0), None);
        assert_eq!(range("lo que sea", 100), None);
    }

    fn get(url: &str, extra: &str) -> (String, Vec<u8>) {
        let rest = url.strip_prefix("http://").unwrap();
        let (host, path) = rest.split_once('/').unwrap();
        let mut c = TcpStream::connect(host).unwrap();
        c.write_all(format!("GET /{path} HTTP/1.1\r\nHost: x\r\n{extra}\r\n").as_bytes()).unwrap();
        let mut all = Vec::new();
        c.read_to_end(&mut all).unwrap();
        let i = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        (String::from_utf8_lossy(&all[..i]).into_owned(), all[i + 4..].to_vec())
    }

    #[test]
    fn serves_only_what_is_offered() {
        let dir = std::env::temp_dir().join(format!("kachiri-server-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let song = dir.join("uno.mp3");
        std::fs::write(&song, b"0123456789").unwrap();
        let s = Server::start("127.0.0.1".parse().unwrap()).unwrap();
        let (url, art) = s.offer(7, Item { body: Body::File(song), mime: "audio/mpeg", cover: Some(("image/png".into(), vec![1, 2, 3])) });
        assert!(!s.was_asked());
        assert_eq!(get(&url, "").1, b"0123456789");
        assert!(s.was_asked());
        let (h, b) = get(&url, "range: bytes=3-5\r\n");
        assert!(h.starts_with("HTTP/1.1 206") && h.contains("Content-Range: bytes 3-5/10"));
        assert_eq!(b, b"345");
        assert_eq!(get(&art.unwrap(), "").1, [1, 2, 3]);
        for bad in [url.replace("/7.", "/8."), format!("http://{}/mala/a/7.mp3", s.addr), format!("{}a/..%2f..", s.base())] {
            assert!(get(&bad, "").0.starts_with("HTTP/1.1 404"));
        }
        let addr = s.addr;
        drop(s);
        std::thread::sleep(Duration::from_millis(100));
        assert!(TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
