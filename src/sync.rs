//! Sincronización por cable con Kachiri para Android.
//!
//! El móvil se ve como un dispositivo MTP ("Transferencia de archivos"): las dos apps no se
//! hablan, se entienden por archivos.
//!
//! - Canciones: `Music/Kachiri/<ruta dentro de la biblioteca>` en el móvil.
//! - Estrellas y playlists del móvil: `Android/media/com.dusthandler.kachiri/` (las escribe la
//!   app de Android; el PC las lee y las escribe al sincronizar).
//! - `…/sync/library.tsv`: título, artista y álbum de cada canción tal como los muestra el PC.
//! - `…/sync/device.txt`: identificador del móvil (lo crea la app la primera vez que se abre).
//!
//! Cada PC guarda cómo quedó la última sincronización con cada móvil ("base"). Comparando con
//! ella se sabe qué ha cambiado en cada lado: qué es nuevo, qué se ha borrado y qué ha cambiado.
//!
//! Modos:
//! - PC → móvil: el móvil queda igual que el PC.
//! - Móvil → PC: lo del móvil manda. Pasa al PC lo nuevo o cambiado en el móvil y lo borrado en él
//!   desde la última vez; lo que el móvil no ha tenido nunca no se toca.
//! - Lo más reciente: pasa en cada sentido lo que ha cambiado; si algo cambió en los dos, gana
//!   el cambio más reciente. Borrado en un lado y cambiado en el otro: se conserva.
//!
//! En el PC nunca se borra nada: lo que sobra va a la Papelera.

use crate::library::{self, Rated, Track};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const PHONE_MUSIC: &str = "Music/Kachiri";
pub const PHONE_DATA: &str = "Android/media/com.dusthandler.kachiri";

// ------------------------------------------------------------------------- el dispositivo

/// Un archivo del móvil. `path` va desde la raíz del almacenamiento, con '/'.
#[derive(Clone, Debug)]
pub struct DevFile {
    pub path: String,
    pub size: u64,
    /// Segundos desde 1970 (0 = no se sabe).
    pub mtime: u64,
}

/// Lo que hace falta de un móvil conectado. Hay una implementación para Windows (WPD), otra para
/// Linux (libmtp) y otra sobre una carpeta normal para las pruebas.
pub trait Device {
    fn name(&self) -> String;
    /// Archivos bajo una carpeta, en todas sus subcarpetas. `None` si la carpeta no existe.
    fn list(&mut self, dir: &str) -> io::Result<Option<Vec<DevFile>>>;
    fn read(&mut self, path: &str) -> io::Result<Option<Vec<u8>>>;
    fn write(&mut self, path: &str, data: &[u8]) -> io::Result<()>;
    /// Copia un archivo del PC al móvil (sustituye al que hubiera). `progress` recibe los bytes
    /// enviados de este archivo y devuelve false para cancelar.
    fn upload(&mut self, local: &Path, path: &str, size: u64, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<()>;
    fn download(&mut self, path: &str, local: &Path, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<()>;
    fn delete(&mut self, path: &str) -> io::Result<()>;
    /// Borra una carpeta solo si está vacía. Dice si la ha borrado.
    fn remove_if_empty(&mut self, dir: &str) -> io::Result<bool>;
    /// Sigue conectado (para distinguir un fallo suelto de un cable desenchufado).
    fn alive(&mut self) -> bool;
    /// Espacio libre en el almacenamiento, si se sabe.
    fn free_space(&mut self) -> Option<u64>;
}

pub fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "cancelado")
}

// ------------------------------------------------------------------------- lo que hay en cada lado

/// Una canción del PC que entra en la sincronización.
#[derive(Clone, Debug)]
pub struct PcSong {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub dur: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct PcPlaylist {
    pub name: String,
    pub tracks: Vec<PcSong>,
    pub file: PathBuf,
}

/// Foto del PC que se pasa al hilo de sincronización.
#[derive(Clone)]
pub struct PcSnapshot {
    /// Carpetas de la biblioteca. Tienen que estar todas: con un disco desconectado no se
    /// sincroniza, porque parecería que sus canciones se han borrado.
    pub roots: Vec<PathBuf>,
    pub songs: Vec<PcSong>,
    /// Canciones de esas carpetas quitadas de "Toda la música": su archivo sigue en el PC, así que
    /// del móvil no se trae otra copia encima.
    pub hidden: Vec<PathBuf>,
    pub ratings: Vec<(PathBuf, Rated)>,
    pub playlists: Vec<PcPlaylist>,
    pub playlists_dir: PathBuf,
    pub ratings_file: PathBuf,
    pub base_dir: PathBuf,
}

#[derive(Clone, Debug, Default)]
struct PhoneSong {
    size: u64,
    mtime: u64,
}

#[derive(Clone, Debug)]
struct PhonePlaylist {
    entries: Vec<Entry>,
    mtime: u64,
}

/// Una canción de una playlist, con lo que la playlist sabe de ella.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Ruta relativa a la biblioteca ("Artista/Disco/01 x.mp3").
    pub rel: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub dur: Option<f64>,
}

/// Lo leído del móvil.
pub struct PhoneState {
    pub device_id: String,
    pub model: String,
    songs: BTreeMap<String, PhoneSong>,
    /// Estrellas por clave del móvil ("Music/Kachiri/…", o de otras carpetas del móvil).
    ratings: Vec<(String, Rated)>,
    playlists: BTreeMap<String, PhonePlaylist>,
    /// Entradas de playlists del móvil que no están en Música/Kachiri (no pueden pasar al PC).
    foreign_entries: HashMap<String, Vec<String>>,
    pub free: Option<u64>,
}

/// Cómo quedó la última sincronización entre este PC y un móvil.
#[derive(Default, Debug, Clone)]
pub struct Base {
    /// rel → (tamaño en el PC, fecha en el PC, tamaño en el móvil, fecha en el móvil)
    songs: HashMap<String, (u64, u64, u64, u64)>,
    /// nombre → huella del contenido
    playlists: HashMap<String, u64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    PcToPhone,
    PhoneToPc,
    Newest,
}

// ------------------------------------------------------------------------- utilidades

fn norm(p: &Path) -> String {
    p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

/// Ruta de una canción dentro de la biblioteca. Si no está en ninguna carpeta de la biblioteca
/// (canción suelta), va a "<su carpeta>/<archivo>".
pub fn rel_of(path: &Path, roots: &[PathBuf]) -> String {
    let mut best: Option<&PathBuf> = None;
    for r in roots {
        if path.starts_with(r) && best.is_none_or(|b| r.as_os_str().len() > b.as_os_str().len()) {
            best = Some(r);
        }
    }
    if let Some(r) = best {
        if let Ok(rest) = path.strip_prefix(r) {
            let s = norm(rest);
            if !s.is_empty() {
                return s;
            }
        }
    }
    let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    match path.parent().and_then(|p| p.file_name()) {
        Some(parent) => format!("{}/{}", parent.to_string_lossy(), file),
        None => file,
    }
}

/// Nombre válido en Windows (lo que viene del móvil puede llevar ':' o '?').
fn safe_component(s: &str) -> String {
    let c: String = s.chars().map(|c| if "<>:\"\\|?*".contains(c) || c.is_control() { '_' } else { c }).collect();
    let c = c.trim_end_matches(['.', ' ']).to_string();
    if c.is_empty() { "_".into() } else { c }
}

fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn playlist_hash(rels: &[String]) -> u64 {
    fnv(&rels.join("\n"))
}

fn file_size_mtime(p: &Path) -> Option<(u64, u64)> {
    let m = fs::metadata(p).ok()?;
    if !m.is_file() {
        return None;
    }
    let mt = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    Some((m.len(), mt))
}

/// La fecha es la misma. MTP da las fechas en la hora local del móvil: si cambia de zona horaria (un
/// viaje) o entra el horario de verano, todas se mueven horas enteras (o cuartos de hora) a la vez.
/// Eso no es un cambio del archivo. Tampoco los 2 segundos de precisión de algunas tarjetas.
fn same_time(a: u64, b: u64) -> bool {
    let d = a.abs_diff(b);
    d <= 2 || (d <= 26 * 3600 && matches!(d % 900, 0..=2 | 898..=899))
}

fn phone_key(rel: &str) -> String {
    format!("{PHONE_MUSIC}/{rel}")
}

fn rel_of_key(key: &str) -> Option<&str> {
    key.strip_prefix(PHONE_MUSIC).and_then(|r| r.strip_prefix('/'))
}

fn to_track(path: PathBuf, title: &str, artist: &str, album: &str, dur: Option<f64>) -> Track {
    let mut t = Track::new(0, path);
    if !title.is_empty() {
        t.title = title.to_string();
        t.known = true;
    }
    t.artist = artist.to_string();
    t.album = album.to_string();
    t.dur = dur;
    t
}

// ------------------------------------------------------------------------- base

impl Base {
    pub fn load(file: &Path) -> Base {
        let mut b = Base::default();
        let Ok(text) = fs::read_to_string(file) else { return b };
        for line in text.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            match f.first() {
                Some(&"song") if f.len() >= 6 => {
                    let n = |i: usize| f[i].parse::<u64>().unwrap_or(0);
                    b.songs.insert(f[1].to_string(), (n(2), n(3), n(4), n(5)));
                }
                Some(&"playlist") if f.len() >= 3 => {
                    b.playlists.insert(f[1].to_string(), u64::from_str_radix(f[2], 16).unwrap_or(0));
                }
                _ => {}
            }
        }
        b
    }

    fn save(&self, file: &Path, id: &str, model: &str) -> io::Result<()> {
        let mut s = String::from("# Kachiri sync base 1\n");
        s.push_str(&format!("device\t{id}\t{model}\n"));
        let mut songs: Vec<_> = self.songs.iter().collect();
        songs.sort_by(|a, b| a.0.cmp(b.0));
        for (rel, (a, b, c, d)) in songs {
            s.push_str(&format!("song\t{rel}\t{a}\t{b}\t{c}\t{d}\n"));
        }
        let mut pls: Vec<_> = self.playlists.iter().collect();
        pls.sort();
        for (n, h) in pls {
            s.push_str(&format!("playlist\t{n}\t{h:x}\n"));
        }
        if let Some(d) = file.parent() {
            fs::create_dir_all(d)?;
        }
        library::write_atomic(file, s.as_bytes())
    }
}

// ------------------------------------------------------------------------- leer el móvil

/// Lee lo que hay en el móvil. Falla si Kachiri no se ha abierto nunca en él.
pub fn read_phone(dev: &mut dyn Device) -> Result<PhoneState, String> {
    let info = dev
        .read(&format!("{PHONE_DATA}/sync/device.txt"))
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "no-app".to_string())?;
    let info = String::from_utf8_lossy(&info).into_owned();
    let field = |k: &str| info.lines().find_map(|l| l.strip_prefix(&format!("{k}="))).unwrap_or("").trim().to_string();
    let device_id = field("id");
    if device_id.is_empty() {
        return Err("no-app".into());
    }
    let model = field("model");

    let mut songs = BTreeMap::new();
    for f in dev.list(PHONE_MUSIC).map_err(|e| e.to_string())?.unwrap_or_default() {
        if let Some(rel) = rel_of_key(&f.path) {
            if library::is_audio(Path::new(rel)) {
                songs.insert(rel.to_string(), PhoneSong { size: f.size, mtime: f.mtime });
            }
        }
    }
    let ratings = match dev.read(&format!("{PHONE_DATA}/ratings.tsv")).map_err(|e| e.to_string())? {
        Some(b) => library::parse_ratings(&String::from_utf8_lossy(&b)),
        None => Vec::new(),
    };
    let mut playlists = BTreeMap::new();
    let mut foreign_entries = HashMap::new();
    let pl_dir = format!("{PHONE_DATA}/playlists");
    for f in dev.list(&pl_dir).map_err(|e| e.to_string())?.unwrap_or_default() {
        let Some(name) = f.path.strip_prefix(&format!("{pl_dir}/")) else { continue };
        if name.contains('/') || !library::is_playlist_file(Path::new(name)) {
            continue;
        }
        let name = name.rsplit_once('.').map(|(n, _)| n).unwrap_or(name).to_string();
        let Some(bytes) = dev.read(&f.path).map_err(|e| e.to_string())? else { continue };
        let mut id = 0;
        let (tracks, _) = library::parse_m3u(&bytes, Path::new(""), &mut id);
        let mut entries = Vec::new();
        let mut foreign = Vec::new();
        for t in tracks {
            let key = t.path.to_string_lossy().replace('\\', "/");
            match rel_of_key(&key) {
                Some(rel) => entries.push(Entry { rel: rel.to_string(), title: t.title, artist: t.artist, album: t.album, dur: t.dur }),
                None => foreign.push(key),
            }
        }
        if !foreign.is_empty() {
            foreign_entries.insert(name.clone(), foreign);
        }
        playlists.insert(name, PhonePlaylist { entries, mtime: f.mtime });
    }
    let free = dev.free_space();
    Ok(PhoneState { device_id, model, songs, ratings, playlists, foreign_entries, free })
}

// ------------------------------------------------------------------------- el plan

/// Lo que va a hacer una sincronización. Se enseña antes de hacerlo.
#[derive(Default, Debug)]
pub struct Plan {
    pub mode: Option<Mode>,
    /// PC → móvil: (archivo del PC, ruta relativa, tamaño)
    pub to_phone: Vec<(PathBuf, String, u64)>,
    /// Móvil → PC: (ruta relativa, destino en el PC, tamaño, sustituye a uno que ya existe)
    pub to_pc: Vec<(String, PathBuf, u64, bool)>,
    /// Canciones que se borran del móvil (ruta relativa).
    pub del_phone: Vec<String>,
    /// Canciones del PC que van a la Papelera (ruta relativa, archivo).
    pub del_pc: Vec<(String, PathBuf)>,
    /// Estrellas que cambian en cada lado.
    pub stars_to_phone: usize,
    pub stars_to_pc: usize,
    /// Playlists que se escriben o se borran en cada lado (por nombre).
    pub pl_to_phone: Vec<String>,
    pub pl_del_phone: Vec<String>,
    pub pl_to_pc: Vec<String>,
    pub pl_del_pc: Vec<String>,
    /// Canciones del PC que el móvil no ha tenido nunca (en "móvil → PC" no se tocan).
    pub pc_only_untouched: usize,
    /// Canciones de playlists del móvil fuera de Música/Kachiri (no pueden pasar al PC).
    pub foreign_entries: usize,
    /// Canciones del PC que darían la misma ruta en el móvil que otra (solo pasa la primera).
    pub duplicates: Vec<PathBuf>,
    pub bytes_to_phone: u64,
    pub bytes_to_pc: u64,
    /// Lo que se libera en el móvil antes de copiar (canciones que se borran o se sustituyen).
    pub bytes_freed: u64,
    pub phone_free: Option<u64>,

    // Lo que hay que escribir.
    new_phone_ratings: Option<String>,
    new_pc_ratings: Option<Vec<(PathBuf, Rated)>>,
    phone_playlists: Vec<(String, String)>,
    pc_playlists: Vec<(String, Vec<Track>)>,
    phone_library: String,
    /// Para guardar la base al terminar: rel → (archivo del PC, tamaño en el móvil esperado).
    final_songs: Vec<(String, PathBuf)>,
    final_playlists: Vec<(String, u64)>,
    /// Carpetas de la biblioteca (ver `remove_empty_dirs`).
    roots: Vec<PathBuf>,
    base_file: PathBuf,
    device_id: String,
    model: String,
    playlists_dir: PathBuf,
    ratings_file: PathBuf,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.to_phone.is_empty()
            && self.to_pc.is_empty()
            && self.del_phone.is_empty()
            && self.del_pc.is_empty()
            && self.stars_to_phone == 0
            && self.stars_to_pc == 0
            && self.pl_to_phone.is_empty()
            && self.pl_del_phone.is_empty()
            && self.pl_to_pc.is_empty()
            && self.pl_del_pc.is_empty()
    }

    /// Cuánto falta de sitio en el móvil, si no cabe (dejando 200 MB libres para que respire).
    pub fn missing_space(&self) -> Option<u64> {
        let free = self.phone_free? + self.bytes_freed;
        let need = self.bytes_to_phone + 200 * 1024 * 1024;
        (self.bytes_to_phone > 0 && need > free).then(|| need - free)
    }
}

/// Una canción del PC con su ruta relativa, tamaño y fecha.
struct PcFile {
    song: PcSong,
    size: u64,
    mtime: u64,
}

/// Prepara el plan. No toca nada.
pub fn plan(pc: &PcSnapshot, phone: &PhoneState, mode: Mode) -> Plan {
    let base_file = pc.base_dir.join(format!("{}.tsv", safe_component(&phone.device_id)));
    let base = Base::load(&base_file);
    // Canciones que se estaban copiando al móvil cuando algo cortó la última sincronización (el
    // cable, un cuelgue): si en el móvil han quedado a medias, no son un cambio hecho allí.
    let pending: HashSet<String> =
        fs::read_to_string(pending_file(&base_file)).map(|t| t.lines().map(str::to_string).collect()).unwrap_or_default();
    let mut p = Plan {
        mode: Some(mode),
        phone_free: phone.free,
        roots: pc.roots.clone(),
        base_file,
        device_id: phone.device_id.clone(),
        model: phone.model.clone(),
        playlists_dir: pc.playlists_dir.clone(),
        ratings_file: pc.ratings_file.clone(),
        foreign_entries: phone.foreign_entries.values().map(|v| v.len()).sum(),
        ..Default::default()
    };

    // ---- Canciones del PC, por ruta relativa.
    let mut pcs: BTreeMap<String, PcFile> = BTreeMap::new();
    let mut seen_paths = HashSet::new();
    for s in &pc.songs {
        if !seen_paths.insert(s.path.clone()) {
            continue;
        }
        let Some((size, mtime)) = file_size_mtime(&s.path) else { continue };
        let rel = rel_of(&s.path, &pc.roots);
        if pcs.contains_key(&rel) {
            p.duplicates.push(s.path.clone());
            continue;
        }
        pcs.insert(rel, PcFile { song: s.clone(), size, mtime });
    }
    let dest_for = |rel: &str| -> PathBuf {
        if let Some(f) = pcs.get(rel) {
            return f.song.path.clone();
        }
        let root = pc.roots.first().cloned().unwrap_or_else(|| PathBuf::from("."));
        let mut d = root;
        for c in rel.split('/') {
            d.push(safe_component(c));
        }
        d
    };

    // ---- Qué ha cambiado en cada lado respecto a la base.
    let pc_changed = |rel: &str, f: &PcFile| match base.songs.get(rel) {
        Some(&(s, m, _, _)) => s != f.size || (m != 0 && m != f.mtime),
        None => true,
    };
    let ph_changed = |rel: &str, f: &PhoneSong| match base.songs.get(rel) {
        Some(&(_, _, s, m)) => s != f.size || (m != 0 && f.mtime != 0 && !same_time(m, f.mtime)),
        None => true,
    };
    let same_file = |a: &PcFile, b: &PhoneSong| a.size == b.size;
    let hidden: HashSet<String> = pc.hidden.iter().map(|p| rel_of(p, &pc.roots)).collect();

    let all: Vec<String> = pcs.keys().chain(phone.songs.keys()).cloned().collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    // Estado final de cada canción: en el PC (archivo) y en el móvil.
    let mut final_rels: Vec<(String, PathBuf)> = Vec::new();
    for rel in &all {
        let a = pcs.get(rel);
        let b = phone.songs.get(rel);
        let in_base = base.songs.contains_key(rel);
        if let (Some(a), Some(b)) = (a, b) {
            if pending.contains(rel) && !same_file(a, b) {
                p.to_phone.push((a.song.path.clone(), rel.clone(), a.size));
                p.bytes_freed += b.size;
                final_rels.push((rel.clone(), a.song.path.clone()));
                continue;
            }
        }
        // Quitada aquí a propósito: el móvil la pierde cuando le toca quedar como el PC, pero nunca
        // vuelve al PC desde el móvil.
        if let (None, Some(b)) = (a, b) {
            if hidden.contains(rel) {
                if mode == Mode::PcToPhone || (mode == Mode::Newest && in_base && !ph_changed(rel, b)) {
                    p.del_phone.push(rel.clone());
                    p.bytes_freed += b.size;
                }
                continue;
            }
        }
        match mode {
            Mode::PcToPhone => match (a, b) {
                (Some(a), Some(b)) => {
                    // Mismo tamaño y sin cambios en el PC desde la última vez: ya está.
                    let stale = !same_file(a, b) || (in_base && pc_changed(rel, a));
                    if stale {
                        p.to_phone.push((a.song.path.clone(), rel.clone(), a.size));
                        p.bytes_freed += b.size;
                    }
                    final_rels.push((rel.clone(), a.song.path.clone()));
                }
                (Some(a), None) => {
                    p.to_phone.push((a.song.path.clone(), rel.clone(), a.size));
                    final_rels.push((rel.clone(), a.song.path.clone()));
                }
                (None, Some(b)) => {
                    p.del_phone.push(rel.clone());
                    p.bytes_freed += b.size;
                }
                (None, None) => {}
            },
            Mode::PhoneToPc => match (a, b) {
                (Some(a), Some(b)) => {
                    // Si solo cambió en el PC, el móvil no tiene nada nuevo que pasar: se deja.
                    if !same_file(a, b) && ph_changed(rel, b) {
                        p.to_pc.push((rel.clone(), a.song.path.clone(), b.size, true));
                    }
                    final_rels.push((rel.clone(), a.song.path.clone()));
                }
                (None, Some(b)) => {
                    p.to_pc.push((rel.clone(), dest_for(rel), b.size, false));
                    final_rels.push((rel.clone(), dest_for(rel)));
                }
                (Some(a), None) => {
                    if in_base {
                        p.del_pc.push((rel.clone(), a.song.path.clone()));
                    } else {
                        p.pc_only_untouched += 1;
                    }
                }
                (None, None) => {}
            },
            Mode::Newest => match (a, b) {
                (Some(a), Some(b)) => {
                    if !same_file(a, b) {
                        let ca = pc_changed(rel, a);
                        let cb = ph_changed(rel, b);
                        let phone_wins = match (ca, cb) {
                            (true, false) => false,
                            (false, true) => true,
                            // Cambiado en los dos (o primera vez): gana el más reciente.
                            _ => b.mtime > a.mtime,
                        };
                        if phone_wins {
                            p.to_pc.push((rel.clone(), a.song.path.clone(), b.size, true));
                        } else {
                            p.to_phone.push((a.song.path.clone(), rel.clone(), a.size));
                            p.bytes_freed += b.size;
                        }
                    } else if in_base && pc_changed(rel, a) {
                        // Mismo tamaño pero retocada en el PC (etiquetas corregidas, p. ej.).
                        p.to_phone.push((a.song.path.clone(), rel.clone(), a.size));
                        p.bytes_freed += b.size;
                    }
                    final_rels.push((rel.clone(), a.song.path.clone()));
                }
                (Some(a), None) => {
                    // Si estaba en la base, se borró en el móvil: se borra del PC salvo que en el PC
                    // haya cambiado después (entonces se conserva y vuelve al móvil).
                    if in_base && !pc_changed(rel, a) {
                        p.del_pc.push((rel.clone(), a.song.path.clone()));
                    } else {
                        p.to_phone.push((a.song.path.clone(), rel.clone(), a.size));
                        final_rels.push((rel.clone(), a.song.path.clone()));
                    }
                }
                (None, Some(b)) => {
                    if in_base && !ph_changed(rel, b) {
                        p.del_phone.push(rel.clone());
                        p.bytes_freed += b.size;
                    } else {
                        p.to_pc.push((rel.clone(), dest_for(rel), b.size, false));
                        final_rels.push((rel.clone(), dest_for(rel)));
                    }
                }
                (None, None) => {}
            },
        }
    }
    p.bytes_to_phone = p.to_phone.iter().map(|x| x.2).sum();
    p.bytes_to_pc = p.to_pc.iter().map(|x| x.2).sum();
    let final_set: HashSet<&str> = final_rels.iter().map(|(r, _)| r.as_str()).collect();

    // ---- Estrellas.
    let path_rel: HashMap<&Path, &str> = pcs.iter().map(|(r, f)| (f.song.path.as_path(), r.as_str())).collect();
    let mut pc_by_rel: HashMap<String, (PathBuf, Rated)> = HashMap::new();
    for (path, r) in &pc.ratings {
        let rel = path_rel.get(path.as_path()).map(|s| s.to_string()).unwrap_or_else(|| rel_of(path, &pc.roots));
        pc_by_rel.insert(rel, (path.clone(), r.clone()));
    }
    let mut ph_by_rel: HashMap<String, Rated> = HashMap::new();
    let mut ph_other: Vec<(String, Rated)> = Vec::new();
    for (k, r) in &phone.ratings {
        match rel_of_key(k) {
            Some(rel) => {
                ph_by_rel.insert(rel.to_string(), r.clone());
            }
            None => ph_other.push((k.clone(), r.clone())),
        }
    }
    let zero = |r: &Rated| Rated { stars: 0, ..r.clone() };
    let mut new_ph: HashMap<String, Rated> = ph_by_rel.clone();
    let mut new_pc: HashMap<PathBuf, Rated> = pc.ratings.iter().cloned().collect();
    let keys: HashSet<String> = pc_by_rel.keys().chain(ph_by_rel.keys()).cloned().collect();
    for rel in keys {
        let a = pc_by_rel.get(&rel);
        let b = ph_by_rel.get(&rel);
        let a_stars = a.map(|x| x.1.stars).unwrap_or(0);
        let b_stars = b.map(|x| x.stars).unwrap_or(0);
        let winner: Option<Rated> = match mode {
            Mode::PcToPhone => {
                if !final_set.contains(rel.as_str()) {
                    continue;
                }
                a.map(|x| x.1.clone()).or_else(|| b.map(zero))
            }
            Mode::PhoneToPc => {
                if !phone.songs.contains_key(&rel) && b.is_none() {
                    continue;
                }
                b.cloned().or_else(|| a.map(|x| zero(&x.1)))
            }
            Mode::Newest => match (a, b) {
                (Some(a), Some(b)) => Some(if b.changed > a.1.changed { b.clone() } else { a.1.clone() }),
                (Some(a), None) => Some(a.1.clone()),
                (None, Some(b)) => Some(b.clone()),
                (None, None) => None,
            },
        };
        let Some(w) = winner else { continue };
        if w.stars != b_stars || b.is_none_or(|b| b.changed != w.changed) {
            if final_set.contains(rel.as_str()) || b.is_some() {
                if w.stars != b_stars {
                    p.stars_to_phone += 1;
                }
                new_ph.insert(rel.clone(), w.clone());
            }
        }
        if w.stars != a_stars || a.is_none_or(|a| a.1.changed != w.changed) {
            let path = a.map(|x| x.0.clone()).or_else(|| final_rels.iter().find(|(r, _)| *r == rel).map(|(_, p)| p.clone()));
            if let Some(path) = path {
                if w.stars != a_stars {
                    p.stars_to_pc += 1;
                }
                new_pc.insert(path, w);
            }
        }
    }
    // Las del móvil de canciones que salen del móvil sobran.
    for rel in &p.del_phone {
        new_ph.remove(rel);
    }
    let mut ph_rows: Vec<(String, Rated)> = new_ph.into_iter().map(|(rel, r)| (phone_key(&rel), r)).collect();
    ph_rows.extend(ph_other);
    let new_ph_text = library::format_ratings(ph_rows.iter().map(|(k, r)| (k.as_str(), r)));
    p.new_phone_ratings = Some(new_ph_text);
    p.new_pc_ratings = Some(new_pc.into_iter().collect());

    // ---- Playlists.
    let pc_pl: BTreeMap<String, &PcPlaylist> = pc.playlists.iter().map(|pl| (pl.name.clone(), pl)).collect();
    let pc_entries = |pl: &PcPlaylist| -> Vec<Entry> {
        pl.tracks
            .iter()
            .map(|t| Entry {
                rel: path_rel.get(t.path.as_path()).map(|s| s.to_string()).unwrap_or_else(|| rel_of(&t.path, &pc.roots)),
                title: t.title.clone(),
                artist: t.artist.clone(),
                album: t.album.clone(),
                dur: t.dur,
            })
            .collect()
    };
    let rels = |e: &[Entry]| e.iter().map(|x| x.rel.clone()).collect::<Vec<_>>();
    let names: std::collections::BTreeSet<String> = pc_pl.keys().chain(phone.playlists.keys()).cloned().collect();
    let pl_mtime = |pl: &PcPlaylist| file_size_mtime(&pl.file).map(|x| x.1).unwrap_or(0);
    let mut final_pl: Vec<(String, Vec<Entry>)> = Vec::new();
    for name in names {
        let a = pc_pl.get(&name).map(|pl| (pc_entries(pl), pl_mtime(pl)));
        let b = phone.playlists.get(&name);
        let in_base = base.playlists.get(&name).copied();
        let ha = a.as_ref().map(|(e, _)| playlist_hash(&rels(e)));
        let hb = b.map(|pl| playlist_hash(&rels(&pl.entries)));
        let a_changed = ha.is_some() && ha != in_base;
        let b_changed = hb.is_some() && hb != in_base;
        // Resultado: Some(entradas) = existe con ese contenido; None = no existe.
        let result: Option<Vec<Entry>> = match mode {
            Mode::PcToPhone => a.as_ref().map(|(e, _)| e.clone()),
            Mode::PhoneToPc => match (&a, b) {
                (_, Some(b)) => Some(b.entries.clone()),
                (Some((e, _)), None) => {
                    if in_base.is_some() {
                        None
                    } else {
                        Some(e.clone())
                    }
                }
                (None, None) => None,
            },
            Mode::Newest => match (&a, b) {
                (Some((ea, ma)), Some(b)) => {
                    if ha == hb {
                        Some(ea.clone())
                    } else if a_changed && !b_changed {
                        Some(ea.clone())
                    } else if b_changed && !a_changed {
                        Some(b.entries.clone())
                    } else if b.mtime > *ma {
                        Some(b.entries.clone())
                    } else {
                        Some(ea.clone())
                    }
                }
                (Some((ea, _)), None) => {
                    if in_base.is_some() && !a_changed { None } else { Some(ea.clone()) }
                }
                (None, Some(b)) => {
                    if in_base.is_some() && !b_changed { None } else { Some(b.entries.clone()) }
                }
                (None, None) => None,
            },
        };
        let hr = result.as_ref().map(|e| playlist_hash(&rels(e)));
        // Móvil
        match (&result, b) {
            (Some(e), _) if hr != hb => {
                p.pl_to_phone.push(name.clone());
                p.phone_playlists.push((name.clone(), phone_playlist_text(e, phone.foreign_entries.get(&name))));
            }
            (None, Some(_)) => p.pl_del_phone.push(name.clone()),
            _ => {}
        }
        // PC (en "PC → móvil" el PC no cambia)
        if mode != Mode::PcToPhone {
            match (&result, &a) {
                (Some(e), _) if hr != ha => {
                    p.pl_to_pc.push(name.clone());
                    let tracks = e
                        .iter()
                        .map(|x| to_track(dest_for(&x.rel), &x.title, &x.artist, &x.album, x.dur))
                        .collect();
                    p.pc_playlists.push((name.clone(), tracks));
                }
                (None, Some(_)) => p.pl_del_pc.push(name.clone()),
                _ => {}
            }
        }
        if let Some(e) = result {
            final_pl.push((name, e));
        }
    }
    p.final_playlists = final_pl.iter().map(|(n, e)| (n.clone(), playlist_hash(&rels(e)))).collect();

    // ---- Lo que el PC sabe de cada canción, para que el móvil la enseñe igual.
    let mut lib = format!("# Kachiri library 1: file, title, artist, album, duration (s)\n");
    let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    for (rel, _) in &final_rels {
        if let Some(f) = pcs.get(rel) {
            let s = &f.song;
            lib.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\n",
                phone_key(rel),
                clean(&s.title),
                clean(&s.artist),
                clean(&s.album),
                s.dur.map(|d| format!("{d:.1}")).unwrap_or_default()
            ));
        }
    }
    p.phone_library = lib;
    p.final_songs = final_rels;
    p
}

/// Quita las carpetas que se hayan quedado vacías al irse `path`, sin pasar de la biblioteca.
fn remove_empty_dirs(path: &Path, roots: &[PathBuf]) {
    let mut dir = path.parent();
    while let Some(d) = dir.filter(|d| roots.iter().any(|r| *d != r.as_path() && d.starts_with(r))) {
        // Si tiene algo dentro, el sistema no la borra.
        if fs::remove_dir(d).is_err() {
            return;
        }
        dir = d.parent();
    }
}

/// Lista de lo que se está copiando al móvil, junto a la base.
fn pending_file(base: &Path) -> PathBuf {
    base.with_extension("pending")
}

fn phone_playlist_text(entries: &[Entry], foreign: Option<&Vec<String>>) -> String {
    let mut tracks: Vec<Track> =
        entries.iter().map(|e| to_track(PathBuf::from(phone_key(&e.rel)), &e.title, &e.artist, &e.album, e.dur)).collect();
    // Las canciones de la playlist que estaban en otras carpetas del móvil se conservan.
    if let Some(f) = foreign {
        tracks.extend(f.iter().map(|k| Track::new(0, PathBuf::from(k))));
    }
    library::format_tracks(&tracks).replace('\\', "/")
}

// ------------------------------------------------------------------------- hacerlo

/// Cómo va la sincronización (para la barra de progreso).
#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub files_done: usize,
    pub files_total: usize,
    pub current: String,
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub copied_to_phone: usize,
    pub copied_to_pc: usize,
    pub deleted_phone: usize,
    pub trashed_pc: usize,
    pub errors: Vec<String>,
    pub cancelled: bool,
    /// Se ha perdido el móvil a mitad (cable desenchufado).
    pub lost: bool,
    /// Hay que volver a leer la biblioteca del PC (han llegado o se han ido canciones).
    pub pc_library_changed: bool,
}

/// Hace lo planeado. `report` recibe el progreso y devuelve false para cancelar.
pub fn apply(dev: &mut dyn Device, plan: &Plan, report: &mut dyn FnMut(&Progress) -> bool) -> Outcome {
    let mut out = Outcome::default();
    let mut prog = Progress {
        total_bytes: plan.bytes_to_phone + plan.bytes_to_pc,
        files_total: plan.to_phone.len() + plan.to_pc.len() + plan.del_phone.len() + plan.del_pc.len(),
        ..Default::default()
    };
    let mut phone_sizes: HashMap<String, (u64, u64)> = HashMap::new();
    let mut failed: HashSet<String> = HashSet::new();
    let pending = pending_file(&plan.base_file);
    if !plan.to_phone.is_empty() {
        // Si algo corta la copia, la próxima vez se sabrá qué canciones pueden estar a medias.
        let list: String = plan.to_phone.iter().map(|(_, rel, _)| format!("{rel}\n")).collect();
        let saved = pending.parent().map(fs::create_dir_all).unwrap_or(Ok(())).and_then(|()| library::write_atomic(&pending, list.as_bytes()));
        if let Err(e) = saved {
            out.errors.push(format!("{}: {e}", pending.display()));
            return out;
        }
    }

    // 1. Primero se libera espacio en el móvil.
    for rel in &plan.del_phone {
        prog.current = rel.clone();
        if !report(&prog) {
            out.cancelled = true;
            break;
        }
        match dev.delete(&phone_key(rel)) {
            Ok(()) => out.deleted_phone += 1,
            Err(e) => {
                failed.insert(rel.clone());
                out.errors.push(format!("{rel}: {e}"));
                if !dev.alive() {
                    out.lost = true;
                    break;
                }
            }
        }
        prog.files_done += 1;
    }
    // Las carpetas que se han quedado vacías sobran.
    if !out.cancelled && !out.lost {
        let mut dirs: HashSet<&str> = HashSet::new();
        for rel in &plan.del_phone {
            let mut d = rel.as_str();
            while let Some((up, _)) = d.rsplit_once('/') {
                dirs.insert(up);
                d = up;
            }
        }
        let mut dirs: Vec<&str> = dirs.into_iter().collect();
        // De dentro hacia fuera.
        dirs.sort_by_key(|d| std::cmp::Reverse(d.matches('/').count()));
        for d in dirs {
            let _ = dev.remove_if_empty(&phone_key(d));
        }
    }
    // 2. Del PC al móvil.
    if !out.cancelled && !out.lost {
        for (local, rel, size) in &plan.to_phone {
            prog.current = rel.clone();
            let start = prog.done_bytes;
            let mut cancel = false;
            let r = dev.upload(local, &phone_key(rel), *size, &mut |n| {
                prog.done_bytes = start + n;
                if report(&prog) {
                    true
                } else {
                    cancel = true;
                    false
                }
            });
            prog.done_bytes = start + size;
            prog.files_done += 1;
            match r {
                Ok(()) => {
                    out.copied_to_phone += 1;
                    phone_sizes.insert(rel.clone(), (*size, 0));
                }
                Err(_) if cancel => {
                    out.cancelled = true;
                    failed.insert(rel.clone());
                    break;
                }
                Err(e) => {
                    failed.insert(rel.clone());
                    // Con el cable fuera no hay más que explicar: no es un fallo de esta canción.
                    if !dev.alive() {
                        out.lost = true;
                        break;
                    }
                    out.errors.push(format!("{rel}: {e}"));
                }
            }
        }
    }
    // 3. Del móvil al PC (primero a un temporal; si sustituye a otro, el viejo va a la Papelera).
    if !out.cancelled && !out.lost {
        for (rel, dest, size, replaces) in &plan.to_pc {
            prog.current = rel.clone();
            let start = prog.done_bytes;
            let tmp = dest.with_extension(format!(
                "{}.kachiri-tmp",
                dest.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default()
            ));
            if let Some(d) = dest.parent() {
                let _ = fs::create_dir_all(d);
            }
            let mut cancel = false;
            let r = dev.download(&phone_key(rel), &tmp, &mut |n| {
                prog.done_bytes = start + n;
                if report(&prog) {
                    true
                } else {
                    cancel = true;
                    false
                }
            });
            prog.done_bytes = start + size;
            prog.files_done += 1;
            let r = r.and_then(|()| {
                if *replaces && dest.exists() {
                    trash::to_trash(dest)?;
                }
                fs::rename(&tmp, dest)
            });
            match r {
                Ok(()) => {
                    out.copied_to_pc += 1;
                    out.pc_library_changed = true;
                }
                Err(e) => {
                    let _ = fs::remove_file(&tmp);
                    failed.insert(rel.clone());
                    if cancel {
                        out.cancelled = true;
                        break;
                    }
                    // Con el cable fuera no hay más que explicar: no es un fallo de esta canción.
                    if !dev.alive() {
                        out.lost = true;
                        break;
                    }
                    out.errors.push(format!("{rel}: {e}"));
                }
            }
        }
    }
    // 4. Lo que sobra en el PC, a la Papelera.
    if !out.cancelled && !out.lost {
        for (rel, path) in &plan.del_pc {
            prog.current = path.to_string_lossy().into_owned();
            if !report(&prog) {
                out.cancelled = true;
                break;
            }
            match trash::to_trash(path) {
                Ok(()) => {
                    out.trashed_pc += 1;
                    out.pc_library_changed = true;
                    remove_empty_dirs(path, &plan.roots);
                }
                Err(e) => {
                    failed.insert(rel.clone());
                    out.errors.push(format!("{}: {e}", path.display()));
                }
            }
            prog.files_done += 1;
        }
    }
    if out.cancelled || out.lost {
        // Se deja todo como estaba la base: la próxima vez se retoma donde se quedó.
        return out;
    }

    // 5. Estrellas y playlists, en los dos lados.
    prog.current = String::new();
    report(&prog);
    if let Some(text) = &plan.new_phone_ratings {
        if let Err(e) = dev.write(&format!("{PHONE_DATA}/ratings.tsv"), text.as_bytes()) {
            out.errors.push(format!("ratings.tsv: {e}"));
        }
    }
    for name in &plan.pl_del_phone {
        let _ = dev.delete(&format!("{PHONE_DATA}/playlists/{}.m3u8", library::sanitize_name(name)));
    }
    for (name, text) in &plan.phone_playlists {
        if let Err(e) = dev.write(&format!("{PHONE_DATA}/playlists/{}.m3u8", library::sanitize_name(name)), text.as_bytes()) {
            out.errors.push(format!("{name}: {e}"));
        }
    }
    if let Some(rows) = &plan.new_pc_ratings {
        let mut r = library::Ratings::load(plan.ratings_file.clone());
        r.replace_all(rows.clone());
        if let Err(e) = r.save() {
            out.errors.push(format!("ratings.tsv: {e}"));
        }
    }
    for name in &plan.pl_del_pc {
        let f = library::playlist_path(&plan.playlists_dir, name);
        if f.exists() {
            if let Err(e) = trash::to_trash(&f) {
                out.errors.push(format!("{name}: {e}"));
            }
        }
    }
    for (name, tracks) in &plan.pc_playlists {
        if let Err(e) = library::save_tracks(&library::playlist_path(&plan.playlists_dir, &library::sanitize_name(name)), tracks) {
            out.errors.push(format!("{name}: {e}"));
        }
    }
    if let Err(e) = dev.write(&format!("{PHONE_DATA}/sync/library.tsv"), plan.phone_library.as_bytes()) {
        out.errors.push(format!("library.tsv: {e}"));
    }

    // 6. La base: cómo ha quedado todo. Se vuelve a mirar el móvil para apuntar tamaños y fechas reales.
    let listed = match dev.list(PHONE_MUSIC) {
        Ok(l) => l.unwrap_or_default(),
        Err(e) => {
            out.lost = !dev.alive();
            out.errors.push(e.to_string());
            return out;
        }
    };
    let listed: HashMap<String, (u64, u64)> = listed
        .into_iter()
        .filter_map(|f| rel_of_key(&f.path).map(|r| (r.to_string(), (f.size, f.mtime))))
        .collect();
    let mut base = Base::default();
    for (rel, pc_path) in &plan.final_songs {
        if failed.contains(rel) {
            continue;
        }
        let (Some((ps, pm)), Some(&(ms, mm))) = (file_size_mtime(pc_path), listed.get(rel).or(phone_sizes.get(rel))) else {
            continue;
        };
        base.songs.insert(rel.clone(), (ps, pm, ms, mm));
    }
    // Lo que no se pudo copiar o borrar sigue como estaba en la base anterior: se reintentará.
    if !failed.is_empty() {
        let old = Base::load(&plan.base_file);
        for rel in &failed {
            if let Some(v) = old.songs.get(rel) {
                base.songs.entry(rel.clone()).or_insert(*v);
            }
        }
    }
    base.playlists = plan.final_playlists.iter().cloned().collect();
    if let Err(e) = base.save(&plan.base_file, &plan.device_id, &plan.model) {
        out.errors.push(format!("base: {e}"));
    } else {
        let _ = fs::remove_file(&pending);
    }
    out
}

// ------------------------------------------------------------------------- Papelera

pub mod trash {
    use std::io;
    use std::path::Path;

    /// Manda un archivo a la Papelera de Windows (se puede recuperar).
    #[cfg(windows)]
    pub fn to_trash(path: &Path) -> io::Result<()> {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::UI::Shell::{
            FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW,
            SHFileOperationW,
        };
        let abs = std::path::absolute(path)?;
        // Lista terminada en doble cero.
        let mut from: Vec<u16> = abs.as_os_str().encode_wide().collect();
        from.push(0);
        from.push(0);
        let mut op = SHFILEOPSTRUCTW {
            wFunc: FO_DELETE,
            pFrom: windows::core::PCWSTR(from.as_ptr()),
            // Un USB no tiene Papelera: en ese caso Windows avisa de que se borraría para siempre.
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING).0 as u16,
            ..Default::default()
        };
        let r = unsafe { SHFileOperationW(&mut op) };
        if r != 0 || op.fAnyOperationsAborted.as_bool() {
            return Err(io::Error::other(format!("no se pudo mandar a la Papelera (código {r})")));
        }
        Ok(())
    }

    /// Papelera de Linux según la especificación de freedesktop.org (la que usan Dolphin, Nautilus…).
    #[cfg(not(windows))]
    pub fn to_trash(path: &Path) -> io::Result<()> {
        use std::fs;
        use std::os::unix::fs::MetadataExt;
        let abs = std::path::absolute(path)?;
        let dev = fs::metadata(&abs)?.dev();
        let home_trash = std::env::var_os("XDG_DATA_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/share")))
            .map(|d| d.join("Trash"));
        // La de la carpeta personal si está en el mismo disco; si no, la del propio disco.
        let trash = match &home_trash {
            Some(t) if fs::create_dir_all(t).is_ok() && fs::metadata(t).map(|m| m.dev() == dev).unwrap_or(false) => t.clone(),
            _ => {
                let mut top = abs.clone();
                while let Some(parent) = top.parent() {
                    if fs::metadata(parent).map(|m| m.dev() != dev).unwrap_or(true) {
                        break;
                    }
                    top = parent.to_path_buf();
                }
                top.join(format!(".Trash-{}", unsafe { libc_getuid() }))
            }
        };
        let files = trash.join("files");
        let info = trash.join("info");
        fs::create_dir_all(&files)?;
        fs::create_dir_all(&info)?;
        let name = abs.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "archivo".into());
        let (stem, ext) = match name.rsplit_once('.') {
            Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
            _ => (name.clone(), String::new()),
        };
        let mut target = name.clone();
        let mut i = 1;
        while files.join(&target).exists() || info.join(format!("{target}.trashinfo")).exists() {
            i += 1;
            target = format!("{stem} ({i}){ext}");
        }
        let enc: String = abs
            .to_string_lossy()
            .bytes()
            .map(|b| if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect();
        let date = chrono_like_now();
        fs::write(info.join(format!("{target}.trashinfo")), format!("[Trash Info]\nPath={enc}\nDeletionDate={date}\n"))?;
        if let Err(e) = fs::rename(&abs, files.join(&target)) {
            let _ = fs::remove_file(info.join(format!("{target}.trashinfo")));
            return Err(e);
        }
        Ok(())
    }

    #[cfg(not(windows))]
    unsafe fn libc_getuid() -> u32 {
        unsafe extern "C" {
            fn getuid() -> u32;
        }
        unsafe { getuid() }
    }

    /// Fecha local en formato ISO (sin depender de librerías de fechas).
    #[cfg(not(windows))]
    fn chrono_like_now() -> String {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        let days = secs.div_euclid(86400);
        let rem = secs.rem_euclid(86400);
        // Algoritmo de Howard Hinnant para pasar días a fecha civil.
        let z = days + 719468;
        let era = z.div_euclid(146097);
        let doe = z - era * 146097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = if m <= 2 { y + 1 } else { y };
        format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}", rem / 3600, (rem % 3600) / 60, rem % 60)
    }
}

// ------------------------------------------------------------------------- móvil de pruebas

/// Un "móvil" que es una carpeta normal. Sirve para las pruebas.
#[cfg(test)]
pub struct FolderDevice {
    pub root: PathBuf,
}

#[cfg(test)]
impl Device for FolderDevice {
    fn name(&self) -> String {
        "Carpeta".into()
    }
    fn list(&mut self, dir: &str) -> io::Result<Option<Vec<DevFile>>> {
        let d = self.root.join(dir);
        if !d.is_dir() {
            return Ok(None);
        }
        let mut out = Vec::new();
        let mut stack = vec![d];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(&d)? {
                let e = e?;
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if let Some((size, mtime)) = file_size_mtime(&p) {
                    out.push(DevFile { path: norm(p.strip_prefix(&self.root).unwrap()), size, mtime });
                }
            }
        }
        Ok(Some(out))
    }
    fn read(&mut self, path: &str) -> io::Result<Option<Vec<u8>>> {
        match fs::read(self.root.join(path)) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
    fn write(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        let p = self.root.join(path);
        fs::create_dir_all(p.parent().unwrap())?;
        fs::write(p, data)
    }
    fn upload(&mut self, local: &Path, path: &str, size: u64, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
        let p = self.root.join(path);
        fs::create_dir_all(p.parent().unwrap())?;
        fs::copy(local, &p)?;
        if !progress(size) {
            return Err(cancelled());
        }
        Ok(())
    }
    fn download(&mut self, path: &str, local: &Path, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
        let n = fs::copy(self.root.join(path), local)?;
        if !progress(n) {
            return Err(cancelled());
        }
        Ok(())
    }
    fn delete(&mut self, path: &str) -> io::Result<()> {
        fs::remove_file(self.root.join(path))
    }
    fn remove_if_empty(&mut self, dir: &str) -> io::Result<bool> {
        Ok(fs::remove_dir(self.root.join(dir)).is_ok())
    }
    fn alive(&mut self) -> bool {
        self.root.is_dir()
    }
    fn free_space(&mut self) -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kachiri-sync-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn put(p: &Path, content: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, content).unwrap();
    }

    struct World {
        pc_root: PathBuf,
        data: PathBuf,
        phone: PathBuf,
    }

    impl World {
        fn new(name: &str) -> World {
            let d = tmp(name);
            let w = World { pc_root: d.join("Musica"), data: d.join("data"), phone: d.join("phone") };
            fs::create_dir_all(w.data.join("playlists")).unwrap();
            put(&w.phone.join(PHONE_DATA).join("sync/device.txt"), "id=abc-123\nmodel=Pixel 4a\n");
            w
        }
        fn snapshot(&self) -> PcSnapshot {
            let mut files = Vec::new();
            library::collect_audio(&self.pc_root, &mut files);
            let songs = files
                .iter()
                .map(|p| PcSong { path: p.clone(), title: library_stem(p), artist: "Artista".into(), album: "Disco".into(), dur: Some(60.0) })
                .collect();
            let ratings = library::Ratings::load(self.data.join("ratings.tsv"));
            let mut id = 0;
            let playlists = library::load_all(&self.data.join("playlists"), &mut id)
                .into_iter()
                .map(|pl| PcPlaylist {
                    file: library::playlist_path(&self.data.join("playlists"), &pl.name),
                    name: pl.name,
                    tracks: pl
                        .tracks
                        .into_iter()
                        .map(|t| PcSong { path: t.path, title: t.title, artist: t.artist, album: t.album, dur: t.dur })
                        .collect(),
                })
                .collect();
            PcSnapshot {
                roots: vec![self.pc_root.clone()],
                songs,
                hidden: Vec::new(),
                ratings: ratings.entries().map(|(p, r)| (p.clone(), r.clone())).collect(),
                playlists,
                playlists_dir: self.data.join("playlists"),
                ratings_file: self.data.join("ratings.tsv"),
                base_dir: self.data.join("devices"),
            }
        }
        fn sync(&self, mode: Mode) -> (Plan, Outcome) {
            let mut dev = FolderDevice { root: self.phone.clone() };
            let st = read_phone(&mut dev).unwrap();
            let plan = plan(&self.snapshot(), &st, mode);
            let out = apply(&mut dev, &plan, &mut |_| true);
            (plan, out)
        }
        fn phone_song(&self, rel: &str) -> PathBuf {
            self.phone.join(PHONE_MUSIC).join(rel)
        }
    }

    fn library_stem(p: &Path) -> String {
        p.file_stem().unwrap().to_string_lossy().into_owned()
    }

    fn rate(w: &World, rel: &str, stars: u8, changed: u64) {
        let mut r = library::Ratings::load(w.data.join("ratings.tsv"));
        let mut rows: Vec<(PathBuf, Rated)> = r.entries().map(|(p, r)| (p.clone(), r.clone())).collect();
        rows.retain(|(p, _)| *p != w.pc_root.join(rel));
        rows.push((w.pc_root.join(rel), Rated { stars, changed, artist: "Artista".into(), title: "t".into(), dur: None }));
        r.replace_all(rows);
        r.save().unwrap();
    }

    fn phone_ratings(w: &World) -> HashMap<String, u8> {
        let t = fs::read_to_string(w.phone.join(PHONE_DATA).join("ratings.tsv")).unwrap_or_default();
        library::parse_ratings(&t).into_iter().map(|(k, r)| (k, r.stars)).collect()
    }

    #[test]
    fn pc_to_phone_copies_everything_and_mirrors() {
        let w = World::new("mirror");
        put(&w.pc_root.join("A/Disco/01 uno.mp3"), "uno");
        put(&w.pc_root.join("B/02 dos.mp3"), "dos-dos");
        put(&w.phone_song("Sobra/x.mp3"), "sobra");
        rate(&w, "A/Disco/01 uno.mp3", 4, 1000);
        let (plan, out) = w.sync(Mode::PcToPhone);
        assert_eq!(plan.to_phone.len(), 2);
        assert_eq!(plan.del_phone, vec!["Sobra/x.mp3".to_string()]);
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert_eq!(fs::read_to_string(w.phone_song("A/Disco/01 uno.mp3")).unwrap(), "uno");
        assert!(!w.phone_song("Sobra/x.mp3").exists());
        assert_eq!(phone_ratings(&w).get("Music/Kachiri/A/Disco/01 uno.mp3"), Some(&4));
        // Una segunda vez no hay nada que hacer.
        let (plan2, _) = w.sync(Mode::PcToPhone);
        assert!(plan2.is_empty(), "{plan2:?}");
        // La app del móvil ve el título que da el PC.
        let lib = fs::read_to_string(w.phone.join(PHONE_DATA).join("sync/library.tsv")).unwrap();
        assert!(lib.contains("Music/Kachiri/B/02 dos.mp3\t02 dos\tArtista\tDisco"));
    }

    #[test]
    fn already_there_is_not_copied_again() {
        let w = World::new("same");
        put(&w.pc_root.join("A/01 uno.mp3"), "uno");
        put(&w.phone_song("A/01 uno.mp3"), "uno");
        let (plan, _) = w.sync(Mode::PcToPhone);
        assert!(plan.to_phone.is_empty());
    }

    #[test]
    fn phone_to_pc_never_deletes_what_the_phone_never_had() {
        let w = World::new("p2pc");
        put(&w.pc_root.join("A/01 uno.mp3"), "uno");
        put(&w.pc_root.join("A/02 nunca.mp3"), "nunca");
        put(&w.phone_song("A/01 uno.mp3"), "uno");
        put(&w.phone_song("Nuevo/03 tres.mp3"), "tres");
        let (plan, out) = w.sync(Mode::PhoneToPc);
        assert!(plan.del_pc.is_empty());
        assert_eq!(plan.pc_only_untouched, 1);
        assert_eq!(plan.to_pc.len(), 1);
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert_eq!(fs::read_to_string(w.pc_root.join("Nuevo/03 tres.mp3")).unwrap(), "tres");
        assert!(w.pc_root.join("A/02 nunca.mp3").exists());
    }

    #[test]
    fn newest_moves_changes_both_ways_and_deletions() {
        let w = World::new("newest");
        put(&w.pc_root.join("A/01 uno.mp3"), "uno");
        put(&w.pc_root.join("B/Disco/02 dos.mp3"), "dos");
        rate(&w, "A/01 uno.mp3", 3, 1000);
        let (_, out) = w.sync(Mode::PcToPhone);
        assert!(out.errors.is_empty());
        // En el móvil: se borra una canción, llega otra y se cambian las estrellas (más tarde).
        fs::remove_file(w.phone_song("B/Disco/02 dos.mp3")).unwrap();
        put(&w.phone_song("C/09 nueva.mp3"), "nueva");
        let mut rows = library::parse_ratings(&fs::read_to_string(w.phone.join(PHONE_DATA).join("ratings.tsv")).unwrap());
        rows.iter_mut().for_each(|(_, r)| {
            r.stars = 5;
            r.changed = 5000;
        });
        put(&w.phone.join(PHONE_DATA).join("ratings.tsv"), &library::format_ratings(rows.iter().map(|(k, r)| (k.as_str(), r))));
        // En el PC: una canción nueva.
        put(&w.pc_root.join("D/05 pc.mp3"), "pc");
        let (plan, out) = w.sync(Mode::Newest);
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert_eq!(plan.del_pc.len(), 1, "{plan:?}");
        assert_eq!(plan.to_pc.len(), 1);
        assert_eq!(plan.to_phone.len(), 1);
        assert_eq!(plan.stars_to_pc, 1);
        assert!(w.phone_song("D/05 pc.mp3").exists());
        assert!(!w.pc_root.join("B").exists(), "la carpeta que se queda vacía también se va");
        assert!(w.pc_root.join("C/09 nueva.mp3").exists());
        let r = library::Ratings::load(w.data.join("ratings.tsv"));
        assert_eq!(r.get(&w.pc_root.join("A/01 uno.mp3")), 5);
        // Y luego no queda nada pendiente.
        let (again, _) = w.sync(Mode::Newest);
        assert!(again.is_empty(), "{again:?}");
    }

    #[test]
    fn hidden_songs_leave_the_phone_but_never_come_back_over_the_original() {
        let w = World::new("hidden");
        put(&w.pc_root.join("A/01 uno.mp3"), "uno");
        put(&w.pc_root.join("A/02 dos.mp3"), "dos");
        let (_, out) = w.sync(Mode::PcToPhone);
        assert!(out.errors.is_empty());
        let hide = |w: &World| {
            let mut pc = w.snapshot();
            let two = w.pc_root.join("A/02 dos.mp3");
            pc.songs.retain(|s| s.path != two);
            pc.hidden.push(two);
            pc
        };
        let st = read_phone(&mut FolderDevice { root: w.phone.clone() }).unwrap();
        // Del móvil al PC no se trae nada encima del archivo que sigue ahí.
        let p = plan(&hide(&w), &st, Mode::PhoneToPc);
        assert!(p.to_pc.is_empty() && p.del_phone.is_empty() && p.del_pc.is_empty(), "{p:?}");
        // En los otros dos modos, el móvil la pierde.
        for mode in [Mode::PcToPhone, Mode::Newest] {
            let p = plan(&hide(&w), &st, mode);
            assert_eq!(p.del_phone, vec!["A/02 dos.mp3".to_string()], "{mode:?}");
            assert!(p.to_pc.is_empty());
        }
        // Si en el móvil ha cambiado, se deja allí, pero tampoco pasa al PC.
        put(&w.phone_song("A/02 dos.mp3"), "dos, otra versión");
        let st = read_phone(&mut FolderDevice { root: w.phone.clone() }).unwrap();
        let p = plan(&hide(&w), &st, Mode::Newest);
        assert!(p.to_pc.is_empty() && p.del_phone.is_empty(), "{p:?}");
        assert_eq!(fs::read_to_string(w.pc_root.join("A/02 dos.mp3")).unwrap(), "dos");
    }

    #[test]
    fn playlists_travel_with_relative_paths() {
        let w = World::new("playlists");
        put(&w.pc_root.join("A/01 uno.mp3"), "uno");
        let t = to_track(w.pc_root.join("A/01 uno.mp3"), "Uno", "Artista", "Disco", Some(61.0));
        library::save_tracks(&library::playlist_path(&w.data.join("playlists"), "Favoritas"), &[t]).unwrap();
        let (_, out) = w.sync(Mode::PcToPhone);
        assert!(out.errors.is_empty());
        let text = fs::read_to_string(w.phone.join(PHONE_DATA).join("playlists/Favoritas.m3u8")).unwrap();
        assert!(text.contains("\nMusic/Kachiri/A/01 uno.mp3\n"), "{text}");
        // Una playlist nueva en el móvil pasa al PC con rutas del PC.
        put(
            &w.phone.join(PHONE_DATA).join("playlists/Movil.m3u8"),
            "#EXTM3U\n#KACHIRI:1\n#KACHIRI-TITLE:Uno\nMusic/Kachiri/A/01 uno.mp3\n",
        );
        let (plan, out) = w.sync(Mode::Newest);
        assert!(out.errors.is_empty());
        assert_eq!(plan.pl_to_pc, vec!["Movil".to_string()]);
        let pc = fs::read_to_string(library::playlist_path(&w.data.join("playlists"), "Movil")).unwrap();
        // (En Windows, con las barras de Windows.)
        let file = w.pc_root.join("A").join("01 uno.mp3");
        assert!(pc.contains(&file.to_string_lossy().into_owned()), "{pc}");
        // Borrada en el PC → en "lo más reciente" se borra en el móvil.
        fs::remove_file(library::playlist_path(&w.data.join("playlists"), "Favoritas")).unwrap();
        let (plan, _) = w.sync(Mode::Newest);
        assert_eq!(plan.pl_del_phone, vec!["Favoritas".to_string()]);
        assert!(!w.phone.join(PHONE_DATA).join("playlists/Favoritas.m3u8").exists());
    }

    #[test]
    fn half_copied_song_never_replaces_the_original() {
        let w = World::new("half");
        put(&w.pc_root.join("A/01 uno.mp3"), "entera y verdadera");
        // El cable se soltó a mitad: en el móvil hay un trozo, y es más reciente que el original.
        put(&w.phone_song("A/01 uno.mp3"), "entera");
        put(&w.data.join("devices/abc-123.pending"), "A/01 uno.mp3\n");
        let (plan, out) = w.sync(Mode::Newest);
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert_eq!((plan.to_phone.len(), plan.to_pc.len()), (1, 0));
        assert_eq!(fs::read_to_string(w.phone_song("A/01 uno.mp3")).unwrap(), "entera y verdadera");
        // Terminada bien, ya no queda nada apuntado a medias.
        assert!(!w.data.join("devices/abc-123.pending").exists());
    }

    #[test]
    fn cancelling_keeps_the_previous_base() {
        let w = World::new("cancel");
        put(&w.pc_root.join("A/01 uno.mp3"), "uno");
        w.sync(Mode::PcToPhone);
        let base = fs::read_to_string(w.data.join("devices/abc-123.tsv")).unwrap();
        put(&w.pc_root.join("A/02 dos.mp3"), "dos");
        let mut dev = FolderDevice { root: w.phone.clone() };
        let st = read_phone(&mut dev).unwrap();
        let p = plan(&w.snapshot(), &st, Mode::Newest);
        let out = apply(&mut dev, &p, &mut |_| false);
        assert!(out.cancelled);
        assert_eq!(fs::read_to_string(w.data.join("devices/abc-123.tsv")).unwrap(), base);
        // Y al repetir se completa.
        let (_, out) = w.sync(Mode::Newest);
        assert!(out.errors.is_empty() && w.phone_song("A/02 dos.mp3").exists());
    }

    #[test]
    fn emptied_folders_are_removed() {
        let w = World::new("empty");
        put(&w.pc_root.join("A/Disco/01 uno.mp3"), "uno");
        put(&w.pc_root.join("B/02 dos.mp3"), "dos");
        w.sync(Mode::PcToPhone);
        fs::remove_dir_all(w.pc_root.join("A")).unwrap();
        w.sync(Mode::PcToPhone);
        assert!(!w.phone.join(PHONE_MUSIC).join("A").exists());
        assert!(w.phone_song("B/02 dos.mp3").exists());
    }

    #[test]
    fn retagged_song_travels_even_with_the_same_size() {
        let w = World::new("retag");
        let song = w.pc_root.join("A/01 uno.mp3");
        put(&song, "etiqueta-a");
        w.sync(Mode::PcToPhone);
        put(&song, "etiqueta-b");
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(100);
        fs::File::options().write(true).open(&song).unwrap().set_modified(later).unwrap();
        let (plan, _) = w.sync(Mode::Newest);
        assert_eq!(plan.to_phone.len(), 1);
        assert_eq!(fs::read_to_string(w.phone_song("A/01 uno.mp3")).unwrap(), "etiqueta-b");
    }

    #[test]
    fn time_zone_changes_are_not_changes() {
        let t = 1_797_811_200;
        assert!(same_time(t, t + 2));
        assert!(same_time(t, t + 3600));
        assert!(same_time(t + 5 * 3600 + 1800, t));
        assert!(same_time(t, t + 12 * 3600 - 1));
        assert!(!same_time(t, t + 70));
        assert!(!same_time(t, t + 40 * 3600));
    }

    #[test]
    fn no_app_on_phone() {
        let d = tmp("noapp");
        let mut dev = FolderDevice { root: d };
        assert_eq!(read_phone(&mut dev).err().as_deref(), Some("no-app"));
    }

    #[test]
    fn rel_paths() {
        let roots = vec![PathBuf::from("/m/Musica")];
        assert_eq!(rel_of(Path::new("/m/Musica/A/b.mp3"), &roots), "A/b.mp3");
        assert_eq!(rel_of(Path::new("/otro/Suelta/c.mp3"), &roots), "Suelta/c.mp3");
        assert_eq!(safe_component("a:b?"), "a_b_");
    }
}
