//! La conexión con un altavoz: TLS por el puerto 8009, con mensajes "CastMessage" (protobuf) que
//! llevan JSON dentro.

use std::io::{self, Cursor, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme};
use serde_json::Value;

/// Un mensaje del altavoz, ya leído.
#[derive(Debug)]
pub struct Message {
    pub source: String,
    pub namespace: String,
    pub body: Value,
}

// ------------------------------------------------------------------------- protobuf

fn varint(out: &mut Vec<u8>, mut n: u64) {
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

/// Un CastMessage: versión 0, de quién, para quién, tema y texto.
fn encode(source: &str, dest: &str, namespace: &str, body: &str) -> Vec<u8> {
    let mut m = vec![0x08, 0];
    for (tag, s) in [(0x12, source), (0x1A, dest), (0x22, namespace)] {
        m.push(tag);
        varint(&mut m, s.len() as u64);
        m.extend(s.as_bytes());
    }
    m.extend([0x28, 0, 0x32]);
    varint(&mut m, body.len() as u64);
    m.extend(body.as_bytes());
    let mut out = (m.len() as u32).to_be_bytes().to_vec();
    out.extend(m);
    out
}

fn read_varint(b: &mut &[u8]) -> Option<u64> {
    let mut n = 0u64;
    for i in 0..10 {
        let (&x, rest) = b.split_first()?;
        *b = rest;
        n |= ((x & 0x7F) as u64) << (7 * i);
        if x & 0x80 == 0 {
            return Some(n);
        }
    }
    None
}

fn decode(mut b: &[u8]) -> Option<Message> {
    let (mut source, mut namespace, mut text) = (String::new(), String::new(), String::new());
    while !b.is_empty() {
        let key = read_varint(&mut b)?;
        match key & 7 {
            0 => {
                read_varint(&mut b)?;
            }
            2 => {
                let n = read_varint(&mut b)? as usize;
                let part = b.get(..n)?;
                b = &b[n..];
                let s = || String::from_utf8_lossy(part).into_owned();
                match key >> 3 {
                    2 => source = s(),
                    4 => namespace = s(),
                    6 => text = s(),
                    _ => {}
                }
            }
            5 => b = b.get(4..)?,
            1 => b = b.get(8..)?,
            _ => return None,
        }
    }
    Some(Message { source, namespace, body: serde_json::from_str(&text).unwrap_or(Value::Null) })
}

// ------------------------------------------------------------------------- TLS

/// El cifrado. Va marcado como antiguo solo porque no es "poscuántico"; el otro que ofrece rustls
/// necesita cmake y NASM para compilar, y los altavoces tampoco hablan nada más nuevo.
#[allow(deprecated)]
pub fn crypto() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// Los altavoces llevan un certificado propio, que ninguna autoridad firma: no hay con qué
/// comprobarlo (es lo mismo que hacen los demás programas que emiten). El cifrado sí se usa.
#[derive(Debug)]
struct AnyCert(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for AnyCert {
    fn verify_server_cert(
        &self,
        _cert: &CertificateDer<'_>,
        _chain: &[CertificateDer<'_>],
        _name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _m: &[u8],
        _c: &CertificateDer<'_>,
        _s: &DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(
        &self,
        _m: &[u8],
        _c: &CertificateDer<'_>,
        _s: &DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Se escribe desde el hilo de la emisión y se lee desde otro, que duerme hasta que llega algo.
pub struct Conn {
    tcp: TcpStream,
    tls: Arc<Mutex<ClientConnection>>,
}

impl Conn {
    pub fn open(addr: SocketAddr) -> io::Result<Conn> {
        let mut tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
        tcp.set_nodelay(true)?;
        tcp.set_write_timeout(Some(Duration::from_secs(5)))?;
        tcp.set_read_timeout(Some(Duration::from_secs(5)))?;
        let provider = Arc::new(crypto());
        let config = ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .map_err(io::Error::other)?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AnyCert(provider)))
            .with_no_client_auth();
        let mut tls = ClientConnection::new(Arc::new(config), ServerName::IpAddress(addr.ip().into())).map_err(io::Error::other)?;
        while tls.is_handshaking() {
            tls.complete_io(&mut tcp)?;
        }
        tcp.set_read_timeout(None)?;
        Ok(Conn { tcp, tls: Arc::new(Mutex::new(tls)) })
    }

    /// La dirección de este equipo en la red por la que se llega al altavoz: es la que hay que
    /// darle para que venga a por las canciones.
    pub fn local_ip(&self) -> io::Result<IpAddr> {
        Ok(self.tcp.local_addr()?.ip())
    }

    pub fn send(&self, dest: &str, namespace: &str, body: &Value) -> io::Result<()> {
        let data = encode("sender-kachiri", dest, namespace, &body.to_string());
        let mut tls = self.tls.lock().unwrap();
        tls.writer().write_all(&data)?;
        let mut tcp = &self.tcp;
        while tls.wants_write() {
            tls.write_tls(&mut tcp)?;
        }
        Ok(())
    }

    /// Empieza a leer. `got` recibe cada mensaje y, al final, `None` cuando se corta la conexión.
    pub fn listen(&self, got: impl Fn(Option<Message>) + Send + 'static) -> io::Result<()> {
        let mut tcp = self.tcp.try_clone()?;
        let tls = self.tls.clone();
        thread::Builder::new().name("altavoz".into()).spawn(move || {
            let mut raw = vec![0u8; 16 * 1024];
            let mut plain: Vec<u8> = Vec::new();
            loop {
                // Lo que ya hubiera llegado junto con el saludo, antes de ponerse a esperar.
                while plain.len() >= 4 {
                    let n = u32::from_be_bytes(plain[..4].try_into().unwrap()) as usize;
                    if n > 1 << 20 {
                        return got(None);
                    }
                    if plain.len() < 4 + n {
                        break;
                    }
                    if let Some(m) = decode(&plain[4..4 + n]) {
                        got(Some(m));
                    }
                    plain.drain(..4 + n);
                }
                let n = match tcp.read(&mut raw) {
                    Ok(n) if n > 0 => n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    _ => return got(None),
                };
                let mut tls = tls.lock().unwrap();
                let mut cur = Cursor::new(&raw[..n]);
                while (cur.position() as usize) < n {
                    if !matches!(tls.read_tls(&mut cur), Ok(k) if k > 0) || tls.process_new_packets().is_err() {
                        drop(tls);
                        return got(None);
                    }
                    let mut part = [0u8; 4096];
                    while let Ok(k) = tls.reader().read(&mut part) {
                        if k == 0 {
                            break;
                        }
                        plain.extend(&part[..k]);
                    }
                }
                while tls.wants_write() {
                    if tls.write_tls(&mut tcp).is_err() {
                        break;
                    }
                }
            }
        })?;
        Ok(())
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        let _ = self.tcp.shutdown(Shutdown::Both);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_round_trip() {
        let long = "ñ".repeat(300);
        let raw = encode("yo", "receiver-0", "urn:x", &format!("{{\"a\":\"{long}\"}}"));
        assert_eq!(u32::from_be_bytes(raw[..4].try_into().unwrap()) as usize, raw.len() - 4);
        let m = decode(&raw[4..]).unwrap();
        assert_eq!((m.source.as_str(), m.namespace.as_str(), m.body["a"].as_str().unwrap()), ("yo", "urn:x", long.as_str()));
        for n in 0..raw.len() - 4 {
            let _ = decode(&raw[4..4 + n]);
        }
    }
}
