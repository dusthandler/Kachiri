//! Playlists (.m3u8), configuración y lectura de etiquetas en segundo plano.

use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;

pub const AUDIO_EXTS: &[&str] = &[
    "mp3", "flac", "wav", "ogg", "oga", "opus", "m4a", "aac", "mp4", "alac", "aif", "aiff", "wave",
];

pub fn is_audio(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| AUDIO_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

pub fn is_playlist_file(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_ascii_lowercase().as_str(), "m3u" | "m3u8"))
        .unwrap_or(false)
}

/// Archivos de audio de una ruta (si es carpeta, recursivo y ordenado como en el explorador).
pub fn collect_audio(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_dir() {
        let mut entries: Vec<PathBuf> = match fs::read_dir(path) {
            Ok(rd) => rd.filter_map(|e| e.ok().map(|e| e.path())).collect(),
            Err(_) => return,
        };
        entries.sort_by_key(|p| natural_key(p));
        // Primero los archivos de la carpeta, luego las subcarpetas.
        let (dirs, files): (Vec<_>, Vec<_>) = entries.into_iter().partition(|p| p.is_dir());
        out.extend(files.into_iter().filter(|p| is_audio(p)));
        for d in dirs {
            collect_audio(&d, out);
        }
    } else if is_audio(path) {
        out.push(path.to_path_buf());
    }
}

/// Fecha de modificación en segundos (0 si no se puede leer). Si cambia, se vuelven a leer las etiquetas.
pub fn file_mtime(p: &Path) -> u64 {
    fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Orden "natural": "2 canción" va antes que "10 canción".
fn natural_key(p: &Path) -> Vec<(u8, u64, String)> {
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    natural_str_key(&name)
}

pub fn natural_str_key(name: &str) -> Vec<(u8, u64, String)> {
    let mut key = Vec::new();
    let mut num = String::new();
    let mut txt = String::new();
    for c in name.chars() {
        if c.is_ascii_digit() {
            if !txt.is_empty() {
                key.push((1, 0, std::mem::take(&mut txt)));
            }
            num.push(c);
        } else {
            if !num.is_empty() {
                key.push((0, num.parse().unwrap_or(u64::MAX), String::new()));
                num.clear();
            }
            txt.push(c);
        }
    }
    if !num.is_empty() {
        key.push((0, num.parse().unwrap_or(u64::MAX), String::new()));
    }
    if !txt.is_empty() {
        key.push((1, 0, txt));
    }
    key
}

// ---------------------------------------------------------------- pistas y playlists

#[derive(Clone, Debug)]
pub struct Track {
    pub id: u64,
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub dur: Option<f64>,
    /// Ya tiene título/artista/álbum/duración leídos (de las etiquetas o de la caché).
    pub known: bool,
    pub missing: bool,
    /// Fecha de modificación del archivo cuando se leyeron sus etiquetas (0 = no se sabe).
    pub mtime: u64,
}

impl Track {
    pub fn new(id: u64, path: PathBuf) -> Self {
        let title = stem(&path);
        Self {
            id,
            path,
            title,
            artist: String::new(),
            album: String::new(),
            dur: None,
            known: false,
            missing: false,
            mtime: 0,
        }
    }
}

fn stem(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.to_string_lossy().into_owned())
}

pub struct Playlist {
    pub uid: u64,
    pub name: String,
    pub tracks: Vec<Track>,
    pub dirty: bool,
    /// Un .m3u antiguo que se convierte a .m3u8 al guardar (y entonces se borra).
    pub legacy: Option<PathBuf>,
}

impl Playlist {
    pub fn total_secs(&self) -> f64 {
        self.tracks.iter().filter_map(|t| t.dur).sum()
    }
    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.tracks.iter().position(|t| t.id == id)
    }
}

/// Dónde guarda Kachiri sus cosas.
///
/// - **Instalado** (lo normal): en las carpetas que cada sistema reserva a los datos del usuario.
///   En Windows todo va a `%APPDATA%\Kachiri`. En Linux se sigue la norma XDG: los ajustes en
///   `~/.config/kachiri`, las playlists y las puntuaciones en `~/.local/share/kachiri`, lo que se
///   puede volver a generar en `~/.cache/kachiri` y los registros en `~/.local/state/kachiri`.
/// - **Portable**: si junto al ejecutable hay una carpeta `data`, todo va ahí y no se toca nada
///   más del equipo (para llevarlo en un USB o probarlo sin instalar).
/// - **De la Microsoft Store**: en la carpeta que Windows reserva a cada aplicación de la tienda. Lo que
///   una de ellas escribe en `%APPDATA%` va a parar a una copia escondida, y «Abrir carpeta de
///   playlists» abriría la de verdad, sin nada dentro.
#[derive(Clone)]
pub struct Dirs {
    config: PathBuf,
    data: PathBuf,
    cache: PathBuf,
    state: PathBuf,
}

impl Dirs {
    pub fn find() -> Self {
        let portable = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|p| p.join("data")))
            .filter(|d| d.is_dir());
        let dirs = match portable {
            Some(d) => Self { config: d.clone(), data: d.clone(), cache: d.clone(), state: d },
            None => Self::per_user(),
        };
        for d in [&dirs.config, &dirs.cache, &dirs.state, &dirs.playlists()] {
            let _ = fs::create_dir_all(d);
        }
        dirs
    }

    #[cfg(windows)]
    fn per_user() -> Self {
        let base = |var: &str| std::env::var_os(var).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        let mut d = base("APPDATA").join(crate::app::NAME);
        if let Some(family) = store_family() {
            let own = base("LOCALAPPDATA").join("Packages").join(family).join("LocalState");
            inherit(&d, &own);
            d = own;
        }
        Self { config: d.clone(), data: d.clone(), cache: d.clone(), state: d }
    }

    #[cfg(not(windows))]
    fn per_user() -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        // La norma XDG pide ignorar las variables que no traen una ruta completa.
        let xdg = |var: &str, fallback: &str| {
            std::env::var_os(var)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(fallback))
                .join(crate::app::ID)
        };
        Self {
            config: xdg("XDG_CONFIG_HOME", ".config"),
            data: xdg("XDG_DATA_HOME", ".local/share"),
            cache: xdg("XDG_CACHE_HOME", ".cache"),
            state: xdg("XDG_STATE_HOME", ".local/state"),
        }
    }

    /// Ajustes: volumen, carpetas de la biblioteca, tamaño de la ventana…
    pub fn settings(&self) -> PathBuf {
        self.config.join("settings.cfg")
    }
    /// Una playlist por archivo (.m3u8).
    pub fn playlists(&self) -> PathBuf {
        self.data.join("playlists")
    }
    /// Las estrellas.
    pub fn ratings(&self) -> PathBuf {
        self.data.join("ratings.tsv")
    }
    /// Lo leído de las carpetas de música la última vez, para mostrarlo al instante al abrir.
    pub fn library_cache(&self) -> PathBuf {
        self.cache.join("library.m3u8")
    }
    /// Cómo quedó la última sincronización con cada móvil.
    pub fn devices(&self) -> PathBuf {
        self.data.join("devices")
    }
    pub fn audio_log(&self) -> PathBuf {
        self.state.join("audio.log")
    }
    /// Lo que distingue a esta instalación de otra (una portable en un USB, p. ej.).
    pub fn key(&self) -> &Path {
        &self.data
    }
}

/// El nombre con el que Windows conoce a Kachiri si viene de la Microsoft Store; si no, `None`.
#[cfg(windows)]
fn store_family() -> Option<String> {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFamilyName;
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    // SAFETY: el búfer y su tamaño son válidos.
    let r = unsafe { GetCurrentPackageFamilyName(&mut len, Some(windows::core::PWSTR(buf.as_mut_ptr()))) };
    (r == ERROR_SUCCESS && len > 1).then(|| String::from_utf16_lossy(&buf[..len as usize - 1]))
}

/// Quien pasa de otra versión de Kachiri a la de la Microsoft Store conserva sus playlists, estrellas y
/// ajustes: la primera vez se copian. Los de la otra versión se quedan donde están.
#[cfg(any(windows, test))]
fn inherit(from: &Path, to: &Path) {
    fn copy(from: &Path, to: &Path) -> io::Result<()> {
        fs::create_dir_all(to)?;
        for e in fs::read_dir(from)?.flatten() {
            let (a, b) = (e.path(), to.join(e.file_name()));
            if a.is_dir() {
                copy(&a, &b)?;
            } else {
                fs::copy(&a, &b)?;
            }
        }
        Ok(())
    }
    // Los ajustes se guardan siempre: si ya los hay, no es la primera vez.
    if from.join("settings.cfg").is_file() && !to.join("settings.cfg").exists() && copy(from, to).is_err() {
        // A medias no: la próxima vez se vuelve a intentar.
        let _ = fs::remove_file(to.join("settings.cfg"));
    }
}

pub fn sanitize_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { ' ' } else { c })
        .collect();
    cleaned.trim().trim_end_matches('.').trim().chars().take(80).collect()
}

fn decode_text(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        // .m3u antiguos de Windows: Latin-1 / Windows-1252.
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

/// Lee una lista .m3u/.m3u8. Devuelve las canciones y si el archivo está en el formato actual
/// de Kachiri (si no lo está, conviene volver a guardarlo).
///
/// En el formato de Kachiri cada canción ya leída lleva su título y su artista en líneas propias
/// (#KACHIRI-TITLE / #KACHIRI-ARTIST): no hay que deducirlos de "Artista - Título", que es ambiguo
/// (el título puede llevar guiones, y el archivo puede llamarse justo "Artista - Título").
/// La línea #EXTINF se sigue escribiendo, pero es para otros reproductores.
/// En listas de otros programas o de versiones anteriores sí se deduce lo que se puede, y las
/// canciones quedan marcadas para leer sus etiquetas de verdad.
pub fn parse_m3u(bytes: &[u8], base: &Path, next_id: &mut u64) -> (Vec<Track>, bool) {
    let text = decode_text(bytes);
    let mut out = Vec::new();
    let mut pending: Option<(Option<f64>, String)> = None;
    let mut pending_album: Option<String> = None;
    let mut pending_title: Option<String> = None;
    let mut pending_artist: Option<String> = None;
    let mut pending_mtime: u64 = 0;
    let mut current = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix(TAG) {
            if let Some(v) = rest.strip_prefix(':') {
                current = v.trim() == FORMAT;
                continue;
            }
            if let Some(v) = rest.strip_prefix("-TITLE:") {
                pending_title = Some(v.trim().to_string());
                continue;
            }
            if let Some(v) = rest.strip_prefix("-ARTIST:") {
                pending_artist = Some(v.trim().to_string());
                continue;
            }
        }
        if let Some(rest) = line.strip_prefix("#EXTMT:") {
            pending_mtime = rest.trim().parse().unwrap_or(0);
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXTALB:") {
            pending_album = Some(rest.trim().to_string());
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let (dur, title) = match rest.split_once(',') {
                Some((d, t)) => (d.trim().parse::<f64>().ok().filter(|d| *d > 0.0), t.trim().to_string()),
                None => (None, String::new()),
            };
            pending = Some((dur, title));
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let mut path = PathBuf::from(line);
        if let Some(rest) = line.strip_prefix("file://") {
            path = PathBuf::from(percent_decode(rest.trim_start_matches('/').to_string(), rest.starts_with('/')));
        }
        if path.is_relative() {
            path = base.join(path);
        }
        *next_id += 1;
        let mut t = Track::new(*next_id, path);
        let info = pending.take();
        let own_title = pending_title.take();
        let own_artist = pending_artist.take();
        if current {
            if let Some((dur, text)) = info {
                t.dur = dur;
                if !text.is_empty() {
                    t.title = text;
                }
            }
            // Con título propio, la canción ya se leyó: se usa tal cual, sin deducir nada.
            if let Some(title) = own_title {
                if !title.is_empty() {
                    t.title = title;
                }
                t.artist = own_artist.unwrap_or_default();
                t.known = true;
            }
        } else if let Some((dur, text)) = info {
            if !text.is_empty() {
                // Lista de otro programa: "Artista - Título" es lo habitual, salvo que el texto
                // sea el propio nombre del archivo (canción sin etiquetas).
                let is_stem = text == t.title;
                match text.split_once(" - ").filter(|_| !is_stem) {
                    Some((a, ti)) if !a.trim().is_empty() && !ti.trim().is_empty() => {
                        t.artist = a.trim().to_string();
                        t.title = ti.trim().to_string();
                    }
                    _ => t.title = text,
                }
                t.dur = dur;
            }
        }
        if let Some(a) = pending_album.take() {
            t.album = a;
        }
        t.mtime = std::mem::take(&mut pending_mtime);
        out.push(t);
    }
    (out, current)
}

fn percent_decode(s: String, keep_root: bool) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hi = (b[i + 1] as char).to_digit(16);
            let lo = (b[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    let decoded = String::from_utf8_lossy(&out).into_owned();
    if cfg!(windows) || !keep_root { decoded } else { format!("/{decoded}") }
}

pub fn load_all(dir: &Path, next_id: &mut u64) -> Vec<Playlist> {
    let mut lists = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_file() || !is_playlist_file(&p) {
                continue;
            }
            let name = stem(&p);
            let is_m3u8 = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("m3u8"));
            if !is_m3u8 && playlist_path(dir, &name).exists() {
                continue; // ya hay una versión .m3u8 con el mismo nombre
            }
            let Ok(bytes) = fs::read(&p) else { continue };
            *next_id += 1;
            let uid = *next_id;
            let (tracks, current) = parse_m3u(&bytes, dir, next_id);
            let legacy = if is_m3u8 { None } else { Some(p.clone()) };
            // Las que no están en el formato actual se vuelven a guardar en él.
            lists.push(Playlist { uid, name, tracks, dirty: legacy.is_some() || !current, legacy });
        }
    }
    lists.sort_by_key(|p| p.name.to_lowercase());
    lists
}

pub fn playlist_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.m3u8"))
}

pub fn save_playlist(dir: &Path, pl: &Playlist) -> io::Result<()> {
    save_tracks(&playlist_path(dir, &pl.name), &pl.tracks)
}

/// Prefijo y versión del formato propio (ver `parse_m3u`). Un archivo sin la marca, o con otra
/// versión, se trata como una lista de otro programa: se lee, se repasan sus etiquetas y se
/// guarda de nuevo.
const TAG: &str = crate::app::M3U_TAG;
const FORMAT: &str = "1";

pub fn save_tracks(path: &Path, tracks: &[Track]) -> io::Result<()> {
    write_atomic(path, format_tracks(tracks).as_bytes())
}

/// Texto de una playlist en el formato de Kachiri.
pub fn format_tracks(tracks: &[Track]) -> String {
    let clean = |s: &str| s.replace(['\n', '\r'], " ");
    let mut s = format!("#EXTM3U\n{TAG}:{FORMAT}\n");
    for t in tracks {
        if t.mtime != 0 {
            s.push_str(&format!("#EXTMT:{}\n", t.mtime));
        }
        if !t.album.is_empty() {
            s.push_str(&format!("#EXTALB:{}\n", clean(&t.album)));
        }
        if t.known {
            // Título y artista por separado, tal cual: es lo que Kachiri lee al abrir.
            s.push_str(&format!("{TAG}-TITLE:{}\n", clean(&t.title)));
            if !t.artist.is_empty() {
                s.push_str(&format!("{TAG}-ARTIST:{}\n", clean(&t.artist)));
            }
        }
        if t.known || !t.artist.is_empty() || t.dur.is_some() {
            // Línea estándar, para que otros reproductores muestren "Artista - Título".
            let info = if t.artist.is_empty() {
                t.title.clone()
            } else {
                format!("{} - {}", t.artist, t.title)
            };
            let d = t.dur.map(|d| d.round() as i64).unwrap_or(-1);
            s.push_str(&format!("#EXTINF:{d},{}\n", clean(&info)));
        }
        s.push_str(&t.path.to_string_lossy());
        s.push('\n');
    }
    s
}

/// Minúsculas y sin tildes, para buscar ("cancion" encuentra "Canción").
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LibSort {
    Folder,
    Title,
    Artist,
    Album,
    Duration,
    Rating,
}

/// Filtro por estrellas de "Toda la música".
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum StarFilter {
    #[default]
    Any,
    Unrated,
    Exactly(u8),
    AtLeast(u8),
}

impl StarFilter {
    fn encode(self) -> String {
        match self {
            StarFilter::Any => "any".into(),
            StarFilter::Unrated => "none".into(),
            StarFilter::Exactly(n) => format!("eq{n}"),
            StarFilter::AtLeast(n) => format!("ge{n}"),
        }
    }
    fn decode(s: &str) -> Self {
        let n = |t: &str| t.parse::<u8>().ok().filter(|n| (1..=5).contains(n));
        match s {
            "none" => StarFilter::Unrated,
            _ if s.starts_with("eq") => n(&s[2..]).map(StarFilter::Exactly).unwrap_or_default(),
            _ if s.starts_with("ge") => n(&s[2..]).map(StarFilter::AtLeast).unwrap_or_default(),
            _ => StarFilter::Any,
        }
    }
    pub fn accepts(self, stars: u8) -> bool {
        match self {
            StarFilter::Any => true,
            StarFilter::Unrated => stars == 0,
            StarFilter::Exactly(n) => stars == n,
            StarFilter::AtLeast(n) => stars >= n,
        }
    }
}

/// Puntuaciones de 0 a 5 estrellas, guardadas en "ratings.tsv".
///
/// Van por ruta de archivo, pero se apunta también artista, título y duración: si una canción
/// cambia de nombre o de carpeta (o la biblioteca pasa a otro disco o a Linux), la puntuación
/// se reconoce y pasa sola al archivo nuevo.
///
/// Cada puntuación lleva la fecha en que se puso. Quitar las estrellas no borra la línea: la deja
/// con 0 y su fecha, para que al sincronizar con el móvil se sepa qué cambio es el más reciente.
/// El mismo formato lo usa Kachiri para Android (ver android/…/Formats.kt).
pub struct Ratings {
    map: std::collections::HashMap<PathBuf, Rated>,
    file: PathBuf,
    /// Cambia cada vez que cambia alguna puntuación (para refrescar filtros).
    pub rev: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rated {
    pub stars: u8,
    /// Milisegundos desde 1970 (0 = no se sabe: puntuaciones de Kachiri 1.0).
    pub changed: u64,
    pub artist: String,
    pub title: String,
    pub dur: Option<f64>,
}

pub const RATINGS_HEADER: &str = "# Kachiri ratings 2: stars, changed (unix ms), duration (s), artist, title, file";

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Lee un ratings.tsv (formato 2, o el 1 de Kachiri 1.0, sin fechas). Devuelve (archivo, puntuación).
pub fn parse_ratings(text: &str) -> Vec<(String, Rated)> {
    let mut out = Vec::new();
    let mut v2 = false;
    for line in text.lines() {
        if line.starts_with('#') {
            if line.starts_with("# Kachiri ratings 2") {
                v2 = true;
            }
            continue;
        }
        if v2 {
            let f: Vec<&str> = line.splitn(6, '\t').collect();
            if f.len() < 6 {
                continue;
            }
            let Ok(stars) = f[0].parse::<u8>() else { continue };
            if stars > 5 {
                continue;
            }
            let r = Rated {
                stars,
                changed: f[1].parse().unwrap_or(0),
                dur: f[2].parse().ok(),
                artist: f[3].to_string(),
                title: f[4].to_string(),
            };
            out.push((f[5].to_string(), r));
        } else {
            let f: Vec<&str> = line.splitn(5, '\t').collect();
            if f.len() < 5 {
                continue;
            }
            let Ok(stars) = f[0].parse::<u8>() else { continue };
            if !(1..=5).contains(&stars) {
                continue;
            }
            let r = Rated { stars, changed: 0, dur: f[1].parse().ok(), artist: f[2].to_string(), title: f[3].to_string() };
            out.push((f[4].to_string(), r));
        }
    }
    out
}

pub fn format_ratings<'a>(rows: impl Iterator<Item = (&'a str, &'a Rated)>) -> String {
    let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    let mut rows: Vec<(&str, &Rated)> = rows.collect();
    rows.sort_by(|a, b| a.0.cmp(b.0));
    let mut s = format!("{RATINGS_HEADER}\n");
    for (k, r) in rows {
        s.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\n",
            r.stars,
            r.changed,
            r.dur.map(|d| format!("{d:.1}")).unwrap_or_default(),
            clean(&r.artist),
            clean(&r.title),
            clean(k)
        ));
    }
    s
}

impl Ratings {
    pub fn load(file: PathBuf) -> Self {
        let mut map = std::collections::HashMap::new();
        if let Ok(text) = fs::read_to_string(&file) {
            for (k, r) in parse_ratings(&text) {
                map.insert(PathBuf::from(k), r);
            }
        }
        Ratings { map, file, rev: 0 }
    }

    /// Vuelve a leer el archivo (después de sincronizar con el móvil).
    pub fn reload(&mut self) {
        let rev = self.rev + 1;
        *self = Self::load(std::mem::take(&mut self.file));
        self.rev = rev;
    }

    /// Sustituye todas las puntuaciones (al sincronizar con el móvil).
    pub fn replace_all(&mut self, rows: Vec<(PathBuf, Rated)>) {
        self.map = rows.into_iter().collect();
        self.rev += 1;
    }

    /// Todas las puntuaciones, incluidas las quitadas (0 estrellas), con su fecha.
    pub fn entries(&self) -> impl Iterator<Item = (&PathBuf, &Rated)> {
        self.map.iter()
    }

    pub fn get(&self, p: &Path) -> u8 {
        self.map.get(p).map(|r| r.stars).unwrap_or(0)
    }

    /// Pone `stars` (0 = quitar) a una canción. No guarda: llama a `save` después.
    pub fn set(&mut self, t: &Track, stars: u8) {
        if self.get(&t.path) == stars.min(5) {
            return;
        }
        if stars == 0 && !self.map.contains_key(&t.path) {
            return;
        }
        // Quitar las estrellas deja la línea con 0 (y su fecha), para la sincronización.
        self.map.insert(
            t.path.clone(),
            Rated { stars: stars.min(5), changed: now_ms(), artist: t.artist.clone(), title: t.title.clone(), dur: t.dur },
        );
        self.rev += 1;
    }

    pub fn save(&self) -> io::Result<()> {
        let rows: Vec<(String, &Rated)> = self.map.iter().map(|(p, r)| (p.to_string_lossy().into_owned(), r)).collect();
        let s = format_ratings(rows.iter().map(|(k, r)| (k.as_str(), *r)));
        write_atomic(&self.file, s.as_bytes())
    }

    /// Pone al día el artista, el título y la duración apuntados junto a cada puntuación (son los
    /// que permiten reconocer la canción si su archivo cambia de sitio). Las estrellas no se tocan.
    /// Devuelve true si cambió algo.
    pub fn sync(&mut self, tracks: &[Track]) -> bool {
        let mut changed = false;
        for t in tracks.iter().filter(|t| t.known) {
            let Some(r) = self.map.get_mut(&t.path) else { continue };
            let dur_differs = match (r.dur, t.dur) {
                (Some(a), Some(b)) => (a - b).abs() > 0.06,
                (None, Some(_)) => true,
                _ => false,
            };
            if r.artist != t.artist || r.title != t.title || dur_differs {
                r.artist = t.artist.clone();
                r.title = t.title.clone();
                r.dur = t.dur.or(r.dur);
                changed = true;
            }
        }
        changed
    }

    /// Puntuaciones de archivos que ya no existen: si en la biblioteca hay una canción sin puntuar
    /// con el mismo artista y título (y duración parecida), se la queda. Devuelve cuántas pasaron.
    pub fn adopt(&mut self, tracks: &[Track]) -> usize {
        let have: std::collections::HashSet<&Path> = tracks.iter().map(|t| t.path.as_path()).collect();
        let orphans: Vec<PathBuf> =
            self.map.keys().filter(|p| !have.contains(p.as_path()) && !p.exists()).cloned().collect();
        if orphans.is_empty() {
            return 0;
        }
        let key = |a: &str, t: &str| (fold(a), fold(t));
        let mut by_key: std::collections::HashMap<(String, String), Vec<PathBuf>> = std::collections::HashMap::new();
        for p in orphans {
            let r = &self.map[&p];
            by_key.entry(key(&r.artist, &r.title)).or_default().push(p);
        }
        let mut moved = 0;
        for t in tracks {
            if !t.known || t.title.is_empty() || self.map.contains_key(&t.path) {
                continue;
            }
            let Some(list) = by_key.get_mut(&key(&t.artist, &t.title)) else { continue };
            let pick = list.iter().position(|p| match (self.map[p].dur, t.dur) {
                (Some(a), Some(b)) => (a - b).abs() < 3.0,
                _ => true,
            });
            if let Some(i) = pick {
                let old = list.remove(i);
                if let Some(mut r) = self.map.remove(&old) {
                    r.dur = t.dur.or(r.dur);
                    self.map.insert(t.path.clone(), r);
                    moved += 1;
                }
            }
        }
        if moved > 0 {
            self.rev += 1;
        }
        moved
    }
}

/// Qué mira una etiqueta de filtro: cualquier campo (lo escrito en el buscador), o exactamente un artista o un álbum.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TagField {
    Any,
    Artist,
    Album,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FilterTag {
    pub field: TagField,
    pub text: String,
}

impl FilterTag {
    fn encode(&self) -> String {
        let f = match self.field {
            TagField::Any => "any",
            TagField::Artist => "artist",
            TagField::Album => "album",
        };
        format!("{f}:{}", self.text)
    }
    fn decode(s: &str) -> Option<Self> {
        let (f, text) = s.split_once(':')?;
        let field = match f {
            "artist" => TagField::Artist,
            "album" => TagField::Album,
            _ => TagField::Any,
        };
        let text = text.trim().to_string();
        (!text.is_empty()).then_some(Self { field, text })
    }
}

pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, data)?;
    fs::rename(&tmp, path)
}

// ---------------------------------------------------------------- configuración

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Repeat {
    Off,
    All,
    One,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub volume: f32,
    pub muted: bool,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub view: String,
    pub last_playlist: String,
    pub last_track: String,
    pub last_pos: f64,
    pub width: f32,
    pub height: f32,
    pub sidebar: f32,
    /// La ventana estaba maximizada al cerrar.
    pub maximized: bool,
    /// Idioma: "es", "en" o vacío (el del sistema).
    pub lang: String,
    pub lib_folders: Vec<PathBuf>,
    /// Canciones de esas carpetas que has quitado de "Toda la música" (el archivo sigue en su sitio).
    pub lib_hidden: Vec<PathBuf>,
    pub lib_sort: LibSort,
    pub lib_desc: bool,
    pub lib_tags: Vec<FilterTag>,
    pub lib_stars: StarFilter,
    /// Listas con el LED encendido (por nombre; la biblioteca con su clave).
    pub mix: Vec<String>,
    /// Último modo elegido al sincronizar con el móvil.
    pub sync_mode: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            volume: 0.8,
            muted: false,
            shuffle: false,
            repeat: Repeat::All,
            view: String::new(),
            last_playlist: String::new(),
            last_track: String::new(),
            last_pos: 0.0,
            width: 940.0,
            height: 580.0,
            sidebar: 210.0,
            maximized: false,
            lang: String::new(),
            lib_folders: Vec::new(),
            lib_hidden: Vec::new(),
            lib_sort: LibSort::Artist,
            lib_desc: false,
            lib_stars: StarFilter::Any,
            lib_tags: Vec::new(),
            mix: Vec::new(),
            sync_mode: String::new(),
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Self {
        let mut c = Config::default();
        let Ok(text) = fs::read_to_string(path) else { return c };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            match k.trim() {
                "volume" => c.volume = v.parse().unwrap_or(c.volume),
                "muted" => c.muted = v == "1",
                "shuffle" => c.shuffle = v == "1",
                "repeat" => {
                    c.repeat = match v {
                        "off" => Repeat::Off,
                        "one" => Repeat::One,
                        _ => Repeat::All,
                    }
                }
                "view" => c.view = v.to_string(),
                "last_playlist" => c.last_playlist = v.to_string(),
                "last_track" => c.last_track = v.to_string(),
                "last_pos" => c.last_pos = v.parse().unwrap_or(0.0),
                "width" => c.width = v.parse().unwrap_or(c.width),
                "height" => c.height = v.parse().unwrap_or(c.height),
                "sidebar" => c.sidebar = v.parse().unwrap_or(c.sidebar),
                "maximized" => c.maximized = v == "1",
                "lang" => c.lang = v.to_string(),
                "library" if !v.is_empty() => c.lib_folders.push(PathBuf::from(v)),
                "hidden" if !v.is_empty() => c.lib_hidden.push(PathBuf::from(v)),
                "lib_sort" => {
                    c.lib_sort = match v {
                        "folder" => LibSort::Folder,
                        "title" => LibSort::Title,
                        "album" => LibSort::Album,
                        "duration" => LibSort::Duration,
                        "rating" => LibSort::Rating,
                        _ => LibSort::Artist,
                    }
                }
                "lib_desc" => c.lib_desc = v == "1",
                "lib_stars" => c.lib_stars = StarFilter::decode(v),
                "lib_tag" => c.lib_tags.extend(FilterTag::decode(v)),
                "sync_mode" => c.sync_mode = v.to_string(),
                "mix" if !v.is_empty() => c.mix.push(v.to_string()),
                _ => {}
            }
        }
        c.volume = c.volume.clamp(0.0, 1.0);
        c.width = c.width.clamp(480.0, 4000.0);
        c.height = c.height.clamp(300.0, 3000.0);
        c.sidebar = c.sidebar.clamp(150.0, 400.0);
        c
    }

    pub fn save(&self, path: &Path) {
        let repeat = match self.repeat {
            Repeat::Off => "off",
            Repeat::All => "all",
            Repeat::One => "one",
        };
        let s = format!(
            "volume={:.3}\nmuted={}\nshuffle={}\nrepeat={repeat}\nview={}\nlast_playlist={}\nlast_track={}\nlast_pos={:.1}\nwidth={:.0}\nheight={:.0}\nsidebar={:.0}\n",
            self.volume,
            self.muted as u8,
            self.shuffle as u8,
            self.view,
            self.last_playlist,
            self.last_track,
            self.last_pos,
            self.width,
            self.height,
            self.sidebar,
        );
        let mut s = s;
        s.push_str(&format!("maximized={}\n", self.maximized as u8));
        if !self.lang.is_empty() {
            s.push_str(&format!("lang={}\n", self.lang));
        }
        let sort = match self.lib_sort {
            LibSort::Folder => "folder",
            LibSort::Title => "title",
            LibSort::Artist => "artist",
            LibSort::Album => "album",
            LibSort::Duration => "duration",
            LibSort::Rating => "rating",
        };
        s.push_str(&format!("lib_sort={sort}\nlib_desc={}\n", self.lib_desc as u8));
        s.push_str(&format!("lib_stars={}\n", self.lib_stars.encode()));
        for f in &self.lib_folders {
            s.push_str(&format!("library={}\n", f.to_string_lossy()));
        }
        for f in &self.lib_hidden {
            s.push_str(&format!("hidden={}\n", f.to_string_lossy()));
        }
        for t in &self.lib_tags {
            s.push_str(&format!("lib_tag={}\n", t.encode().replace('\n', " ")));
        }
        for m in &self.mix {
            s.push_str(&format!("mix={m}\n"));
        }
        if !self.sync_mode.is_empty() {
            s.push_str(&format!("sync_mode={}\n", self.sync_mode));
        }
        let _ = write_atomic(path, s.as_bytes());
    }
}

// ---------------------------------------------------------------- lectura de etiquetas

#[derive(Default, Debug, Clone)]
pub struct Meta {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub dur: Option<f64>,
}

pub struct ScanResult {
    pub id: u64,
    pub exists: bool,
    pub meta: Option<Meta>,
}

/// Trabajo: (id, ruta, ¿leer etiquetas?). Si no, solo se comprueba que el archivo existe.
pub type ScanJob = (u64, PathBuf, bool);

pub struct Scanner {
    tx: mpsc::Sender<Vec<ScanJob>>,
    pub rx: mpsc::Receiver<Vec<ScanResult>>,
}

impl Scanner {
    pub fn spawn(ctx: eframe::egui::Context) -> Self {
        let (tx, jobs) = mpsc::channel::<Vec<ScanJob>>();
        let (res_tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("etiquetas".into())
            .spawn(move || {
                while let Ok(batch) = jobs.recv() {
                    let mut out = Vec::new();
                    for (id, path, want_meta) in batch {
                        let exists = path.is_file();
                        let meta = if exists && want_meta { Some(read_meta(&path).unwrap_or_default()) } else { None };
                        out.push(ScanResult { id, exists, meta });
                        if out.len() >= 40 {
                            let _ = res_tx.send(std::mem::take(&mut out));
                            ctx.request_repaint();
                        }
                    }
                    if !out.is_empty() {
                        let _ = res_tx.send(out);
                        ctx.request_repaint();
                    }
                }
            })
            .expect("no se pudo crear el hilo de etiquetas");
        Self { tx, rx }
    }

    pub fn scan(&self, jobs: Vec<ScanJob>) {
        if !jobs.is_empty() {
            let _ = self.tx.send(jobs);
        }
    }
}

fn clean_tag(s: String) -> Option<String> {
    // Los NUL del final son relleno (frecuente en WAV); los de en medio separan varios valores.
    let s = s.trim_end_matches('\0');
    let s = unswap_utf16(s).unwrap_or_else(|| s.to_string());
    let s = s.replace('\0', ", ");
    let s = s.trim().trim_end_matches(',').trim();
    if s.is_empty() { None } else { Some(s.to_string()) }
}

/// Texto UTF-16 leído con los bytes al revés ("System" sale como "匀礀猀琀攀洀"):
/// todos los caracteres tienen el byte bajo a cero, así que se puede deshacer.
fn unswap_utf16(s: &str) -> Option<String> {
    let n = s.chars().count();
    let swapped = n >= 2
        && s.chars().all(|c| {
            let u = c as u32;
            u > 0xFF && u <= 0xFFFF && u & 0xFF == 0
        });
    swapped.then(|| s.chars().map(|c| char::from_u32(c as u32 >> 8).unwrap_or('?')).collect())
}

/// Etiquetas ID3 leídas a mano. Symphonia falla con algunas que Windows y otros
/// reproductores leen bien (UTF-16 big-endian, ciertos marcos de iTunes/WMP, solo ID3v1).
#[derive(Default)]
struct Id3 {
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    album_artist: Option<String>,
}

impl Id3 {
    fn complete(&self) -> bool {
        self.title.is_some() && self.artist.is_some() && self.album.is_some()
    }
}

fn syncsafe(b: &[u8]) -> usize {
    ((b[0] as usize & 0x7f) << 21) | ((b[1] as usize & 0x7f) << 14) | ((b[2] as usize & 0x7f) << 7) | (b[3] as usize & 0x7f)
}

fn id3_unsync(d: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(d.len());
    let mut i = 0;
    while i < d.len() {
        out.push(d[i]);
        i += if d[i] == 0xFF && d.get(i + 1) == Some(&0) { 2 } else { 1 };
    }
    out
}

fn id3_text(enc: u8, b: &[u8]) -> String {
    match enc {
        1 | 2 => {
            let mut be = enc == 2;
            let mut b = b;
            if b.len() >= 2 {
                if b[0] == 0xFF && b[1] == 0xFE {
                    be = false;
                    b = &b[2..];
                } else if b[0] == 0xFE && b[1] == 0xFF {
                    be = true;
                    b = &b[2..];
                }
            }
            let units: Vec<u16> = b
                .chunks_exact(2)
                .map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) })
                .collect();
            String::from_utf16_lossy(&units).replace(['\u{feff}', '\u{fffe}'], "")
        }
        3 => String::from_utf8_lossy(b).into_owned(),
        // ISO-8859-1 en teoría; en la práctica suele ser Windows-1252.
        _ => b.iter().map(|&c| cp1252(c)).collect(),
    }
}

fn cp1252(c: u8) -> char {
    const HI: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
        '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    if (0x80..0xA0).contains(&c) { HI[(c - 0x80) as usize] } else { c as char }
}

/// Recorre los marcos de un ID3v2. `plain_sizes`: tamaños sin "syncsafe" (fallo típico de iTunes en v2.4).
fn id3v2_frames(ver: u8, flags: u8, tag: &[u8], plain_sizes: bool, out: &mut Id3) {
    let mut i = 0usize;
    if flags & 0x40 != 0 && ver >= 3 {
        if tag.len() < 4 {
            return;
        }
        i = if ver == 4 { syncsafe(&tag[..4]) } else { 4 + u32::from_be_bytes([tag[0], tag[1], tag[2], tag[3]]) as usize };
    }
    let (idlen, hdr) = if ver == 2 { (3, 6) } else { (4, 10) };
    while i + hdr <= tag.len() {
        let ok = |c: &u8| c.is_ascii_uppercase() || c.is_ascii_digit();
        let mut id = &tag[i..i + idlen];
        // Algunos programas pasan un v2.2 a v2.3 dejando los nombres de 3 letras ("TT2\0").
        if idlen == 4 && id[3] == 0 && id[..3].iter().all(ok) {
            id = &id[..3];
        }
        if !id.iter().all(ok) {
            break; // relleno o basura
        }
        let sz = match ver {
            2 => (tag[i + 3] as usize) << 16 | (tag[i + 4] as usize) << 8 | tag[i + 5] as usize,
            3 => u32::from_be_bytes([tag[i + 4], tag[i + 5], tag[i + 6], tag[i + 7]]) as usize,
            _ if plain_sizes => u32::from_be_bytes([tag[i + 4], tag[i + 5], tag[i + 6], tag[i + 7]]) as usize,
            _ => syncsafe(&tag[i + 4..i + 8]),
        };
        let fmt = if ver >= 3 { tag[i + 9] } else { 0 };
        let start = i + hdr;
        let end = match start.checked_add(sz) {
            Some(e) if e <= tag.len() => e,
            _ => break,
        };
        let slot = match id {
            b"TIT2" | b"TT2" => Some(&mut out.title),
            b"TPE1" | b"TP1" => Some(&mut out.artist),
            b"TALB" | b"TAL" => Some(&mut out.album),
            b"TPE2" | b"TP2" => Some(&mut out.album_artist),
            _ => None,
        };
        // Marcos comprimidos o cifrados: no se leen.
        let packed = match ver {
            3 => fmt & 0xC0 != 0,
            4 => fmt & 0x0C != 0,
            _ => false,
        };
        if let (Some(slot), false) = (slot, packed) {
            let mut d: Vec<u8> = tag[start..end].to_vec();
            if ver == 4 {
                if fmt & 0x40 != 0 && !d.is_empty() {
                    d.remove(0); // identificador de grupo
                }
                if fmt & 0x01 != 0 && d.len() >= 4 {
                    d.drain(..4); // longitud de datos
                }
                if fmt & 0x02 != 0 {
                    d = id3_unsync(&d);
                }
            } else if ver == 3 && fmt & 0x20 != 0 && !d.is_empty() {
                d.remove(0);
            }
            if slot.is_none() && !d.is_empty() {
                *slot = clean_tag(id3_text(d[0], &d[1..]));
            }
        }
        i = end;
    }
}

fn read_id3(path: &Path) -> Id3 {
    let mut out = Id3::default();
    let Ok(mut f) = fs::File::open(path) else { return out };
    let mut h = [0u8; 10];
    if f.read_exact(&mut h).is_ok() && &h[..3] == b"ID3" && (2..=4).contains(&h[3]) {
        let (ver, flags) = (h[3], h[5]);
        let size = syncsafe(&h[6..10]).min(32 << 20);
        let mut tag = vec![0u8; size];
        if f.read_exact(&mut tag).is_ok() {
            if flags & 0x80 != 0 && ver < 4 {
                tag = id3_unsync(&tag);
            }
            id3v2_frames(ver, flags, &tag, false, &mut out);
            if ver == 4 && out.title.is_none() && out.artist.is_none() && out.album.is_none() {
                id3v2_frames(ver, flags, &tag, true, &mut out);
            }
        }
    }
    if !out.complete() {
        // ID3v1: los últimos 128 bytes.
        let mut v1 = [0u8; 128];
        if f.seek(SeekFrom::End(-128)).is_ok() && f.read_exact(&mut v1).is_ok() && &v1[..3] == b"TAG" {
            let field = |r: std::ops::Range<usize>| {
                let b = &v1[r];
                let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
                clean_tag(b[..end].iter().map(|&c| cp1252(c)).collect())
            };
            out.title = out.title.take().or_else(|| field(3..33));
            out.artist = out.artist.take().or_else(|| field(33..63));
            out.album = out.album.take().or_else(|| field(63..93));
        }
    }
    out
}

pub fn read_meta(path: &Path) -> Option<Meta> {
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::{MetadataOptions, MetadataRevision, StandardTagKey};
    use symphonia::core::probe::Hint;

    fn apply(meta: &mut Meta, album_artist: &mut Option<String>, rev: &MetadataRevision) {
        for tag in rev.tags() {
            match tag.std_key {
                Some(StandardTagKey::TrackTitle) if meta.title.is_none() => meta.title = clean_tag(tag.value.to_string()),
                Some(StandardTagKey::Artist) if meta.artist.is_none() => meta.artist = clean_tag(tag.value.to_string()),
                Some(StandardTagKey::AlbumArtist) if album_artist.is_none() => *album_artist = clean_tag(tag.value.to_string()),
                Some(StandardTagKey::Album) if meta.album.is_none() => meta.album = clean_tag(tag.value.to_string()),
                _ => {}
            }
        }
    }

    let is_mp3 = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("mp3"));
    let mut meta = Meta::default();
    let mut album_artist = None;
    if is_mp3 {
        let id3 = read_id3(path);
        meta.title = id3.title;
        meta.artist = id3.artist;
        meta.album = id3.album;
        album_artist = id3.album_artist;
    }

    let file = fs::File::open(path).ok()?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let opts = MetadataOptions { limit_visual_bytes: symphonia::core::meta::Limit::Maximum(0), ..Default::default() };
    let mut probed = match symphonia::default::get_probe().format(&hint, mss, &FormatOptions::default(), &opts) {
        Ok(p) => p,
        Err(_) if meta.title.is_some() || meta.artist.is_some() => {
            if meta.artist.is_none() {
                meta.artist = album_artist;
            }
            meta.dur = mp3_estimate(path);
            return Some(meta);
        }
        // Un .aac suelto, en una versión sin decodificador de AAC: Windows dice cuánto dura.
        #[cfg(all(windows, not(feature = "aac")))]
        Err(_) if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("aac")) => {
            meta.dur = Some(crate::mf::WindowsSource::duration(path)?);
            return Some(meta);
        }
        Err(_) => return None,
    };
    if let Some(m) = probed.metadata.get() {
        if let Some(rev) = m.current() {
            apply(&mut meta, &mut album_artist, rev);
        }
    }
    if let Some(rev) = probed.format.metadata().current() {
        apply(&mut meta, &mut album_artist, rev);
    }
    if meta.artist.is_none() {
        meta.artist = album_artist;
    }
    if let Some(track) = probed.format.default_track() {
        let p = &track.codec_params;
        meta.dur = match (p.n_frames, p.time_base, p.sample_rate) {
            (Some(n), Some(tb), _) => {
                let t = tb.calc_time(n);
                Some(t.seconds as f64 + t.frac)
            }
            (Some(n), None, Some(sr)) if sr > 0 => Some(n as f64 / sr as f64),
            _ => None,
        };
    }
    if meta.dur.is_none() {
        meta.dur = mp3_estimate(path);
    }
    Some(meta)
}

/// MP3 sin cabecera Xing/Info: duración aproximada a partir del bitrate del primer frame.
fn mp3_estimate(path: &Path) -> Option<f64> {
    if !path.extension()?.to_str()?.eq_ignore_ascii_case("mp3") {
        return None;
    }
    let mut f = fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut buf = vec![0u8; 64 * 1024];
    let n = f.read(&mut buf).ok()?;
    let buf = &buf[..n];
    let mut start = 0usize;
    if buf.len() > 10 && &buf[..3] == b"ID3" {
        let sz = ((buf[6] as usize & 0x7f) << 21)
            | ((buf[7] as usize & 0x7f) << 14)
            | ((buf[8] as usize & 0x7f) << 7)
            | (buf[9] as usize & 0x7f);
        start = 10 + sz + if buf[5] & 0x10 != 0 { 10 } else { 0 };
    }
    const V1: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
    const V2: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let mut i = start.min(buf.len());
    while i + 4 <= buf.len() {
        if buf[i] == 0xFF && buf[i + 1] & 0xE0 == 0xE0 {
            let ver = (buf[i + 1] >> 3) & 3;
            let layer = (buf[i + 1] >> 1) & 3;
            let bri = (buf[i + 2] >> 4) as usize;
            let sri = (buf[i + 2] >> 2) & 3;
            if layer == 1 && ver != 1 && (1..15).contains(&bri) && sri != 3 {
                let kbps = if ver == 3 { V1[bri] } else { V2[bri] };
                let audio_bytes = len.saturating_sub(start as u64);
                return Some(audio_bytes as f64 * 8.0 / (kbps as f64 * 1000.0));
            }
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_store_version_inherits_the_data_only_once() {
        let base = std::env::temp_dir().join(format!("kachiri-herencia-{}", std::process::id()));
        let (old, new) = (base.join("Roaming/Kachiri"), base.join("LocalState"));
        fs::create_dir_all(old.join("playlists")).unwrap();
        // Sin ajustes no hay nada que heredar.
        inherit(&old, &new);
        assert!(!new.exists());
        fs::write(old.join("settings.cfg"), "volume=0.5").unwrap();
        fs::write(old.join("ratings.tsv"), "5").unwrap();
        fs::write(old.join("playlists/Favoritas.m3u8"), "#EXTM3U").unwrap();
        inherit(&old, &new);
        assert_eq!(fs::read_to_string(new.join("playlists/Favoritas.m3u8")).unwrap(), "#EXTM3U");
        assert_eq!(fs::read_to_string(new.join("ratings.tsv")).unwrap(), "5");
        // A partir de ahí, cada una va por su lado.
        fs::write(new.join("settings.cfg"), "volume=0.9").unwrap();
        fs::write(old.join("ratings.tsv"), "1").unwrap();
        inherit(&old, &new);
        assert_eq!(fs::read_to_string(new.join("settings.cfg")).unwrap(), "volume=0.9");
        assert_eq!(fs::read_to_string(new.join("ratings.tsv")).unwrap(), "5");
        assert!(old.join("settings.cfg").exists());
        let _ = fs::remove_dir_all(&base);
    }
}
