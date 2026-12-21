//! MTP, el idioma en el que un Android enseña sus archivos por cable.
//!
//! En Windows lo habla el propio sistema (`mtp_windows`). En Linux lo habla Kachiri directamente,
//! sin libmtp: no hay nada que instalar aparte, y cada archivo conserva su fecha en el móvil
//! (libmtp le pone la del momento de copiarlo, y entonces no se sabría qué lado es más reciente).
//!
//! Solo se usan operaciones que todos los Android tienen (las básicas de PTP). Cómo viajan los
//! bytes es cosa del `Link`.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

use crate::i18n::tr;
use crate::localtime::{civil, days_of, local_to_unix, unix_to_local};
use crate::phone::OpenError;
use crate::sync::{DevFile, Device, cancelled};

#[cfg_attr(windows, allow(dead_code))]
pub const OPEN_SESSION: u16 = 0x1002;
#[cfg_attr(windows, allow(dead_code))]
pub const CLOSE_SESSION: u16 = 0x1003;
const GET_STORAGE_IDS: u16 = 0x1004;
const GET_STORAGE_INFO: u16 = 0x1005;
const GET_OBJECT_HANDLES: u16 = 0x1007;
const GET_OBJECT_INFO: u16 = 0x1008;
const GET_OBJECT: u16 = 0x1009;
const DELETE_OBJECT: u16 = 0x100B;
const SEND_OBJECT_INFO: u16 = 0x100C;
const SEND_OBJECT: u16 = 0x100D;

pub const OK: u16 = 0x2001;
#[cfg_attr(windows, allow(dead_code))]
pub const SESSION_ALREADY_OPEN: u16 = 0x201E;

/// Padre de lo que está en la raíz del almacenamiento.
const ROOT: u32 = 0xFFFF_FFFF;
const FOLDER: u16 = 0x3001;

/// Datos que acompañan a una operación.
pub enum Data<'a> {
    None,
    /// Del PC al móvil: exactamente `size` bytes.
    Out { size: u64, from: &'a mut dyn Read, progress: &'a mut dyn FnMut(u64) },
    /// Del móvil al PC.
    In { to: &'a mut dyn Write, progress: &'a mut dyn FnMut(u64) },
}

pub struct Reply {
    pub code: u16,
    pub params: Vec<u32>,
}

/// Una conexión con el móvil, con la sesión ya abierta.
pub trait Link {
    fn transact(&mut self, op: u16, params: &[u32], data: Data) -> io::Result<Reply>;
}

// ------------------------------------------------------------------------- textos y números

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    }
    fn u64(&mut self) -> Option<u64> {
        self.take(8).map(|b| u64::from_le_bytes(b.try_into().unwrap()))
    }
    /// Número de letras (con el cero del final) y letras en UTF-16.
    fn string(&mut self) -> Option<String> {
        let n = self.take(1)?[0] as usize;
        let units: Vec<u16> = self.take(n * 2)?.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
        Some(String::from_utf16_lossy(&units[..end]))
    }
}

fn put_string(out: &mut Vec<u8>, s: &str) -> io::Result<()> {
    if s.is_empty() {
        out.push(0);
        return Ok(());
    }
    let units: Vec<u16> = s.encode_utf16().chain([0]).collect();
    let n = u8::try_from(units.len()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, tr("el nombre es demasiado largo")))?;
    out.push(n);
    units.iter().for_each(|u| out.extend(u.to_le_bytes()));
    Ok(())
}

/// "20261221T183000" (hora local; con Z, UTC) → segundos desde 1970. 0 si no se entiende.
fn parse_date(s: &str) -> u64 {
    let num = |a: usize, b: usize| s.get(a..b).and_then(|x| x.parse::<i64>().ok());
    let get = || {
        let (y, m, d) = (num(0, 4)?, num(4, 6)?, num(6, 8)?);
        let (h, mi, se) = (num(9, 11)?, num(11, 13)?, num(13, 15)?);
        if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
            return None;
        }
        Some(days_of(y, m as u32, d as u32) * 86400 + h * 3600 + mi * 60 + se)
    };
    match get() {
        Some(t) if s.ends_with('Z') => t.max(0) as u64,
        Some(t) => local_to_unix(t),
        None => 0,
    }
}

fn format_date(secs: u64) -> String {
    let t = unix_to_local(secs);
    let ((y, m, d), s) = (civil(t.div_euclid(86400)), t.rem_euclid(86400));
    format!("{y:04}{m:02}{d:02}T{:02}{:02}{:02}", s / 3600, s % 3600 / 60, s % 60)
}

fn code_err(code: u16) -> io::Error {
    let text = match code {
        0x2009 => tr("ya no está en el móvil"),
        0x200C => tr("no queda sitio en el móvil"),
        0x200D | 0x200F => tr("el móvil no deja escribir ahí"),
        0x2013 => tr("el almacenamiento del móvil no está disponible"),
        0x2019 => tr("el móvil está ocupado"),
        _ => return io::Error::other(tf!("el móvil ha respondido con el error {}", format!("0x{code:04X}"))),
    };
    io::Error::other(text)
}

fn format_of(name: &str) -> u16 {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "mp3" => 0x3009,
        "wav" | "wave" => 0x3008,
        "aif" | "aiff" => 0x3007,
        "ogg" | "oga" | "opus" => 0xB902,
        "aac" => 0xB903,
        "flac" => 0xB906,
        "m4a" | "mp4" | "alac" => 0xB982,
        _ => 0x3000,
    }
}

// ------------------------------------------------------------------------- el móvil

#[derive(Clone, Debug)]
struct Child {
    id: u32,
    name: String,
    folder: bool,
    size: u64,
    mtime: u64,
}

pub struct MtpDevice<L: Link> {
    link: L,
    name: String,
    storage: u32,
    /// Lo que ya se ha leído de cada carpeta en esta sesión, por ruta.
    dirs: HashMap<String, Vec<Child>>,
}

fn parent_of(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

impl<L: Link> MtpDevice<L> {
    /// Busca el almacenamiento interno: el que tiene la carpeta "Android", con los datos de las apps.
    /// Bloqueado, el móvil no enseña ninguno; en modo fotos (PTP) faltan las carpetas.
    pub fn new(link: L, name: String) -> Result<Self, OpenError> {
        let fail = |e: io::Error| if e.kind() == io::ErrorKind::NotConnected { OpenError::Gone } else { OpenError::Other(e.to_string()) };
        let mut dev = MtpDevice { link, name, storage: 0, dirs: HashMap::new() };
        let raw = dev.fetch(GET_STORAGE_IDS, &[]).map_err(fail)?;
        // Con la mitad de abajo a cero es un hueco sin nada dentro (una tarjeta que no está).
        let ids: Vec<u32> = array(&raw).into_iter().filter(|id| id & 0xFFFF != 0).collect();
        if ids.is_empty() {
            return Err(OpenError::Locked);
        }
        for id in ids {
            dev.storage = id;
            dev.dirs.clear();
            if dev.find("Android").is_ok_and(|c| c.is_some_and(|c| c.folder)) {
                return Ok(dev);
            }
        }
        Err(OpenError::NotFileTransfer)
    }

    /// Una operación que trae datos.
    fn fetch(&mut self, op: u16, params: &[u32]) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        let r = self.link.transact(op, params, Data::In { to: &mut out, progress: &mut |_| {} })?;
        if r.code == OK { Ok(out) } else { Err(code_err(r.code)) }
    }

    fn info(&mut self, id: u32) -> io::Result<Option<Child>> {
        let raw = self.fetch(GET_OBJECT_INFO, &[id])?;
        let parse = || {
            let mut r = Reader(&raw);
            r.u32()?; // almacenamiento
            let format = r.u16()?;
            r.u16()?; // protección
            let size = r.u32()? as u64;
            r.take(40)?; // miniatura, imagen, padre y orden: no hacen falta
            let name = r.string()?;
            r.string()?; // fecha de captura
            let mtime = r.string().map(|s| parse_date(&s)).unwrap_or(0);
            Some(Child { id, name, folder: format == FOLDER, size, mtime })
        };
        Ok(parse())
    }

    /// Lo que hay en una carpeta. `None` si no existe.
    fn children(&mut self, dir: &str) -> io::Result<Option<&Vec<Child>>> {
        if !self.dirs.contains_key(dir) {
            let parent = if dir.is_empty() {
                ROOT
            } else {
                match self.find(dir)? {
                    Some(c) if c.folder => c.id,
                    _ => return Ok(None),
                }
            };
            let raw = self.fetch(GET_OBJECT_HANDLES, &[self.storage, 0, parent])?;
            let mut list = Vec::new();
            for id in array(&raw) {
                match self.info(id) {
                    Ok(Some(c)) => list.push(c),
                    Ok(None) => {}
                    Err(e) if e.kind() == io::ErrorKind::Other => {} // borrado mientras se miraba
                    Err(e) => return Err(e),
                }
            }
            self.dirs.insert(dir.to_string(), list);
        }
        Ok(self.dirs.get(dir))
    }

    /// El almacenamiento de Android no distingue mayúsculas: si no hay uno igual, vale el que solo
    /// se diferencia en eso (si no, al crearlo diría que ya existe).
    fn find(&mut self, path: &str) -> io::Result<Option<Child>> {
        let (dir, name) = parent_of(path);
        let Some(list) = self.children(dir)? else { return Ok(None) };
        let exact = list.iter().find(|c| c.name == name);
        Ok(exact.or_else(|| list.iter().find(|c| c.name.to_lowercase() == name.to_lowercase())).cloned())
    }

    /// Anuncia un archivo o carpeta nuevos. Devuelve su identificador.
    fn announce(&mut self, parent: u32, name: &str, format: u16, size: u64, mtime: u64) -> io::Result<u32> {
        let mut d = Vec::with_capacity(64 + name.len() * 2);
        d.extend(self.storage.to_le_bytes());
        d.extend(format.to_le_bytes());
        d.extend(0u16.to_le_bytes());
        d.extend(u32::try_from(size).unwrap_or(u32::MAX).to_le_bytes());
        d.extend([0u8; 26]); // miniatura e imagen
        d.extend(if parent == ROOT { 0 } else { parent }.to_le_bytes());
        d.extend(u16::from(format == FOLDER).to_le_bytes());
        d.extend([0u8; 8]);
        put_string(&mut d, name)?;
        put_string(&mut d, "")?;
        put_string(&mut d, &if mtime > 0 { format_date(mtime) } else { String::new() })?;
        put_string(&mut d, "")?;
        let r = self.link.transact(
            SEND_OBJECT_INFO,
            &[self.storage, parent],
            Data::Out { size: d.len() as u64, from: &mut d.as_slice(), progress: &mut |_| {} },
        )?;
        match (r.code, r.params.get(2)) {
            (OK, Some(&id)) => Ok(id),
            (OK, None) => Err(io::Error::other(tr("el móvil no ha dicho dónde dejarlo"))),
            (code, _) => Err(code_err(code)),
        }
    }

    /// Identificador de una carpeta, creando las que falten por el camino.
    fn ensure_dir(&mut self, dir: &str) -> io::Result<u32> {
        if dir.is_empty() {
            return Ok(ROOT);
        }
        if let Some(c) = self.find(dir)? {
            if c.folder {
                return Ok(c.id);
            }
            return Err(io::Error::other(tf!("«{}» ya existe y no es una carpeta", dir)));
        }
        let (parent, name) = parent_of(dir);
        let pid = self.ensure_dir(parent)?;
        let id = self.announce(pid, name, FOLDER, 0, 0)?;
        if let Some(list) = self.dirs.get_mut(parent) {
            list.push(Child { id, name: name.to_string(), folder: true, size: 0, mtime: 0 });
        }
        self.dirs.insert(dir.to_string(), Vec::new());
        Ok(id)
    }

    fn put(&mut self, path: &str, data: &mut dyn Read, size: u64, mtime: u64, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
        let (dir, name) = parent_of(path);
        let pid = self.ensure_dir(dir)?;
        // MTP no sustituye archivos: el que hubiera se borra antes.
        if self.find(path)?.is_some() {
            self.delete(path)?;
        }
        let id = self.announce(pid, name, format_of(name), size, mtime)?;
        // Lo anunciado hay que enviarlo entero. Si se pide parar, se termina este archivo (son
        // segundos) y se borra; si el del PC ha encogido por el camino, se rellena y también se borra.
        let mut stop = false;
        let mut src = Padded { from: data, left: size, short: false, error: None };
        let sent = self.link.transact(
            SEND_OBJECT,
            &[],
            Data::Out { size, from: &mut src, progress: &mut |n| stop |= !progress(n) },
        );
        let changed = src.short || src.from.read(&mut [0u8; 1]).is_ok_and(|n| n > 0);
        let error = src.error.take();
        let failed = match sent {
            Err(e) => Some(e),
            Ok(r) if r.code != OK => Some(code_err(r.code)),
            Ok(_) if error.is_some() => error,
            Ok(_) if changed => Some(io::Error::other(tr("el archivo ha cambiado mientras se copiaba"))),
            Ok(_) if stop => Some(cancelled()),
            Ok(_) => None,
        };
        if let Some(e) = failed {
            // Que no quede medio archivo en el móvil.
            if e.kind() != io::ErrorKind::NotConnected {
                let _ = self.link.transact(DELETE_OBJECT, &[id, 0], Data::None);
            }
            self.dirs.remove(dir);
            return Err(e);
        }
        if let Some(list) = self.dirs.get_mut(dir) {
            list.push(Child { id, name: name.to_string(), folder: false, size, mtime });
        }
        Ok(())
    }

    fn get(&mut self, path: &str, out: &mut dyn Write, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<bool> {
        let Some(c) = self.find(path)? else { return Ok(false) };
        // Igual que al enviar: si se pide parar, se deja llegar lo que quede de este archivo.
        let mut stop = false;
        let r = self.link.transact(GET_OBJECT, &[c.id], Data::In { to: out, progress: &mut |n| stop |= !progress(n) })?;
        if r.code != OK {
            return Err(code_err(r.code));
        }
        if stop { Err(cancelled()) } else { Ok(true) }
    }

    fn delete_id(&mut self, path: &str, id: u32) -> io::Result<()> {
        let r = self.link.transact(DELETE_OBJECT, &[id, 0], Data::None)?;
        if r.code != OK {
            return Err(code_err(r.code));
        }
        let (dir, _) = parent_of(path);
        if let Some(l) = self.dirs.get_mut(dir) {
            l.retain(|c| c.id != id);
        }
        self.dirs.remove(path);
        Ok(())
    }

    fn storage_free(&mut self) -> io::Result<u64> {
        let raw = self.fetch(GET_STORAGE_INFO, &[self.storage])?;
        let mut r = Reader(&raw);
        // Tipo, sistema de archivos y permisos (2 bytes cada uno) y capacidad (8).
        if r.take(14).is_none() {
            return Err(io::Error::other(tr("respuesta incompleta")));
        }
        r.u64().ok_or_else(|| io::Error::other(tr("respuesta incompleta")))
    }
}

/// Lista de números de 32 bits con su cuenta delante.
fn array(raw: &[u8]) -> Vec<u32> {
    let mut r = Reader(raw);
    let n = r.u32().unwrap_or(0) as usize;
    (0..n).map_while(|_| r.u32()).collect()
}

/// Da siempre los bytes prometidos: si el archivo se acaba antes o falla, ceros.
struct Padded<'a> {
    from: &'a mut dyn Read,
    left: u64,
    short: bool,
    error: Option<io::Error>,
}

impl Read for Padded<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let want = (buf.len() as u64).min(self.left) as usize;
        if want == 0 {
            return Ok(0);
        }
        let mut n = 0;
        if !self.short {
            match self.from.read(&mut buf[..want]) {
                Ok(0) => self.short = true,
                Ok(k) => n = k,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(e),
                Err(e) => {
                    self.short = true;
                    self.error = Some(e);
                }
            }
        }
        if self.short {
            buf[..want].fill(0);
            n = want;
        }
        self.left -= n as u64;
        Ok(n)
    }
}

impl<L: Link> Device for MtpDevice<L> {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn list(&mut self, dir: &str) -> io::Result<Option<Vec<DevFile>>> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_string()];
        let mut first = true;
        while let Some(d) = stack.pop() {
            // Siempre del móvil, no de lo recordado: al terminar se vuelve a mirar cómo ha quedado.
            self.dirs.remove(&d);
            let Some(list) = self.children(&d)? else {
                if first {
                    return Ok(None);
                }
                continue;
            };
            first = false;
            for c in list {
                let path = format!("{d}/{}", c.name);
                if c.folder {
                    stack.push(path);
                } else {
                    out.push(DevFile { path, size: c.size, mtime: c.mtime });
                }
            }
        }
        Ok(Some(out))
    }

    fn read(&mut self, path: &str) -> io::Result<Option<Vec<u8>>> {
        let mut out = Vec::new();
        Ok(self.get(path, &mut out, &mut |_| true)?.then_some(out))
    }

    fn write(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        let mut r = data;
        self.put(path, &mut r, data.len() as u64, crate::library::now_ms() / 1000, &mut |_| true)
    }

    fn upload(&mut self, local: &Path, path: &str, size: u64, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
        let mut f = File::open(local)?;
        self.put(path, &mut f, size, crate::library::file_mtime(local), progress)
    }

    fn download(&mut self, path: &str, local: &Path, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
        let mut f = File::create(local)?;
        if !self.get(path, &mut f, progress)? {
            return Err(io::Error::new(io::ErrorKind::NotFound, tr("ya no está en el móvil")));
        }
        f.sync_all()
    }

    fn delete(&mut self, path: &str) -> io::Result<()> {
        match self.find(path)? {
            Some(c) => self.delete_id(path, c.id),
            None => Ok(()),
        }
    }

    fn remove_if_empty(&mut self, dir: &str) -> io::Result<bool> {
        self.dirs.remove(dir);
        match self.children(dir)? {
            Some(l) if l.is_empty() => {}
            _ => return Ok(false),
        }
        let Some(c) = self.find(dir)? else { return Ok(false) };
        self.delete_id(dir, c.id)?;
        Ok(true)
    }

    fn free_space(&mut self) -> Option<u64> {
        self.storage_free().ok()
    }

    fn alive(&mut self) -> bool {
        self.storage_free().is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_strings() {
        assert_eq!(parse_date(&format_date(1_720_000_000)), 1_720_000_000);
        assert_eq!(parse_date("19700102T000000Z"), 86400);
        assert_eq!(parse_date("20261221T183000.0+0100") % 60, 0);
        assert_eq!(parse_date(""), 0);
        assert_eq!(parse_date("basura"), 0);
        let mut v = Vec::new();
        put_string(&mut v, "Ñandú «1» 🎵").unwrap();
        assert_eq!(Reader(&v).string().unwrap(), "Ñandú «1» 🎵");
        assert!(put_string(&mut Vec::new(), &"a".repeat(255)).is_err());
        assert!(put_string(&mut Vec::new(), &"a".repeat(254)).is_ok());
    }

    #[test]
    fn padded_always_gives_what_was_promised() {
        let mut short: &[u8] = b"hola";
        let mut p = Padded { from: &mut short, left: 10, short: false, error: None };
        let mut out = Vec::new();
        p.read_to_end(&mut out).unwrap();
        assert_eq!(out, b"hola\0\0\0\0\0\0");
        assert!(p.short);
    }
}
