// Sin ventana de consola en Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
mod i18n;
mod app;
mod sync;
mod sync_ui;
#[cfg(target_os = "linux")]
mod mtp_linux;
// En Windows, solo para probar el protocolo con un móvil de verdad.
#[cfg(any(target_os = "linux", test))]
mod mtp;
#[cfg(windows)]
mod mtp_windows;
mod phone;
mod audio;
mod cast;
mod cast_ui;
mod library;
mod localtime;
mod media;
#[cfg(windows)]
mod mf;
mod opus;
mod single;
mod theme;
mod wake;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Id, Key, LayerId, Layout, Margin, Modifiers, Order,
    Pos2, Rect, Sense, Stroke, UiBuilder, pos2, vec2,
};

use audio::{Audio, Event, PlayState};
use i18n::tr;
use library::*;
use theme::*;
use wake::Waker;

const ROW_H: f32 = 30.0;
const APP_NAME: &str = app::NAME;
/// Identificador fijo de "Toda la música" (las playlists usan ids crecientes desde 1).
const LIB: u64 = u64::MAX;
/// Nombre con el que se guarda en la configuración (una playlist no puede llamarse así: '*' no está permitido).
const LIB_KEY: &str = "*library*";
/// Contexto de reproducción "mezcla" (para el historial de aleatorio).
const MIX_CTX: u64 = u64::MAX - 1;
/// "Abierto ahora": los audios que se han abierto con Kachiri ("Abrir con…", doble clic) sin estar
/// en la biblioteca ni en una playlist. Es una lista temporal: lleva el nombre del archivo
/// abierto, no se guarda, no entra en la mezcla y desaparece al cerrar, salvo que se guarde
/// como playlist.
const LOOSE: u64 = u64::MAX - 2;
/// Mientras la biblioteca se carga en segundo plano (al abrir Kachiri con un archivo), los ids
/// nuevos salen de aquí arriba para no coincidir con los que reparte la carga, que empieza en 1.
const ID_BASE_WHILE_LOADING: u64 = 1 << 40;

#[derive(Clone, Copy, PartialEq)]
struct Now {
    pl: u64,
    track: u64,
}

/// Resultados de tareas en segundo plano (diálogos, recorrer carpetas).
enum Bg {
    Add { pl: u64, paths: Vec<PathBuf>, play: bool },
    Import(Vec<PathBuf>),
    /// Carpeta elegida para la biblioteca.
    LibFolder(PathBuf),
    /// Resultado de recorrer las carpetas de la biblioteca.
    /// `offline`: carpetas de la biblioteca que ahora mismo no están (disco sin conectar, p. ej.).
    LibScan { files: Vec<(PathBuf, u64)>, offline: Vec<PathBuf>, manual: bool },
    /// Audios encontrados dentro de carpetas abiertas como "archivos sueltos".
    Loose(Vec<PathBuf>),
    /// Playlists y biblioteca leídas del disco (cuando se cargan en segundo plano).
    Loaded(Box<Loaded>),
    /// Canciones que se han mandado a la Papelera, y las que no se ha podido (con el motivo).
    Trashed { gone: Vec<PathBuf>, failed: Vec<(PathBuf, String)> },
}

/// Si lo que se abre como archivo suelto empieza a sonar.
#[derive(Clone, Copy)]
enum Play {
    Yes,
    No,
    /// Sí, salvo que acabe de llegar otra tanda (varios archivos abiertos a la vez).
    UnlessBurst,
}

/// Lo que se lee del disco al arrancar.
struct Loaded {
    playlists: Vec<Playlist>,
    library: Vec<Track>,
    next_id: u64,
}

fn load_data(dirs: &Dirs) -> Loaded {
    let mut next_id = 0;
    let playlists = load_all(&dirs.playlists(), &mut next_id);
    // Biblioteca: lo guardado de la última vez aparece al instante; luego se repasan las carpetas.
    // Si el archivo es de un formato anterior, las canciones vienen sin "leída" y se repasan
    // todas sus etiquetas.
    let cache = dirs.library_cache();
    let library = match std::fs::read(&cache) {
        Ok(bytes) => parse_m3u(&bytes, cache.parent().unwrap_or(std::path::Path::new(".")), &mut next_id).0,
        Err(_) => Vec::new(),
    };
    Loaded { playlists, library, next_id }
}

/// Con qué arranca la aplicación (lo prepara `main` antes de que exista la ventana).
struct Boot {
    dirs: Dirs,
    cfg: Config,
    /// Archivos con los que se ha abierto Kachiri ("Abrir con…", doble clic, arrastrar al icono).
    args: Vec<PathBuf>,
    audio: Audio,
    waker: Waker,
    /// Archivos que nos pasan otros Kachiri que se abren mientras este sigue abierto.
    open_rx: mpsc::Receiver<Vec<PathBuf>>,
    /// El audio que `main` ya ha mandado reproducir (con el testigo 1), para no esperar a la ventana.
    playing: Option<PathBuf>,
    t0: Instant,
}

/// Lo que se arrastra dentro de la app: ids de pistas y playlist de origen.
struct DragTracks {
    from: u64,
    ids: Vec<u64>,
}

enum Act {
    Play(u64, u64),
    Toggle,
    Next,
    Prev,
    Seek(f64),
    Volume(f32),
    ToggleMute,
    ToggleShuffle,
    CycleRepeat,
    View(u64),
    NewPlaylist,
    NewPlaylistWith(u64, Vec<u64>),
    StartRename(u64),
    CommitRename,
    CancelRename,
    AskDelete(u64),
    Delete(u64),
    AddFiles(u64),
    AddFolder(u64),
    Import,
    OpenDataFolder,
    Reveal(PathBuf),
    RemoveSelected,
    /// Preguntar cómo quitar de "Toda la música" las canciones seleccionadas.
    AskRemove,
    /// Quitar canciones de "Toda la música" sin tocar sus archivos.
    Hide(Vec<PathBuf>),
    /// Volver a poner en "Toda la música" una canción quitada.
    Unhide(PathBuf),
    /// Mandar canciones a la Papelera.
    Trash(Vec<PathBuf>),
    MoveSelected(usize),
    CopyTo { from: u64, ids: Vec<u64>, to: u64 },
    GotoNow,
    LibAddFolder,
    LibRemoveFolder(usize),
    LibRescan,
    LibShuffle,
    LibSort(LibSort),
    LibFolders(bool),
    AddTag(FilterTag),
    RemoveTag(usize),
    ClearTags,
    ToggleMix(u64),
    ClearMix,
    /// Poner estrellas (0 = quitar) a canciones de una lista.
    Rate { from: u64, ids: Vec<u64>, stars: u8 },
    StarFilter(StarFilter),
    /// Cerrar lo abierto ahora (la lista temporal).
    ClearLoose,
    /// Abrir la ventana de sincronizar con el móvil.
    Sync,
    /// Emitir a un altavoz, o volver a sonar aquí.
    CastTo(cast::Speaker),
    CastHere,
    /// Guardar lo abierto ahora como una playlist de verdad.
    SaveLoose,
    /// Cambiar entre español e inglés.
    ToggleLang,
}

struct Rename {
    uid: u64,
    text: String,
    fresh: bool,
}

struct App {
    dir: PathBuf,
    cfg_path: PathBuf,
    cfg: Config,
    cfg_dirty: Option<Instant>,
    audio: Audio,
    /// Teclas multimedia y controles del sistema.
    media: media::Media,
    scanner: Scanner,
    playlists: Vec<Playlist>,
    next_id: u64,
    view: Option<u64>,
    now: Option<Now>,
    token: u64,
    resume_pos: Option<f64>,
    selection: HashSet<u64>,
    anchor: Option<usize>,
    rename: Option<Rename>,
    confirm_delete: Option<u64>,
    /// Canciones de la biblioteca que se ha pedido quitar (ruta y título), a la espera de elegir cómo.
    confirm_remove: Option<Vec<(PathBuf, String)>>,
    seek_preview: Option<f32>,
    history: Vec<(u64, u64)>,
    /// Archivos ya sonados en esta vuelta de aleatorio.
    shuffle_played: HashSet<PathBuf>,
    play_ctx: Option<u64>,
    /// Listas con el LED encendido.
    mix: HashSet<u64>,
    rng: u64,
    toast: Option<(String, Instant)>,
    bg_tx: mpsc::Sender<Bg>,
    bg_rx: mpsc::Receiver<Bg>,
    fail_streak: usize,
    acts: Vec<Act>,
    list_offset: f32,
    list_view_h: f32,
    scroll_target: Option<f32>,
    ctx: egui::Context,
    pos_saved: Instant,
    // ---- Toda la música
    dirs: Dirs,
    library: Playlist,
    /// Archivos sueltos (lista temporal).
    loose: Playlist,
    /// Ya están leídas las playlists y la biblioteca (al abrir con un archivo se leen después).
    loaded: bool,
    open_rx: mpsc::Receiver<Vec<PathBuf>>,
    /// Cuándo llegó la última tanda de archivos de otro Kachiri (varios a la vez llegan seguidos).
    last_open: Option<Instant>,
    /// Canción recién añadida a la biblioteca que hay que enseñar en la lista cuando termine de leerse.
    reveal: Option<PathBuf>,
    /// Aún no se ha mirado si otros Kachiri dejaron archivos mientras este arrancaba.
    first_drain: bool,
    boot_t0: Option<Instant>,
    /// Diagnóstico de rendimiento: (fotogramas, µs acumulados, µs máximo).
    perf: Option<(u64, u64, u64)>,
    ratings: Ratings,
    lib_rev: u64,
    lib_rows: Vec<usize>,
    lib_rows_key: Option<(String, u64)>,
    /// Cambia cada vez que se recalculan las filas visibles de la biblioteca.
    lib_rows_gen: u64,
    /// Texto de búsqueda de cada canción de la biblioteca (título, artista, álbum y archivo, sin
    /// tildes ni mayúsculas), preparado una vez para que filtrar al escribir sea inmediato.
    lib_hay: Vec<String>,
    lib_hay_rev: Option<u64>,
    /// Cambia cuando cambia el contenido de alguna playlist.
    lists_rev: u64,
    /// Número de canciones de la mezcla, recordado mientras no cambie nada de lo que depende.
    mix_len_cache: Option<((u64, u64, u64), usize)>,
    /// Trabajos de lectura de etiquetas aún sin terminar.
    scan_pending: usize,
    /// Hay cambios en la biblioteca desde la última vez que se repasaron las puntuaciones huérfanas.
    adopt_pending: bool,
    lib_filter: String,
    lib_scanning: bool,
    lib_rescan_pending: Option<bool>,
    lib_saved: Instant,
    lib_needs_sort: Option<Instant>,
    show_lib_folders: bool,
    focus_search: bool,
    /// Carpetas de la biblioteca que no estaban en el último repaso (discos sin conectar).
    lib_offline: Vec<PathBuf>,
    waker: Waker,
    /// Móviles conectados por cable.
    phones: phone::Phones,
    sync_win: Option<sync_ui::SyncWindow>,
    /// Altavoz al que se emite, si se emite.
    cast: cast_ui::Casting,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, boot: Boot) -> Self {
        let Boot { dirs, cfg, args, audio, waker, open_rx, playing, t0 } = boot;
        let ctx = cc.egui_ctx.clone();
        setup(&ctx);
        // El audio y el aviso de otros Kachiri ya estaban en marcha: ahora tienen a quién despertar.
        waker.connect(ctx.clone());
        let dir = dirs.playlists();
        let cfg_path = dirs.settings();
        // Teclas multimedia: Windows necesita saber cuál es la ventana de Kachiri.
        #[cfg(windows)]
        let hwnd = {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            match cc.window_handle().map(|h| h.as_raw()) {
                Ok(RawWindowHandle::Win32(w)) => Some(w.hwnd.get() as *mut std::ffi::c_void),
                _ => None,
            }
        };
        #[cfg(not(windows))]
        let hwnd = None;
        let media = media::Media::new(hwnd, waker.clone());
        let scanner = Scanner::spawn(ctx.clone());
        let (bg_tx, bg_rx) = mpsc::channel();
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9e3779b97f4a7c15)
            | 1;

        let mut app = Self {
            dir,
            cfg_path,
            cfg,
            cfg_dirty: None,
            audio,
            media,
            scanner,
            playlists: Vec::new(),
            next_id: 0,
            view: None,
            now: None,
            token: 0,
            resume_pos: None,
            selection: HashSet::new(),
            anchor: None,
            rename: None,
            confirm_delete: None,
            confirm_remove: None,
            seek_preview: None,
            history: Vec::new(),
            shuffle_played: HashSet::new(),
            play_ctx: None,
            mix: HashSet::new(),
            rng: seed,
            toast: None,
            bg_tx,
            bg_rx,
            fail_streak: 0,
            acts: Vec::new(),
            list_offset: 0.0,
            list_view_h: 400.0,
            scroll_target: None,
            ctx: ctx.clone(),
            pos_saved: Instant::now(),
            dirs: dirs.clone(),
            library: Playlist { uid: LIB, name: tr("Toda la música").into(), tracks: Vec::new(), dirty: false, legacy: None },
            loose: Playlist { uid: LOOSE, name: String::new(), tracks: Vec::new(), dirty: false, legacy: None },
            loaded: false,
            open_rx,
            last_open: None,
            reveal: None,
            first_drain: true,
            boot_t0: std::env::var_os("KACHIRI_PERF").map(|_| t0),
            perf: std::env::var_os("KACHIRI_PERF").map(|_| (0, 0, 0)),
            ratings: Ratings::load(dirs.ratings()),
            lib_rev: 0,
            lib_rows: Vec::new(),
            lib_rows_key: None,
            lib_rows_gen: 0,
            lib_hay: Vec::new(),
            lib_hay_rev: None,
            lists_rev: 0,
            mix_len_cache: None,
            scan_pending: 0,
            adopt_pending: false,
            lib_filter: String::new(),
            lib_scanning: false,
            lib_rescan_pending: None,
            lib_saved: Instant::now(),
            lib_needs_sort: None,
            show_lib_folders: false,
            focus_search: false,
            lib_offline: Vec::new(),
            phones: phone::Phones::watch(waker.clone()),
            waker,
            sync_win: None,
            cast: Default::default(),
        };

        // Abierta con archivos ("Abrir con…", doble clic en un audio): lo primero es que suene.
        // Las playlists y la biblioteca se leen mientras tanto en otro hilo, así el audio no
        // espera a nada por grande que sea la biblioteca, y siguen estando a un clic.
        let (lists, to_open): (Vec<PathBuf>, Vec<PathBuf>) = args.into_iter().partition(|p| is_playlist_file(p));
        let file_mode = to_open.iter().any(|p| p.is_dir() || is_audio(p));
        if file_mode {
            app.next_id = ID_BASE_WHILE_LOADING;
            app.view = Some(LOOSE);
            if let Some(path) = playing {
                // `main` ya lo mandó reproducir: aquí solo se apunta qué es lo que suena.
                app.next_id += 1;
                let id = app.next_id;
                app.loose.tracks.push(Track::new(id, path.clone()));
                app.scan(vec![(id, path, true)]);
                app.start_track(LOOSE, id, 0.0, false);
                app.last_open = Some(Instant::now());
            }
            // Si `main` no encontró nada que poner ya (solo carpetas, p. ej.), sonará lo primero
            // que aparezca.
            let play = if app.now.is_some() { Play::No } else { Play::Yes };
            app.open_paths(to_open, play);
            let tx = app.bg_tx.clone();
            let ctx2 = ctx.clone();
            let dirs2 = dirs.clone();
            let spawned = thread::Builder::new().name("carga".into()).spawn(move || {
                let _ = tx.send(Bg::Loaded(Box::new(load_data(&dirs2))));
                ctx2.request_repaint();
            });
            if spawned.is_err() {
                let data = load_data(&dirs);
                app.apply_loaded(data, false);
            }
        } else {
            let data = load_data(&dirs);
            app.apply_loaded(data, true);
            if let Some(p) = to_open.first() {
                app.notify_unsupported(p);
            }
        }
        if !lists.is_empty() {
            app.import_playlists(lists);
        }
        app
    }

    /// Coloca en su sitio las playlists y la biblioteca leídas del disco y pone en marcha los
    /// repasos (etiquetas pendientes, carpetas). `restore`: dejar la vista y la canción como
    /// estaban la última vez (no se hace si Kachiri se abrió para reproducir un archivo suelto).
    fn apply_loaded(&mut self, data: Loaded, restore: bool) {
        self.next_id = self.next_id.max(data.next_id);
        self.playlists.extend(data.playlists);
        self.sort_playlists();
        self.library.tracks = data.library;
        self.loaded = true;
        self.lists_rev += 1;

        let jobs: Vec<ScanJob> =
            self.library.tracks.iter().filter(|t| !t.known).map(|t| (t.id, t.path.clone(), true)).collect();
        self.scan(jobs);
        self.sort_library();
        if !self.cfg.lib_folders.is_empty() {
            self.rescan_library(false);
        }
        // Comprobar que existen los archivos y leer etiquetas de lo que no tenga las suyas.
        let jobs: Vec<ScanJob> =
            self.playlists.iter().flat_map(|p| p.tracks.iter().map(|t| (t.id, t.path.clone(), !t.known))).collect();
        self.scan(jobs);

        // LEDs encendidos la última vez.
        for name in self.cfg.mix.clone() {
            if name == LIB_KEY {
                self.mix.insert(LIB);
            } else if let Some(p) = self.playlists.iter().find(|p| p.name == name) {
                self.mix.insert(p.uid);
            }
        }
        if !restore {
            return;
        }
        self.view = if self.cfg.view == LIB_KEY {
            Some(LIB)
        } else {
            self.playlists
                .iter()
                .find(|p| p.name == self.cfg.view)
                .or(self.playlists.first())
                .map(|p| p.uid)
                .or(Some(LIB))
        };
        // Retomar la última canción (en pausa, en el mismo punto).
        let last = if self.cfg.last_playlist == LIB_KEY {
            Some(&self.library)
        } else {
            self.playlists.iter().find(|p| p.name == self.cfg.last_playlist)
        };
        if let Some(p) = last {
            if let Some(t) = p.tracks.iter().find(|t| t.path.to_string_lossy() == self.cfg.last_track) {
                self.now = Some(Now { pl: p.uid, track: t.id });
                self.resume_pos = Some(self.cfg.last_pos);
            }
        }
    }

    // ------------------------------------------------------------ archivos sueltos

    fn notify_unsupported(&mut self, p: &std::path::Path) {
        let msg = match p.extension().and_then(|e| e.to_str()) {
            _ if !p.exists() => tf!("No se encuentra «{}»", p.display()),
            Some(ext) => tf!("Kachiri no reproduce archivos «.{}»", ext.to_lowercase()),
            None => tr("Kachiri no reconoce ese archivo como audio").to_string(),
        };
        self.notify(msg);
    }

    /// Abre audios que no están en la biblioteca: "Abrir con…", doble clic, arrastrarlos a la
    /// biblioteca, o los que nos pasa otro Kachiri. Van a "Archivos sueltos". Las playlists se
    /// importan; de las carpetas se cogen todos sus audios.
    fn open_paths(&mut self, paths: Vec<PathBuf>, play: Play) {
        let (lists, rest): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| is_playlist_file(p));
        if !lists.is_empty() {
            self.import_playlists(lists);
        }
        let (dirs, files): (Vec<PathBuf>, Vec<PathBuf>) = rest.into_iter().partition(|p| p.is_dir());
        let (audio, other): (Vec<PathBuf>, Vec<PathBuf>) = files.into_iter().partition(|p| is_audio(p));
        if let Some(p) = other.first() {
            self.notify_unsupported(p);
        }
        if !audio.is_empty() {
            let play = match play {
                Play::Yes => true,
                Play::No => false,
                // Abrir varios audios a la vez desde el explorador lanza un Kachiri por archivo y
                // llegan uno detrás de otro en un instante: suena el primero y el resto hace cola.
                // (Dos aperturas hechas a mano nunca van tan seguidas.)
                Play::UnlessBurst => {
                    let burst = self.last_open.is_some_and(|t| t.elapsed() < Duration::from_millis(600));
                    self.last_open = Some(Instant::now());
                    !burst
                }
            };
            self.add_loose(audio, play);
        }
        if !dirs.is_empty() {
            let tx = self.bg_tx.clone();
            let ctx = self.ctx.clone();
            thread::spawn(move || {
                let mut files = Vec::new();
                for d in &dirs {
                    collect_audio(d, &mut files);
                }
                let _ = tx.send(Bg::Loose(files));
                ctx.request_repaint();
            });
        }
    }

    /// Añade audios a "Archivos sueltos" y enseña la lista. Con `play`, empieza a sonar el primero.
    fn add_loose(&mut self, paths: Vec<PathBuf>, play: bool) {
        let mut jobs = Vec::new();
        let mut first = None;
        for path in paths {
            let id = match self.loose.tracks.iter().find(|t| t.path == path) {
                Some(t) => t.id,
                None => {
                    self.next_id += 1;
                    let id = self.next_id;
                    jobs.push((id, path.clone(), true));
                    self.loose.tracks.push(Track::new(id, path));
                    id
                }
            };
            first.get_or_insert(id);
        }
        self.scan(jobs);
        self.lists_rev += 1;
        self.sync_loose_name();
        self.set_view(LOOSE);
        if let (true, Some(id)) = (play, first) {
            self.fail_streak = 0;
            self.play_track(LOOSE, id, 0.0);
            self.center_now();
        }
    }

    /// La lista temporal se llama como el archivo abierto ("y 2 más" si hay varios).
    fn sync_loose_name(&mut self) {
        let stem = |t: &Track| t.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| t.title.clone());
        self.loose.name = match self.loose.tracks.as_slice() {
            [] => String::new(),
            [one] => stem(one),
            [first, rest @ ..] => tf!("{} y {} más", stem(first), rest.len()),
        };
    }

    /// Convierte lo abierto ahora en una playlist normal (que sí se guarda) y deja escribir su
    /// nombre. Lo que estuviera sonando sigue sonando, ya como parte de esa playlist.
    fn save_loose(&mut self) {
        let Some(first) = self.loose.tracks.first() else { return };
        let base = first.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let base = sanitize_name(&base);
        let uid = self.create_playlist(if base.is_empty() { tr("Nueva playlist") } else { &base });
        let tracks = std::mem::take(&mut self.loose.tracks);
        let name = match self.pl_mut(uid) {
            Some(p) => {
                p.tracks = tracks;
                p.dirty = true;
                p.name.clone()
            }
            None => return,
        };
        self.sync_loose_name();
        self.lists_rev += 1;
        for h in &mut self.history {
            if h.0 == LOOSE {
                h.0 = uid;
            }
        }
        if self.play_ctx == Some(LOOSE) {
            self.play_ctx = Some(self.context_of(uid));
        }
        if let Some(n) = self.now.filter(|n| n.pl == LOOSE) {
            self.now = Some(Now { pl: uid, track: n.track });
            // Ahora sí es algo que recordar para la próxima vez.
            if let Some(path) = self.path_of(uid, n.track) {
                self.cfg.last_playlist = name.clone();
                self.cfg.last_track = path.to_string_lossy().into_owned();
                self.cfg.last_pos = 0.0;
                self.touch_cfg();
            }
        }
        self.selection.clear();
        self.anchor = None;
        self.view = None;
        self.set_view(uid);
        self.rename = Some(Rename { uid, text: name, fresh: true });
        self.notify(tr("Guardada como playlist: ponle el nombre que quieras"));
    }

    /// Cierra lo abierto ahora (y deja de sonar lo que fuera de ahí).
    fn clear_loose(&mut self) {
        self.loose.tracks.clear();
        self.sync_loose_name();
        self.lists_rev += 1;
        if self.now.map(|n| n.pl) == Some(LOOSE) {
            self.out_stop();
            self.token += 1;
            self.now = None;
            self.resume_pos = None;
        }
        if self.view == Some(LOOSE) {
            self.selection.clear();
            self.anchor = None;
            self.view = None;
            let back = if self.cfg.view == LIB_KEY { None } else { self.playlists.iter().find(|p| p.name == self.cfg.view).map(|p| p.uid) };
            self.set_view(back.unwrap_or(LIB));
        }
    }

    // ------------------------------------------------------------ utilidades

    fn pl(&self, uid: u64) -> Option<&Playlist> {
        match uid {
            LIB => Some(&self.library),
            LOOSE => Some(&self.loose),
            _ => self.playlists.iter().find(|p| p.uid == uid),
        }
    }
    fn pl_mut(&mut self, uid: u64) -> Option<&mut Playlist> {
        match uid {
            LIB => Some(&mut self.library),
            LOOSE => Some(&mut self.loose),
            _ => self.playlists.iter_mut().find(|p| p.uid == uid),
        }
    }
    /// Nombre para la configuración (la biblioteca usa una clave fija). Los archivos sueltos no
    /// tienen: lo que se guarda para la próxima vez es siempre la biblioteca o una playlist.
    fn cfg_name(&self, uid: u64) -> Option<String> {
        match uid {
            LIB => Some(LIB_KEY.into()),
            LOOSE => None,
            _ => self.pl(uid).map(|p| p.name.clone()),
        }
    }
    fn track(&self, now: Now) -> Option<&Track> {
        self.pl(now.pl).and_then(|p| p.tracks.iter().find(|t| t.id == now.track))
    }

    fn rand(&mut self, n: usize) -> usize {
        // xorshift64*
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        (x.wrapping_mul(0x2545F4914F6CDD1D) % n.max(1) as u64) as usize
    }

    fn notify(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn touch_cfg(&mut self) {
        if self.cfg_dirty.is_none() {
            self.cfg_dirty = Some(Instant::now());
        }
    }

    /// Manda leer etiquetas (o comprobar que existen los archivos) en segundo plano.
    fn scan(&mut self, jobs: Vec<ScanJob>) {
        self.scan_pending += jobs.len();
        self.scanner.scan(jobs);
    }

    fn unique_name(&self, base: &str) -> String {
        let taken = |n: &str| self.playlists.iter().any(|p| p.name.eq_ignore_ascii_case(n));
        if !taken(base) {
            return base.to_string();
        }
        (2..).map(|i| format!("{base} {i}")).find(|n| !taken(n)).unwrap()
    }

    fn sort_playlists(&mut self) {
        self.playlists.sort_by_key(|p| p.name.to_lowercase());
    }

    fn create_playlist(&mut self, name: &str) -> u64 {
        let name = self.unique_name(name);
        self.next_id += 1;
        let uid = self.next_id;
        self.playlists.push(Playlist { uid, name, tracks: Vec::new(), dirty: true, legacy: None });
        self.sort_playlists();
        uid
    }

    fn status(&self) -> (PlayState, f64, Option<f64>) {
        let st = self.out_status();
        if st.token == self.token && self.token != 0 {
            let dur = st.dur.or_else(|| self.now.and_then(|n| self.track(n)).and_then(|t| t.dur));
            (st.state, st.pos, dur)
        } else {
            let dur = self.now.and_then(|n| self.track(n)).and_then(|t| t.dur);
            (PlayState::Stopped, self.resume_pos.unwrap_or(0.0), dur)
        }
    }

    // ------------------------------------------------------------ reproducción

    /// De dónde salen las siguientes canciones: la mezcla de LEDs encendidos, o la lista de la canción actual.
    fn context_of(&self, pl: u64) -> u64 {
        if self.mix.is_empty() || pl == LOOSE { pl } else { MIX_CTX }
    }

    fn play_track(&mut self, pl: u64, track: u64, start: f64) {
        self.start_track(pl, track, start, true);
    }

    /// `load: false` cuando el audio ya está cargándose (lo mandó `main` al arrancar con un
    /// archivo): solo se apunta qué es lo que suena.
    fn start_track(&mut self, pl: u64, track: u64, start: f64, load: bool) {
        let Some(p) = self.pl(pl) else { return };
        let Some(t) = p.tracks.iter().find(|t| t.id == track) else { return };
        let path = t.path.clone();
        let song = cast_ui::media_of(t);
        let ctx = self.context_of(pl);
        if self.play_ctx != Some(ctx) {
            self.play_ctx = Some(ctx);
            self.history.clear();
            self.shuffle_played.clear();
        }
        // Al pasar de la biblioteca a un archivo suelto, apuntar por dónde iba la canción: es la
        // que se retomará la próxima vez (los archivos sueltos no se recuerdan).
        if pl == LOOSE && self.now.is_some_and(|n| n.pl != LOOSE) {
            let (state, pos, _) = self.status();
            if state != PlayState::Stopped {
                self.cfg.last_pos = pos;
                self.touch_cfg();
            }
        }
        self.token += 1;
        if load {
            self.out_load(song, start, true);
        }
        self.now = Some(Now { pl, track });
        if self.history.last() != Some(&(pl, track)) {
            self.history.push((pl, track));
            if self.history.len() > 500 {
                self.history.remove(0);
            }
        }
        self.shuffle_played.insert(path.clone());
        self.resume_pos = None;
        if let Some(pl_name) = self.cfg_name(pl) {
            self.cfg.last_playlist = pl_name;
            self.cfg.last_track = path.to_string_lossy().into_owned();
            self.cfg.last_pos = 0.0;
            self.touch_cfg();
        }
    }

    /// Canciones que se pueden reproducir de una lista, en orden. En "Toda la música"
    /// respeta los filtros: si filtras dos artistas, siguiente/anterior se quedan en ellos.
    fn queue(&mut self, uid: u64) -> Vec<u64> {
        if uid == LIB {
            self.refresh_lib_rows();
            return self
                .lib_rows
                .iter()
                .map(|&i| &self.library.tracks[i])
                .filter(|t| !t.missing)
                .map(|t| t.id)
                .collect();
        }
        self.pl(uid)
            .map(|p| p.tracks.iter().filter(|t| !t.missing).map(|t| t.id).collect())
            .unwrap_or_default()
    }

    /// La mezcla: todas las canciones de las listas con el LED encendido, sin repetir archivos.
    fn mix_queue(&mut self) -> Vec<(u64, u64)> {
        let mut sources: Vec<u64> = Vec::new();
        if self.mix.contains(&LIB) {
            sources.push(LIB);
        }
        sources.extend(self.playlists.iter().map(|p| p.uid).filter(|u| self.mix.contains(u)));
        let queues: Vec<(u64, Vec<u64>)> = sources.into_iter().map(|u| (u, self.queue(u))).collect();
        let mut out = Vec::new();
        let mut seen: HashSet<&std::path::Path> = HashSet::new();
        for (uid, ids) in &queues {
            let Some(p) = self.pl(*uid) else { continue };
            let by_id: HashMap<u64, &std::path::Path> = p.tracks.iter().map(|t| (t.id, t.path.as_path())).collect();
            for id in ids {
                if let Some(path) = by_id.get(id) {
                    if seen.insert(path) {
                        out.push((*uid, *id));
                    }
                }
            }
        }
        out
    }

    /// Cuántas canciones tiene la mezcla. Se recalcula solo cuando cambia algo de lo que depende
    /// (los LEDs, el contenido de las listas o los filtros de la biblioteca), no en cada fotograma.
    fn mix_len(&mut self) -> usize {
        if self.mix.contains(&LIB) {
            self.refresh_lib_rows();
        }
        let leds = self.mix.iter().fold(self.mix.len() as u64, |a, u| a ^ u.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let key = (self.lists_rev, self.lib_rows_gen, leds);
        if let Some((k, n)) = self.mix_len_cache {
            if k == key {
                return n;
            }
        }
        let n = self.mix_queue().len();
        self.mix_len_cache = Some((key, n));
        n
    }

    /// Ruta de cada canción de una cola, en una sola pasada por las listas.
    fn queue_paths(&self, q: &[(u64, u64)]) -> Vec<Option<&std::path::Path>> {
        let mut maps: HashMap<u64, HashMap<u64, &std::path::Path>> = HashMap::new();
        q.iter()
            .map(|&(pl, id)| {
                let m = maps.entry(pl).or_insert_with(|| {
                    self.pl(pl).map(|p| p.tracks.iter().map(|t| (t.id, t.path.as_path())).collect()).unwrap_or_default()
                });
                m.get(&id).copied()
            })
            .collect()
    }

    /// Cola activa para la canción actual (o para empezar desde la lista que se ve).
    fn active_queue(&mut self, pl: u64) -> Vec<(u64, u64)> {
        // Los archivos sueltos van siempre por su cuenta, haya o no LEDs encendidos.
        if self.mix.is_empty() || pl == LOOSE {
            self.queue(pl).into_iter().map(|id| (pl, id)).collect()
        } else {
            self.mix_queue()
        }
    }

    fn path_of(&self, pl: u64, id: u64) -> Option<PathBuf> {
        self.pl(pl).and_then(|p| p.tracks.iter().find(|t| t.id == id)).map(|t| t.path.clone())
    }

    /// Dónde está la canción actual dentro de una cola (por id o, si viene de otra lista, por archivo).
    fn position_in(&self, q: &[(u64, u64)], now: Now) -> Option<usize> {
        q.iter().position(|&(p, id)| p == now.pl && id == now.track).or_else(|| {
            let path = self.path_of(now.pl, now.track)?;
            self.queue_paths(q).iter().position(|p| *p == Some(path.as_path()))
        })
    }

    fn toggle(&mut self) {
        let (state, _, _) = self.status();
        match state {
            PlayState::Playing => self.out_pause(),
            PlayState::Paused => self.out_play(),
            PlayState::Stopped => {
                if let Some(n) = self.now {
                    if self.track(n).is_some() {
                        let start = self.resume_pos.unwrap_or(0.0);
                        return self.play_track(n.pl, n.track, start);
                    }
                }
                let Some(vid) = self.view.or(Some(LIB)) else { return };
                // Con canciones seleccionadas en la lista que se ve, empezar por la primera.
                let sel = self.queue(vid).into_iter().find(|id| self.selection.contains(id));
                if let Some(id) = sel {
                    return self.play_track(vid, id, 0.0);
                }
                let q = self.active_queue(vid);
                if q.is_empty() {
                    return;
                }
                let (pl, id) = if self.cfg.shuffle { q[self.rand(q.len())] } else { q[0] };
                self.play_track(pl, id, 0.0);
            }
        }
    }

    fn pick_next(&mut self, auto: bool) -> Option<(u64, u64)> {
        let now = self.now?;
        let q = self.active_queue(now.pl);
        if q.is_empty() {
            return None;
        }
        let repeat_all = self.cfg.repeat == Repeat::All;
        let cur = self.position_in(&q, now);
        if self.cfg.shuffle {
            let cur_path = self.path_of(now.pl, now.track);
            let not_cur = |i: usize| cur != Some(i);
            let mut cands: Vec<usize> = {
                let paths = self.queue_paths(&q);
                (0..q.len())
                    .filter(|&i| not_cur(i))
                    .filter(|&i| paths[i].is_none_or(|p| !self.shuffle_played.contains(p)))
                    .collect()
            };
            if cands.is_empty() {
                if !repeat_all && auto {
                    return None;
                }
                self.shuffle_played.clear();
                if let Some(p) = cur_path {
                    self.shuffle_played.insert(p);
                }
                cands = (0..q.len()).filter(|&i| not_cur(i)).collect();
                if cands.is_empty() {
                    cands = (0..q.len()).collect();
                }
            }
            let i = self.rand(cands.len());
            Some(q[cands[i]])
        } else {
            let n = q.len();
            match cur {
                Some(i) if i + 1 < n => Some(q[i + 1]),
                Some(_) if auto && !repeat_all => None,
                Some(_) => Some(q[0]),
                // La canción actual no está en la cola (quitada, fuera de los filtros o de la mezcla).
                None => Some(q[0]),
            }
        }
    }

    fn next(&mut self, auto: bool) {
        let Some(now) = self.now else { return self.toggle() };
        match self.pick_next(auto) {
            Some((pl, id)) => self.play_track(pl, id, 0.0),
            None => {
                // Fin de la lista: parar y dejar preparada la primera canción.
                self.out_stop();
                self.token += 1;
                self.resume_pos = None;
                if let Some(&(pl, id)) = self.active_queue(now.pl).first() {
                    self.now = Some(Now { pl, track: id });
                }
                self.shuffle_played.clear();
            }
        }
    }

    fn prev(&mut self) {
        let (state, pos, _) = self.status();
        let Some(now) = self.now else { return };
        if state != PlayState::Stopped && pos > 3.0 {
            self.out_seek(0.0);
            return;
        }
        if self.cfg.shuffle && self.history.len() >= 2 {
            self.history.pop();
            if let Some((pl, id)) = self.history.pop() {
                return self.play_track(pl, id, 0.0);
            }
        }
        let q = self.active_queue(now.pl);
        let n = q.len();
        if n == 0 {
            return;
        }
        let (pl, id) = match self.position_in(&q, now) {
            Some(i) => q[(i + n - 1) % n],
            None => q[0],
        };
        self.play_track(pl, id, 0.0);
    }

    fn save_mix_cfg(&mut self) {
        let mut names = Vec::new();
        if self.mix.contains(&LIB) {
            names.push(LIB_KEY.to_string());
        }
        names.extend(self.playlists.iter().filter(|p| self.mix.contains(&p.uid)).map(|p| p.name.clone()));
        self.cfg.mix = names;
        self.touch_cfg();
    }

    // ------------------------------------------------------------ toda la música

    fn lib_cache_path(&self) -> PathBuf {
        self.dirs.library_cache()
    }

    /// Recorre las carpetas de la biblioteca en segundo plano.
    fn rescan_library(&mut self, manual: bool) {
        if self.lib_scanning {
            self.lib_rescan_pending = Some(manual || self.lib_rescan_pending.unwrap_or(false));
            return;
        }
        self.lib_scanning = true;
        let folders = self.cfg.lib_folders.clone();
        let tx = self.bg_tx.clone();
        let ctx = self.ctx.clone();
        thread::Builder::new()
            .name("biblioteca".into())
            .spawn(move || {
                let mut files = Vec::new();
                let mut offline = Vec::new();
                for f in &folders {
                    // Una carpeta trae todo lo que tenga dentro; una canción suelta, solo si sigue ahí.
                    if f.is_dir() || f.is_file() {
                        collect_audio(f, &mut files);
                    } else if !is_audio(f) {
                        // La carpeta no está: lo normal es un disco sin conectar o sin montar, no que
                        // se haya borrado. Sus canciones se conservan hasta que vuelva.
                        offline.push(f.clone());
                    }
                }
                let files = files.into_iter().map(|p| { let m = file_mtime(&p); (p, m) }).collect();
                let _ = tx.send(Bg::LibScan { files, offline, manual });
                ctx.request_repaint();
            })
            .ok();
    }

    fn merge_library(&mut self, files: Vec<(PathBuf, u64)>, offline: Vec<PathBuf>, manual: bool) {
        self.lib_scanning = false;
        let mut files = files;
        // Las canciones quitadas a mano no vuelven a salir. De la lista de quitadas se van las que ya
        // no existen (salvo que su disco no esté conectado).
        if !self.cfg.lib_hidden.is_empty() {
            let there: HashSet<&PathBuf> = files.iter().map(|(p, _)| p).collect();
            let keep: Vec<PathBuf> = self
                .cfg
                .lib_hidden
                .iter()
                .filter(|h| there.contains(h) || offline.iter().any(|f| h.starts_with(f)))
                .cloned()
                .collect();
            if keep.len() != self.cfg.lib_hidden.len() {
                self.cfg.lib_hidden = keep;
                self.touch_cfg();
            }
        }
        let hidden: HashSet<PathBuf> = self.cfg.lib_hidden.iter().cloned().collect();
        files.retain(|(p, _)| !hidden.contains(p));
        let found: HashMap<PathBuf, u64> = files.iter().cloned().collect();
        let before = self.library.tracks.len();
        self.library
            .tracks
            .retain(|t| !hidden.contains(&t.path) && (found.contains_key(&t.path) || offline.iter().any(|f| t.path.starts_with(f))));
        let removed = before - self.library.tracks.len();
        // Archivos que han cambiado desde la última vez (etiquetas editadas con otro programa): volver a leerlos.
        let mut jobs = Vec::new();
        let mut changed = 0usize;
        for t in &mut self.library.tracks {
            if let Some(&m) = found.get(&t.path) {
                if m != t.mtime {
                    t.mtime = m;
                    jobs.push((t.id, t.path.clone(), true));
                    changed += 1;
                }
            }
        }
        if changed > 0 {
            self.library.dirty = true;
        }
        let have: HashSet<PathBuf> = self.library.tracks.iter().map(|t| t.path.clone()).collect();
        let mut seen = HashSet::new();
        for (f, m) in files {
            if have.contains(&f) || !seen.insert(f.clone()) {
                continue;
            }
            self.next_id += 1;
            jobs.push((self.next_id, f.clone(), true));
            let mut t = Track::new(self.next_id, f);
            t.mtime = m;
            self.library.tracks.push(t);
        }
        let added = jobs.len() - changed;
        self.scan(jobs);
        if added > 0 || removed > 0 {
            self.library.dirty = true;
            self.sort_library();
        }
        if manual {
            let new = |n: usize| if n == 1 { tr("1 canción nueva").to_string() } else { tf!("{} canciones nuevas", n) };
            let gone = |n: usize| if n == 1 { tr("1 ya no está").to_string() } else { tf!("{} ya no están", n) };
            self.notify(match (added, removed) {
                (0, 0) => tr("No hay cambios en tus carpetas").to_string(),
                (a, 0) => new(a),
                (0, 1) => tr("1 canción ya no está").to_string(),
                (0, r) => tf!("{} canciones ya no están", r),
                (a, r) => format!("{}, {}", new(a), gone(r)),
            });
        }
        self.lib_offline = offline;
        if let Some(f) = self.lib_offline.first() {
            self.notify(tf!("No se encuentra «{}». Sus canciones se conservan por si es un disco sin conectar.", f.to_string_lossy()));
        }
        if let Some(m) = self.lib_rescan_pending.take() {
            self.rescan_library(m);
        }
    }

    fn sort_library(&mut self) {
        let sort = self.cfg.lib_sort;
        let desc = self.cfg.lib_desc;
        let path_key = |t: &Track| natural_str_key(&t.path.to_string_lossy().to_lowercase());
        let tracks = &mut self.library.tracks;
        match sort {
            LibSort::Folder => tracks.sort_by_cached_key(|t| path_key(t)),
            LibSort::Title => tracks.sort_by_cached_key(|t| (fold(&t.title), fold(&t.artist))),
            // Por artista y, dentro de cada artista, en el orden de sus carpetas (así los discos quedan juntos).
            // Las canciones sin artista van al final.
            LibSort::Artist => tracks.sort_by_cached_key(|t| (t.artist.is_empty(), fold(&t.artist), path_key(t))),
            // Por álbum, y dentro de cada álbum en el orden de su carpeta (las pistas quedan en orden).
            LibSort::Album => tracks.sort_by_cached_key(|t| (t.album.is_empty(), fold(&t.album), path_key(t))),
            LibSort::Duration => tracks.sort_by(|a, b| {
                a.dur.unwrap_or(f64::MAX).total_cmp(&b.dur.unwrap_or(f64::MAX)).then_with(|| fold(&a.title).cmp(&fold(&b.title)))
            }),
            // Primero las de más estrellas; dentro de cada grupo, por artista y carpeta.
            LibSort::Rating => {
                let ratings = &self.ratings;
                tracks.sort_by_cached_key(|t| (5 - ratings.get(&t.path), t.artist.is_empty(), fold(&t.artist), path_key(t)))
            }
        }
        if desc {
            tracks.reverse();
        }
        self.lib_rev += 1;
        self.lib_needs_sort = None;
    }

    /// Lo que está filtrando la biblioteca: las etiquetas fijadas con Enter más lo que hay escrito.
    /// Se SUMAN: sale cualquier canción que cumpla alguna de ellas.
    fn lib_terms(&self) -> Vec<FilterTag> {
        let mut terms = self.cfg.lib_tags.clone();
        let live = self.lib_filter.trim();
        if !live.is_empty() {
            terms.push(FilterTag { field: TagField::Any, text: live.to_string() });
        }
        terms
    }

    fn refresh_lib_rows(&mut self) {
        let terms = self.lib_terms();
        let stars = self.cfg.lib_stars;
        let key = (format!("{terms:?}|{stars:?}|{}", self.ratings.rev), self.lib_rev);
        if self.lib_rows_key.as_ref() == Some(&key) {
            return;
        }
        let t0 = self.perf.as_ref().map(|_| Instant::now());
        // Precalcular cada término: palabras (cualquier campo) o texto exacto (artista/álbum).
        let prepared: Vec<(TagField, Vec<String>, String)> = terms
            .iter()
            .map(|t| {
                let f = fold(t.text.trim());
                (t.field, f.split_whitespace().map(str::to_string).collect(), f)
            })
            .collect();
        // El texto de búsqueda de cada canción se prepara una vez por cambio de la biblioteca,
        // no en cada tecla.
        if prepared.iter().any(|(f, ..)| *f == TagField::Any) && self.lib_hay_rev != Some(self.lib_rev) {
            self.lib_hay = self
                .library
                .tracks
                .iter()
                .map(|t| {
                    let file = t.path.file_stem().map(|f| f.to_string_lossy()).unwrap_or_default();
                    fold(&format!("{} {} {} {}", t.title, t.artist, t.album, file))
                })
                .collect();
            self.lib_hay_rev = Some(self.lib_rev);
        }
        let ratings = &self.ratings;
        let hay = &self.lib_hay;
        self.lib_rows = if prepared.is_empty() {
            (0..self.library.tracks.len()).filter(|&i| stars.accepts(ratings.get(&self.library.tracks[i].path))).collect()
        } else {
            self.library
                .tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| stars.accepts(ratings.get(&t.path)))
                .filter(|(i, t)| {
                    prepared.iter().any(|(field, words, exact)| match field {
                        TagField::Artist => fold(&t.artist) == *exact,
                        TagField::Album => fold(&t.album) == *exact,
                        TagField::Any => hay.get(*i).is_some_and(|h| words.iter().all(|w| h.contains(w.as_str()))),
                    })
                })
                .map(|(i, _)| i)
                .collect()
        };
        self.lib_rows_key = Some(key);
        self.lib_rows_gen += 1;
        if let Some(t0) = t0 {
            eprintln!("perf: filtro {} µs ({} de {})", t0.elapsed().as_micros(), self.lib_rows.len(), self.library.tracks.len());
        }
    }

    fn add_lib_tag(&mut self, tag: FilterTag) {
        if tag.text.trim().is_empty() {
            return;
        }
        let exists = self
            .cfg
            .lib_tags
            .iter()
            .any(|t| t.field == tag.field && fold(&t.text) == fold(&tag.text));
        if !exists {
            self.cfg.lib_tags.push(tag);
            self.touch_cfg();
        }
    }

    /// Filas visibles de una lista (índices de sus canciones), en el orden en que se ven.
    fn view_rows(&mut self, uid: u64) -> Vec<usize> {
        if uid == LIB {
            self.refresh_lib_rows();
            self.lib_rows.clone()
        } else {
            (0..self.pl(uid).map(|p| p.tracks.len()).unwrap_or(0)).collect()
        }
    }

    /// Añade a la biblioteca carpetas (con todo lo que tengan dentro) o canciones sueltas.
    /// Se guardan juntas en la lista de "carpetas" de la configuración: una ruta de carpeta
    /// trae todas sus canciones; una ruta de archivo, solo esa.
    fn add_lib_sources(&mut self, paths: Vec<PathBuf>) {
        let mut added = false;
        let mut first_file = None;
        for p in paths {
            if !p.is_dir() && first_file.is_none() {
                first_file = Some(p.clone());
            }
            // Añadir otra vez una canción que quitaste (o la carpeta donde está) la vuelve a poner.
            let before = self.cfg.lib_hidden.len();
            self.cfg.lib_hidden.retain(|h| !h.starts_with(&p));
            added |= self.cfg.lib_hidden.len() != before;
            if self.cfg.lib_folders.iter().any(|f| p.starts_with(f)) {
                continue; // ya está, o está dentro de una carpeta que ya está
            }
            // Si la nueva carpeta contiene otras rutas que ya estaban, sobran.
            self.cfg.lib_folders.retain(|f| !f.starts_with(&p));
            self.cfg.lib_folders.push(p);
            added = true;
        }
        // Al terminar de leerla, la lista se coloca en la canción soltada para que se vea dónde ha quedado.
        self.reveal = first_file;
        if added {
            self.cfg.lib_folders.sort();
            self.touch_cfg();
            self.rescan_library(true);
        } else {
            self.notify(tr("Eso ya estaba en tu biblioteca"));
        }
    }

    fn add_lib_folder(&mut self, dir: PathBuf) {
        self.add_lib_sources(vec![dir]);
    }

    fn on_end(&mut self) {
        self.fail_streak = 0;
        if self.cfg.repeat == Repeat::One {
            if let Some(n) = self.now {
                return self.play_track(n.pl, n.track, 0.0);
            }
        }
        self.next(true);
    }

    // ------------------------------------------------------------ edición de playlists

    fn add_paths(&mut self, uid: u64, paths: Vec<PathBuf>, play: bool) {
        let mut next_id = self.next_id;
        if uid == LIB {
            return;
        }
        let Some(p) = (if uid == LOOSE { Some(&mut self.loose) } else { self.playlists.iter_mut().find(|p| p.uid == uid) }) else { return };
        let existing: HashSet<PathBuf> = p.tracks.iter().map(|t| t.path.clone()).collect();
        let mut jobs = Vec::new();
        let mut first = None;
        let mut first_existing = None;
        for path in paths {
            if existing.contains(&path) {
                if first_existing.is_none() {
                    first_existing = p.tracks.iter().find(|t| t.path == path).map(|t| t.id);
                }
                continue;
            }
            next_id += 1;
            first.get_or_insert(next_id);
            jobs.push((next_id, path.clone(), true));
            p.tracks.push(Track::new(next_id, path));
        }
        let added = jobs.len();
        if added > 0 {
            p.dirty = true;
        }
        let mut name = p.name.clone();
        self.next_id = next_id;
        self.scan(jobs);
        if uid == LOOSE {
            self.sync_loose_name();
            name = self.loose.name.clone();
        }
        if added > 0 && !play {
            self.notify(if added == 1 {
                tf!("1 canción añadida a «{}»", name)
            } else {
                tf!("{} canciones añadidas a «{}»", added, name)
            });
        } else if added == 0 && !play {
            self.notify(tr("No había canciones nuevas que añadir"));
        }
        if play {
            if let Some(id) = first.or(first_existing) {
                self.play_track(uid, id, 0.0);
            }
        }
    }

    fn import_playlists(&mut self, files: Vec<PathBuf>) {
        let mut last = None;
        for f in files {
            let Ok(bytes) = std::fs::read(&f) else { continue };
            let base = f.parent().map(|p| p.to_path_buf()).unwrap_or_default();
            let (tracks, _) = parse_m3u(&bytes, &base, &mut self.next_id);
            let stem = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| tr("Importada").into());
            let uid = self.create_playlist(&sanitize_name(&stem));
            let jobs: Vec<ScanJob> = tracks.iter().map(|t| (t.id, t.path.clone(), !t.known)).collect();
            if let Some(p) = self.pl_mut(uid) {
                p.tracks = tracks;
            }
            self.scan(jobs);
            last = Some(uid);
        }
        if let Some(uid) = last {
            self.set_view(uid);
            self.notify(tr("Playlist importada"));
        }
    }

    fn copy_tracks(&mut self, from: u64, ids: &[u64], to: u64) {
        let Some(src) = self.pl(from) else { return };
        let tracks: Vec<Track> = src.tracks.iter().filter(|t| ids.contains(&t.id)).cloned().collect();
        let mut next_id = self.next_id;
        let Some(dst) = self.playlists.iter_mut().find(|p| p.uid == to) else { return };
        let existing: HashSet<PathBuf> = dst.tracks.iter().map(|t| t.path.clone()).collect();
        let mut n = 0;
        for mut t in tracks {
            if existing.contains(&t.path) {
                continue;
            }
            next_id += 1;
            t.id = next_id;
            dst.tracks.push(t);
            n += 1;
        }
        if n > 0 {
            dst.dirty = true;
        }
        let name = dst.name.clone();
        self.next_id = next_id;
        self.notify(match n {
            0 => tf!("Ya estaban en «{}»", name),
            1 => tf!("1 canción añadida a «{}»", name),
            n => tf!("{} canciones añadidas a «{}»", n, name),
        });
    }

    fn set_view(&mut self, uid: u64) {
        if self.view != Some(uid) {
            self.view = Some(uid);
            self.selection.clear();
            self.anchor = None;
            self.scroll_target = Some(0.0);
        }
        if let Some(name) = self.cfg_name(uid) {
            self.cfg.view = name;
            self.touch_cfg();
        }
    }

    fn commit_rename(&mut self) {
        let Some(r) = self.rename.take() else { return };
        let new = sanitize_name(&r.text);
        let Some(old) = self.pl(r.uid).map(|p| p.name.clone()) else { return };
        if new.is_empty() || new == old {
            return;
        }
        if self.playlists.iter().any(|p| p.uid != r.uid && p.name.eq_ignore_ascii_case(&new)) {
            self.notify(tf!("Ya existe una playlist llamada «{}»", new));
            return;
        }
        let old_path = playlist_path(&self.dir, &old);
        let new_path = playlist_path(&self.dir, &new);
        if old_path.exists() && !old.eq_ignore_ascii_case(&new) && new_path.exists() {
            self.notify(tr("Ya hay un archivo con ese nombre"));
            return;
        }
        if old_path.exists() {
            if let Err(e) = std::fs::rename(&old_path, &new_path) {
                self.notify(tf!("No se pudo renombrar: {}", e));
                return;
            }
        }
        if self.cfg.view == old {
            self.cfg.view = new.clone();
        }
        if self.cfg.last_playlist == old {
            self.cfg.last_playlist = new.clone();
        }
        self.touch_cfg();
        if let Some(p) = self.pl_mut(r.uid) {
            p.name = new;
            p.dirty = true;
        }
        self.sort_playlists();
        if self.mix.contains(&r.uid) {
            self.save_mix_cfg();
        }
    }

    fn delete_playlist(&mut self, uid: u64) {
        let Some(name) = self.pl(uid).map(|p| p.name.clone()) else { return };
        let _ = std::fs::remove_file(playlist_path(&self.dir, &name));
        self.playlists.retain(|p| p.uid != uid);
        if self.mix.remove(&uid) {
            self.save_mix_cfg();
        }
        if self.now.map(|n| n.pl) == Some(uid) {
            self.out_stop();
            self.token += 1;
            self.now = None;
            self.resume_pos = None;
        }
        if self.view == Some(uid) {
            self.view = None;
            if let Some(first) = self.playlists.first().map(|p| p.uid) {
                self.set_view(first);
            }
        }
    }

    fn remove_selected(&mut self) {
        let Some(vid) = self.view.filter(|v| *v != LIB) else { return };
        let sel = std::mem::take(&mut self.selection);
        if sel.is_empty() {
            return;
        }
        if let Some(p) = self.pl_mut(vid) {
            p.tracks.retain(|t| !sel.contains(&t.id));
            p.dirty = true;
        }
        self.anchor = None;
        self.lists_rev += 1;
        if vid == LOOSE {
            self.sync_loose_name();
            if self.loose.tracks.is_empty() {
                self.clear_loose();
            }
        }
    }

    /// Si suena (o está en pausa) una de estas canciones, pasa a la siguiente que no lo sea.
    fn skip_songs(&mut self, leaving: &HashSet<PathBuf>) {
        let Some(now) = self.now else { return };
        if !self.path_of(now.pl, now.track).is_some_and(|p| leaving.contains(&p)) {
            return;
        }
        let playing = self.status().0 == PlayState::Playing;
        let q = self.active_queue(now.pl);
        let at = self.position_in(&q, now);
        let left: Vec<usize> = {
            let paths = self.queue_paths(&q);
            (0..q.len()).filter(|&i| paths[i].is_some_and(|p| !leaving.contains(p))).collect()
        };
        let next = if left.is_empty() {
            None
        } else if self.cfg.shuffle {
            Some(q[left[self.rand(left.len())]])
        } else {
            left.iter().find(|&&i| at.is_none_or(|a| i > a)).or(left.first()).map(|&i| q[i])
        };
        match next {
            Some((pl, id)) if playing => self.play_track(pl, id, 0.0),
            _ => {
                self.out_stop();
                self.token += 1;
                self.resume_pos = None;
                self.now = next.map(|(pl, track)| Now { pl, track });
            }
        }
    }

    /// Pregunta cómo quitar las canciones seleccionadas de "Toda la música".
    fn ask_remove(&mut self) {
        let songs: Vec<(PathBuf, String)> = self
            .library
            .tracks
            .iter()
            .filter(|t| self.selection.contains(&t.id))
            .map(|t| (t.path.clone(), t.title.clone()))
            .collect();
        if !songs.is_empty() {
            self.confirm_remove = Some(songs);
        }
    }

    /// Quita canciones de "Toda la música". Sus archivos y las playlists se quedan como están.
    fn hide_songs(&mut self, paths: Vec<PathBuf>) {
        let set: HashSet<PathBuf> = paths.into_iter().collect();
        if self.now.is_some_and(|n| n.pl == LIB) {
            self.skip_songs(&set);
        }
        let n = self.library.tracks.iter().filter(|t| set.contains(&t.path)).count();
        // Una canción añadida suelta deja de formar parte de la biblioteca sin más. De las que
        // vienen de una carpeta hay que acordarse, o volverían al repasarla.
        let single: HashSet<PathBuf> = self.cfg.lib_folders.iter().filter(|f| set.contains(*f)).cloned().collect();
        self.cfg.lib_folders.retain(|f| !single.contains(f));
        self.cfg.lib_hidden.extend(set.iter().filter(|p| !single.contains(*p)).cloned());
        self.cfg.lib_hidden.sort();
        self.cfg.lib_hidden.dedup();
        self.touch_cfg();
        self.forget_library(&set);
        self.notify(if n == 1 {
            tr("Quitada de Toda la música. El archivo sigue en su carpeta.").to_string()
        } else {
            tf!("{} canciones quitadas de Toda la música. Los archivos siguen en su carpeta.", n)
        });
    }

    /// Manda canciones a la Papelera, en segundo plano (muchas a la vez tardan).
    fn trash_songs(&mut self, paths: Vec<PathBuf>) {
        let set: HashSet<PathBuf> = paths.iter().cloned().collect();
        self.skip_songs(&set);
        let tx = self.bg_tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let (mut gone, mut failed) = (Vec::new(), Vec::new());
            for p in paths {
                match sync::trash::to_trash(&p) {
                    Ok(()) => gone.push(p),
                    // Ya no estaba: a efectos de las listas, es lo mismo.
                    Err(_) if !p.exists() && p.parent().is_some_and(|d| d.is_dir()) => gone.push(p),
                    Err(e) => failed.push((p, e.to_string())),
                }
            }
            let _ = tx.send(Bg::Trashed { gone, failed });
            ctx.request_repaint();
        });
    }

    /// Ya están en la Papelera: fuera de la biblioteca, de las playlists y de los archivos sueltos.
    fn songs_trashed(&mut self, gone: Vec<PathBuf>, failed: Vec<(PathBuf, String)>) {
        let set: HashSet<PathBuf> = gone.into_iter().collect();
        if !set.is_empty() {
            self.skip_songs(&set);
            let before = self.cfg.lib_folders.len() + self.cfg.lib_hidden.len();
            self.cfg.lib_folders.retain(|f| !set.contains(f));
            self.cfg.lib_hidden.retain(|f| !set.contains(f));
            if self.cfg.lib_folders.len() + self.cfg.lib_hidden.len() != before {
                self.touch_cfg();
            }
            self.forget_library(&set);
            for p in self.playlists.iter_mut() {
                let n = p.tracks.len();
                p.tracks.retain(|t| !set.contains(&t.path));
                p.dirty |= p.tracks.len() != n;
            }
            let n = self.loose.tracks.len();
            self.loose.tracks.retain(|t| !set.contains(&t.path));
            if self.loose.tracks.len() != n {
                self.sync_loose_name();
                if self.loose.tracks.is_empty() {
                    self.clear_loose();
                }
            }
            self.lists_rev += 1;
        }
        self.notify(match (set.len(), failed.first()) {
            (_, Some((p, e))) => {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                tf!("No se ha podido mandar a la Papelera «{}»: {}", name, e)
            }
            (1, None) => tr("1 canción en la Papelera").to_string(),
            (n, None) => tf!("{} canciones en la Papelera", n),
        });
    }

    /// Saca canciones de la lista de la biblioteca (lo que se guarda o se borra es cosa de quien llama).
    fn forget_library(&mut self, set: &HashSet<PathBuf>) {
        self.library.tracks.retain(|t| !set.contains(&t.path));
        self.library.dirty = true;
        self.lib_rev += 1;
        self.selection.clear();
        self.anchor = None;
        // Un repaso de las carpetas que ya estuviera en marcha las traería de vuelta.
        if self.lib_scanning {
            self.lib_rescan_pending = Some(self.lib_rescan_pending.unwrap_or(false));
        }
    }

    fn move_selected(&mut self, to: usize) {
        let Some(vid) = self.view.filter(|v| *v != LIB) else { return };
        let sel = self.selection.clone();
        let Some(p) = self.pl_mut(vid) else { return };
        let before = p.tracks.iter().take(to).filter(|t| sel.contains(&t.id)).count();
        let (moving, rest): (Vec<Track>, Vec<Track>) = p.tracks.drain(..).partition(|t| sel.contains(&t.id));
        p.tracks = rest;
        let at = to.saturating_sub(before).min(p.tracks.len());
        p.tracks.splice(at..at, moving);
        p.dirty = true;
        self.anchor = Some(at);
        if vid == LOOSE {
            self.sync_loose_name();
        }
    }

    fn spawn_dialog(&self, kind: u8, uid: u64) {
        let tx = self.bg_tx.clone();
        let ctx = self.ctx_handle();
        thread::spawn(move || {
            let msg = match kind {
                0 => rfd::FileDialog::new()
                    .set_title(tr("Añadir canciones"))
                    .add_filter("Audio", AUDIO_EXTS)
                    .pick_files()
                    .map(|files| Bg::Add { pl: uid, paths: files, play: false }),
                1 => rfd::FileDialog::new().set_title(tr("Añadir carpeta")).pick_folder().map(|dir| {
                    let mut files = Vec::new();
                    collect_audio(&dir, &mut files);
                    Bg::Add { pl: uid, paths: files, play: false }
                }),
                3 => rfd::FileDialog::new().set_title(tr("Carpeta con música")).pick_folder().map(Bg::LibFolder),
                _ => rfd::FileDialog::new()
                    .set_title(tr("Importar playlist"))
                    .add_filter("Playlist", &["m3u8", "m3u"])
                    .pick_files()
                    .map(Bg::Import),
            };
            if let Some(m) = msg {
                let _ = tx.send(m);
                if let Some(ctx) = ctx {
                    ctx.request_repaint();
                }
            }
        });
    }

    fn ctx_handle(&self) -> Option<egui::Context> {
        Some(self.ctx.clone())
    }

    fn handle_drop(&mut self, paths: Vec<PathBuf>) {
        let (lists, other): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| is_playlist_file(p));
        if !lists.is_empty() {
            self.import_playlists(lists);
        }
        if other.is_empty() {
            return;
        }
        // En "Toda la música" se arrastran carpetas: pasan a formar parte de la biblioteca.
        if self.view == Some(LIB) {
            // Lo que se suelta aquí pasa a formar parte de la biblioteca: carpetas enteras o
            // canciones sueltas.
            let (ok, other): (Vec<PathBuf>, Vec<PathBuf>) = other.into_iter().partition(|p| p.is_dir() || is_audio(p));
            if let Some(p) = other.first() {
                self.notify_unsupported(p);
            }
            if !ok.is_empty() {
                self.add_lib_sources(ok);
            }
            return;
        }
        let uid = match self.view {
            Some(v) => v,
            None => {
                let uid = self.create_playlist(tr("Mi playlist"));
                self.set_view(uid);
                uid
            }
        };
        let tx = self.bg_tx.clone();
        let ctx = self.ctx_handle();
        thread::spawn(move || {
            let mut files = Vec::new();
            for p in &other {
                collect_audio(p, &mut files);
            }
            let _ = tx.send(Bg::Add { pl: uid, paths: files, play: false });
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
    }

    fn reveal(path: &std::path::Path) {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            if path.is_file() {
                let _ = std::process::Command::new("explorer")
                    .raw_arg(format!("/select,\"{}\"", path.display()))
                    .spawn();
            } else {
                let _ = std::process::Command::new("explorer").arg(path).spawn();
            }
        }
        #[cfg(not(windows))]
        {
            // Lo estándar en Linux: pedir al gestor de archivos (Dolphin, Nautilus…) que abra la
            // carpeta con el archivo ya seleccionado. Si no responde, abrir la carpeta sin más.
            let path = path.to_path_buf();
            thread::spawn(move || {
                let shown = path.is_file()
                    && std::process::Command::new("dbus-send")
                        .args([
                            "--session",
                            "--print-reply",
                            "--dest=org.freedesktop.FileManager1",
                            "--type=method_call",
                            "/org/freedesktop/FileManager1",
                            "org.freedesktop.FileManager1.ShowItems",
                        ])
                        .arg(format!("array:string:{}", file_uri(&path)))
                        .arg("string:")
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status()
                        .is_ok_and(|s| s.success());
                if !shown {
                    let dir = if path.is_file() { path.parent().unwrap_or(&path) } else { &path };
                    let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
                }
            });
        }
    }

    fn apply(&mut self, act: Act) {
        match act {
            Act::Play(pl, t) => {
                self.fail_streak = 0;
                self.play_track(pl, t, 0.0)
            }
            // Cuando una acción tuya cambia de canción, la lista se coloca para que la veas.
            // (Cuando cambia sola porque se acaba la anterior, la lista no se mueve.)
            Act::Toggle => {
                let before = self.now;
                self.toggle();
                if self.now != before {
                    self.center_now();
                }
            }
            Act::Next => {
                self.next(false);
                self.center_now();
            }
            Act::Prev => {
                let before = self.now;
                self.prev();
                if self.now != before {
                    self.center_now();
                }
            }
            Act::Seek(secs) => {
                let (state, _, _) = self.status();
                if state == PlayState::Stopped {
                    if self.now.is_some() {
                        self.resume_pos = Some(secs);
                    }
                } else {
                    self.out_seek(secs);
                }
            }
            Act::Volume(v) => {
                let v = v.clamp(0.0, 1.0);
                if let Some(c) = self.casting() {
                    c.set_volume(v);
                } else {
                    self.cfg.volume = v;
                    self.cfg.muted = false;
                    self.audio.set_volume(v);
                    self.touch_cfg();
                }
            }
            Act::ToggleMute => {
                if let Some(c) = self.casting() {
                    c.set_muted(!c.volume().muted);
                } else {
                    self.cfg.muted = !self.cfg.muted;
                    self.audio.set_volume(if self.cfg.muted { 0.0 } else { self.cfg.volume });
                    self.touch_cfg();
                }
            }
            Act::ToggleShuffle => {
                self.cfg.shuffle = !self.cfg.shuffle;
                self.shuffle_played.clear();
                if let Some(n) = self.now {
                    if let Some(path) = self.path_of(n.pl, n.track) {
                        self.shuffle_played.insert(path);
                    }
                }
                self.touch_cfg();
            }
            Act::CycleRepeat => {
                self.cfg.repeat = match self.cfg.repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                };
                self.touch_cfg();
            }
            Act::View(uid) => self.set_view(uid),
            Act::NewPlaylist => {
                let uid = self.create_playlist(tr("Nueva playlist"));
                self.set_view(uid);
                let text = self.pl(uid).map(|p| p.name.clone()).unwrap_or_default();
                self.rename = Some(Rename { uid, text, fresh: true });
            }
            Act::NewPlaylistWith(from, ids) => {
                let uid = self.create_playlist(tr("Nueva playlist"));
                self.copy_tracks(from, &ids, uid);
                let text = self.pl(uid).map(|p| p.name.clone()).unwrap_or_default();
                self.rename = Some(Rename { uid, text, fresh: true });
            }
            Act::StartRename(uid) => {
                let text = self.pl(uid).map(|p| p.name.clone()).unwrap_or_default();
                self.rename = Some(Rename { uid, text, fresh: true });
            }
            Act::CommitRename => self.commit_rename(),
            Act::CancelRename => self.rename = None,
            Act::AskDelete(uid) => self.confirm_delete = Some(uid),
            Act::Delete(uid) => {
                self.confirm_delete = None;
                self.delete_playlist(uid);
            }
            Act::AddFiles(uid) => self.spawn_dialog(0, uid),
            Act::AddFolder(uid) => self.spawn_dialog(1, uid),
            Act::Import => self.spawn_dialog(2, 0),
            Act::OpenDataFolder => Self::reveal(&self.dir),
            Act::Reveal(p) => Self::reveal(&p),
            Act::RemoveSelected => self.remove_selected(),
            Act::AskRemove => self.ask_remove(),
            Act::Hide(paths) => {
                self.confirm_remove = None;
                self.hide_songs(paths);
            }
            Act::Unhide(path) => {
                self.cfg.lib_hidden.retain(|h| *h != path);
                self.touch_cfg();
                self.rescan_library(false);
            }
            Act::Trash(paths) => {
                self.confirm_remove = None;
                self.trash_songs(paths);
            }
            Act::MoveSelected(to) => self.move_selected(to),
            Act::CopyTo { from, ids, to } => self.copy_tracks(from, &ids, to),
            Act::GotoNow => {
                if let Some(n) = self.now {
                    self.set_view(n.pl);
                    let Some(ti) = self.pl(n.pl).and_then(|p| p.index_of(n.track)) else { return };
                    let mut rows = self.view_rows(n.pl);
                    if n.pl == LIB && !rows.contains(&ti) {
                        // Está fuera de la búsqueda: quitarla para poder enseñarla.
                        self.lib_filter.clear();
                        rows = self.view_rows(n.pl);
                    }
                    if let Some(i) = rows.iter().position(|&r| r == ti) {
                        self.scroll_target = Some(self.centered_offset(i));
                        self.selection.clear();
                        self.selection.insert(n.track);
                        self.anchor = Some(i);
                    }
                }
            }
            Act::LibAddFolder => self.spawn_dialog(3, LIB),
            Act::LibRemoveFolder(i) => {
                if i < self.cfg.lib_folders.len() {
                    self.cfg.lib_folders.remove(i);
                    self.touch_cfg();
                    if self.cfg.lib_folders.is_empty() {
                        self.merge_library(Vec::new(), Vec::new(), false);
                    } else {
                        self.rescan_library(false);
                    }
                }
            }
            Act::LibRescan => self.rescan_library(true),
            Act::LibShuffle => {
                // Con LEDs encendidos, aleatorio sobre la mezcla; si no, sobre lo que se ve en Toda la música.
                let q = self.active_queue(LIB);
                if !q.is_empty() {
                    self.cfg.shuffle = true;
                    self.touch_cfg();
                    self.shuffle_played.clear();
                    self.fail_streak = 0;
                    let (pl, id) = q[self.rand(q.len())];
                    self.play_track(pl, id, 0.0);
                    self.center_now();
                }
            }
            Act::LibSort(sort) => {
                if self.cfg.lib_sort == sort {
                    self.cfg.lib_desc = !self.cfg.lib_desc;
                } else {
                    self.cfg.lib_sort = sort;
                    self.cfg.lib_desc = false;
                }
                self.touch_cfg();
                self.sort_library();
                self.anchor = None;
            }
            Act::LibFolders(show) => self.show_lib_folders = show,
            Act::AddTag(tag) => {
                self.set_view(LIB);
                self.add_lib_tag(tag);
                self.scroll_target = Some(0.0);
            }
            Act::RemoveTag(i) => {
                if i < self.cfg.lib_tags.len() {
                    self.cfg.lib_tags.remove(i);
                    self.touch_cfg();
                }
            }
            Act::ClearTags => {
                self.cfg.lib_tags.clear();
                self.cfg.lib_stars = StarFilter::Any;
                self.lib_filter.clear();
                self.touch_cfg();
            }
            Act::Rate { from, ids, stars } => {
                let want: HashSet<u64> = ids.into_iter().collect();
                let tracks: Vec<Track> = self
                    .pl(from)
                    .map(|p| p.tracks.iter().filter(|t| want.contains(&t.id)).cloned().collect())
                    .unwrap_or_default();
                for t in &tracks {
                    self.ratings.set(t, stars);
                }
                if !tracks.is_empty() {
                    self.save_ratings();
                    if tracks.len() > 1 {
                        let what = if stars == 0 { tr("sin puntuar").to_string() } else { tf!("con {} ★", stars) };
                        self.notify(tf!("{} canciones {}", tracks.len(), what));
                    }
                }
            }
            Act::StarFilter(f) => {
                self.set_view(LIB);
                self.cfg.lib_stars = f;
                self.touch_cfg();
                self.scroll_target = Some(0.0);
            }
            Act::ToggleMix(uid) => {
                // Hasta que no están leídas las playlists no se toca la mezcla guardada.
                if self.loaded {
                    if !self.mix.remove(&uid) {
                        self.mix.insert(uid);
                    }
                    self.save_mix_cfg();
                }
            }
            Act::ClearLoose => self.clear_loose(),
            Act::CastTo(s) => self.cast_to(s),
            Act::CastHere => self.cast_end(true),
            Act::Sync => self.open_sync(),
            Act::SaveLoose => self.save_loose(),
            Act::ToggleLang => {
                i18n::set_english(!i18n::is_english());
                self.cfg.lang = if i18n::is_english() { "en" } else { "es" }.to_string();
                self.library.name = tr("Toda la música").into();
                self.touch_cfg();
            }
            Act::ClearMix => {
                self.mix.clear();
                self.save_mix_cfg();
            }
        }
    }

    /// Desplazamiento de la lista que deja la fila `row` en el centro.
    fn centered_offset(&self, row: usize) -> f32 {
        (row as f32 * ROW_H - self.list_view_h / 2.0 + ROW_H / 2.0).max(0.0)
    }

    /// Coloca la lista para que la canción que suena quede centrada, si está en la lista que se
    /// está viendo. No cambia de lista, ni la selección, ni quita filtros.
    fn center_now(&mut self) {
        let (Some(now), Some(vid)) = (self.now, self.view) else { return };
        let Some(p) = self.pl(vid) else { return };
        let ti = if vid == now.pl {
            p.index_of(now.track)
        } else {
            // Se ve otra lista (la biblioteca mientras suena una mezcla, p. ej.): buscar el mismo archivo.
            self.path_of(now.pl, now.track).and_then(|path| p.tracks.iter().position(|t| t.path == path))
        };
        let Some(ti) = ti else { return };
        let rows = self.view_rows(vid);
        if let Some(i) = rows.iter().position(|&r| r == ti) {
            self.scroll_target = Some(self.centered_offset(i));
        }
    }

    fn ensure_visible(&mut self, idx: usize) {
        let top = idx as f32 * ROW_H;
        let bottom = top + ROW_H;
        if top < self.list_offset {
            self.scroll_target = Some(top);
        } else if bottom > self.list_offset + self.list_view_h {
            self.scroll_target = Some(bottom - self.list_view_h);
        }
    }

    // ------------------------------------------------------------ eventos (también con la ventana minimizada)

    fn process_events(&mut self) {
        // Teclas multimedia, botones de auriculares y controles del sistema. Se aplican aquí
        // mismo (no en la interfaz) para que funcionen también con la ventana minimizada.
        for ev in self.media.events() {
            use souvlaki::{MediaControlEvent as E, SeekDirection};
            let (state, pos, dur) = self.status();
            let clamp = |p: f64| p.clamp(0.0, dur.unwrap_or(f64::MAX));
            let dir = |d: SeekDirection, secs: f64| if matches!(d, SeekDirection::Forward) { pos + secs } else { pos - secs };
            match ev {
                E::Play if state != PlayState::Playing => self.apply(Act::Toggle),
                E::Pause | E::Stop if state == PlayState::Playing => self.apply(Act::Toggle),
                E::Toggle => self.apply(Act::Toggle),
                E::Next => self.apply(Act::Next),
                E::Previous => self.apply(Act::Prev),
                E::SetPosition(p) => self.apply(Act::Seek(clamp(p.0.as_secs_f64()))),
                E::SeekBy(d, by) => self.apply(Act::Seek(clamp(dir(d, by.as_secs_f64())))),
                E::Seek(d) => self.apply(Act::Seek(clamp(dir(d, 5.0)))),
                E::SetVolume(v) => self.apply(Act::Volume(v as f32)),
                E::Raise => {
                    if self.ctx.input(|i| i.viewport().minimized) == Some(true) {
                        self.ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    }
                    self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                E::Quit => self.ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                _ => {}
            }
        }

        let mut evs = self.cast_tick();
        evs.extend(self.audio.events.try_iter());
        for ev in evs {
            match ev {
                Event::Ended { token, pos } if token == self.token => {
                    // Si no sabíamos la duración, ahora sí.
                    if let Some(n) = self.now {
                        if let Some(p) = self.pl_mut(n.pl) {
                            if let Some(t) = p.tracks.iter_mut().find(|t| t.id == n.track) {
                                if t.dur.is_none() && pos > 1.0 {
                                    t.dur = Some(pos);
                                    p.dirty = true;
                                }
                            }
                        }
                    }
                    self.on_end();
                }
                Event::Notice(msg) => self.notify(i18n::dynamic(&msg)),
                Event::Failed { token, msg } if token == self.token => {
                    let title = self.now.and_then(|n| self.track(n)).map(|t| t.title.clone()).unwrap_or_default();
                    if msg.contains("No se encuentra") {
                        if let Some(n) = self.now {
                            if let Some(p) = self.pl_mut(n.pl) {
                                if let Some(t) = p.tracks.iter_mut().find(|t| t.id == n.track) {
                                    t.missing = true;
                                }
                            }
                        }
                    }
                    self.notify(format!("{}: {title}", i18n::dynamic(&msg)));
                    self.fail_streak += 1;
                    let len = match self.now {
                        Some(n) => self.active_queue(n.pl).len(),
                        None => 0,
                    };
                    // Sin salida de audio o con el altavoz sin acceso, las demás fallarían igual.
                    let hopeless = msg.starts_with("No hay salida") || msg.starts_with("El altavoz no llega");
                    if self.fail_streak < len.min(20) && !hopeless {
                        self.next(true);
                    } else {
                        self.fail_streak = 0;
                    }
                }
                _ => {}
            }
        }

        let mut results: HashMap<u64, ScanResult> = HashMap::new();
        while let Ok(batch) = self.scanner.rx.try_recv() {
            self.scan_pending = self.scan_pending.saturating_sub(batch.len());
            for r in batch {
                results.insert(r.id, r);
            }
        }
        if !results.is_empty() {
            self.lists_rev += 1;
            let mut lib_changed = false;
            for p in self.playlists.iter_mut().chain([&mut self.library, &mut self.loose]) {
                let is_lib = p.uid == LIB;
                for t in &mut p.tracks {
                    if let Some(r) = results.get(&t.id) {
                        t.missing = !r.exists;
                        if let Some(m) = &r.meta {
                            if let Some(ti) = &m.title {
                                t.title = ti.clone();
                            }
                            if let Some(a) = &m.artist {
                                t.artist = a.clone();
                            }
                            t.album = m.album.clone().unwrap_or_default();
                            if m.dur.is_some() {
                                t.dur = m.dur;
                            }
                            t.known = true;
                            p.dirty = true;
                            lib_changed |= is_lib;
                        }
                    }
                }
            }
            if lib_changed {
                self.adopt_pending = true;
                self.lib_rev += 1;
                // Reordenar con calma: si llegan muchas etiquetas seguidas, no mover la lista a cada momento.
                if self.cfg.lib_sort != LibSort::Folder && self.lib_needs_sort.is_none() {
                    self.lib_needs_sort = Some(Instant::now());
                }
            }
        }
        // Con todas las etiquetas leídas: las puntuaciones de canciones que han cambiado de nombre
        // o de sitio pasan a su archivo nuevo (una vez por repaso, no en cada tanda).
        if self.adopt_pending && self.scan_pending == 0 && !self.lib_scanning {
            self.adopt_pending = false;
            let moved = self.ratings.adopt(&self.library.tracks) > 0;
            let synced = self.ratings.sync(&self.library.tracks);
            if moved || synced {
                self.save_ratings();
            }
        }
        if let Some(t) = self.lib_needs_sort {
            if t.elapsed() > Duration::from_millis(1500) {
                self.sort_library();
            } else {
                self.ctx.request_repaint_after(Duration::from_millis(1600));
            }
        }

        // La canción que se acaba de soltar en la biblioteca: con todo leído y ordenado, se
        // selecciona y la lista se coloca en ella.
        if self.reveal.is_some() && self.scan_pending == 0 && !self.lib_scanning && self.lib_needs_sort.is_none() {
            let path = self.reveal.take().unwrap_or_default();
            if self.view == Some(LIB) {
                if let Some(ti) = self.library.tracks.iter().position(|t| t.path == path) {
                    let id = self.library.tracks[ti].id;
                    if let Some(i) = self.view_rows(LIB).iter().position(|&r| r == ti) {
                        self.selection.clear();
                        self.selection.insert(id);
                        self.anchor = Some(i);
                        self.scroll_target = Some(self.centered_offset(i));
                    }
                }
            }
        }

        while let Ok(bg) = self.bg_rx.try_recv() {
            match bg {
                Bg::Add { pl, paths, play } => {
                    if paths.is_empty() {
                        self.notify(tr("No se encontraron archivos de audio"));
                    } else {
                        self.add_paths(pl, paths, play);
                    }
                }
                Bg::Import(files) => self.import_playlists(files),
                Bg::LibFolder(dir) => self.add_lib_folder(dir),
                Bg::LibScan { files, offline, manual } => self.merge_library(files, offline, manual),
                Bg::Loose(files) => {
                    if !files.is_empty() {
                        // Si ya suena algo de lo abierto, lo de las carpetas se queda en cola.
                        let play = self.now.is_none_or(|n| n.pl != LOOSE);
                        self.add_loose(files, play);
                    } else if self.loose.tracks.is_empty() {
                        self.notify(tr("No se encontraron archivos de audio"));
                        self.clear_loose();
                    }
                }
                Bg::Loaded(data) => self.apply_loaded(*data, false),
                Bg::Trashed { gone, failed } => self.songs_trashed(gone, failed),
            }
        }

        // Otro Kachiri que se ha abierto nos pasa sus archivos (y se cierra): traer esta ventana al
        // frente y reproducirlos. Si llegan varias tandas seguidas (cinco audios abiertos a la
        // vez son cinco Kachiri), suena el primero y los demás se quedan en la lista.
        // Lo que ya estaba esperando cuando este Kachiri terminó de arrancar con su propio archivo
        // es parte de la misma tanda: se añade sin interrumpir.
        let mut play = if std::mem::take(&mut self.first_drain) && self.now.is_some_and(|n| n.pl == LOOSE) {
            Play::No
        } else {
            Play::UnlessBurst
        };
        while let Ok(paths) = self.open_rx.try_recv() {
            if self.ctx.input(|i| i.viewport().minimized) == Some(true) {
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            }
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            if !paths.is_empty() {
                self.open_paths(paths, play);
                // Lo que llega junto es una sola tanda.
                play = Play::No;
            }
        }

        self.sync_tick();

        // Guardado automático.
        let dir = self.dir.clone();
        let mut err = None;
        for p in self.playlists.iter_mut().filter(|p| p.dirty) {
            self.lists_rev += 1;
            match save_playlist(&dir, p) {
                Ok(()) => {
                    p.dirty = false;
                    if let Some(old) = p.legacy.take() {
                        let _ = std::fs::remove_file(old);
                    }
                }
                Err(e) => {
                    p.dirty = false;
                    err = Some(tf!("No se pudo guardar «{}»: {}", p.name, e));
                }
            }
        }
        if let Some(e) = err {
            self.notify(e);
        }
        // La biblioteca puede ser grande: se guarda como mucho cada 5 s.
        if self.library.dirty {
            if self.lib_saved.elapsed() > Duration::from_secs(5) {
                self.save_library();
            } else {
                self.ctx.request_repaint_after(Duration::from_secs(5));
            }
        }
        // Guardar de vez en cuando por dónde va la canción (por si se apaga el PC con la app abierta).
        if self.pos_saved.elapsed() > Duration::from_secs(30) {
            self.pos_saved = Instant::now();
            let (state, pos, _) = self.status();
            let loose = self.now.is_some_and(|n| n.pl == LOOSE);
            if !loose && state != PlayState::Stopped && (pos - self.cfg.last_pos).abs() > 1.0 {
                self.cfg.last_pos = pos;
                self.touch_cfg();
            }
        }
        if let Some(t) = self.cfg_dirty {
            if t.elapsed() > Duration::from_secs(2) {
                self.cfg.save(&self.cfg_path);
                self.cfg_dirty = None;
            } else {
                self.ctx.request_repaint_after(Duration::from_millis(2100));
            }
        }

        // Contarle al sistema qué suena (solo le llega algo cuando cambia).
        let (state, pos, dur) = self.status();
        let now = self.now.and_then(|n| {
            let p = match n.pl {
                LIB => &self.library,
                LOOSE => &self.loose,
                _ => self.playlists.iter().find(|p| p.uid == n.pl)?,
            };
            p.tracks.iter().find(|t| t.id == n.track)
        });
        let info = now.map(|t| (t.title.as_str(), t.artist.as_str(), t.album.as_str(), dur));
        self.media.update(info, state, pos);
    }

    fn save_ratings(&mut self) {
        if let Err(e) = self.ratings.save() {
            self.notify(tf!("No se pudieron guardar las estrellas: {}", e));
        }
    }

    fn save_library(&mut self) {
        self.lib_saved = Instant::now();
        self.library.dirty = false;
        let path = self.lib_cache_path();
        if self.library.tracks.is_empty() {
            let _ = std::fs::remove_file(path);
        } else if let Err(e) = save_tracks(&path, &self.library.tracks) {
            self.notify(tf!("No se pudo guardar la biblioteca: {}", e));
        }
    }

    // ------------------------------------------------------------ interfaz

    fn keyboard(&mut self, ctx: &egui::Context) {
        // Ctrl+F lleva al buscador de "Toda la música", también desde otra lista.
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            self.acts.push(Act::View(LIB));
            self.focus_search = true;
        }
        if self.rename.is_some()
            || self.confirm_delete.is_some()
            || self.confirm_remove.is_some()
            || self.show_lib_folders
            || self.sync_win.is_some()
            || ctx.egui_wants_keyboard_input()
        {
            return;
        }
        let (state, pos, dur) = self.status();
        let mut acts = Vec::new();
        ctx.input_mut(|i| {
            if i.consume_key(Modifiers::NONE, Key::Space) {
                acts.push(Act::Toggle);
            }
            if i.consume_key(Modifiers::NONE, Key::ArrowRight) && state != PlayState::Stopped {
                acts.push(Act::Seek((pos + 5.0).min(dur.unwrap_or(f64::MAX))));
            }
            if i.consume_key(Modifiers::NONE, Key::ArrowLeft) && state != PlayState::Stopped {
                acts.push(Act::Seek((pos - 5.0).max(0.0)));
            }
            if i.consume_key(Modifiers::CTRL, Key::ArrowRight) {
                acts.push(Act::Next);
            }
            if i.consume_key(Modifiers::CTRL, Key::ArrowLeft) {
                acts.push(Act::Prev);
            }
            if i.consume_key(Modifiers::NONE, Key::Delete) {
                acts.push(if self.view == Some(LIB) { Act::AskRemove } else { Act::RemoveSelected });
            }
        });
        let Some(vid) = self.view else {
            self.acts.extend(acts);
            return;
        };
        // Teclas 0-5: estrellas para las canciones seleccionadas.
        let digit = ctx.input_mut(|i| {
            [Key::Num0, Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5]
                .iter()
                .position(|k| i.consume_key(Modifiers::NONE, *k))
        });
        if let Some(n) = digit {
            let ids: Vec<u64> = self
                .pl(vid)
                .map(|p| p.tracks.iter().filter(|t| self.selection.contains(&t.id)).map(|t| t.id).collect())
                .unwrap_or_default();
            if !ids.is_empty() {
                acts.push(Act::Rate { from: vid, ids, stars: n as u8 });
            }
        }
        let (enter, up, down, all, f2) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::COMMAND, Key::A),
                i.consume_key(Modifiers::NONE, Key::F2),
            )
        });
        if f2 && vid != LIB && vid != LOOSE {
            acts.push(Act::StartRename(vid));
        }
        if enter || up || down || all {
            let rows = self.view_rows(vid);
            let n = rows.len();
            let ids: Vec<u64> = match self.pl(vid) {
                Some(p) => rows.iter().map(|&i| p.tracks[i].id).collect(),
                None => Vec::new(),
            };
            if enter {
                if let Some(id) = ids.iter().find(|id| self.selection.contains(id)) {
                    acts.push(Act::Play(vid, *id));
                }
            }
            if all {
                self.selection = ids.iter().copied().collect();
            }
            if (up || down) && n > 0 {
                let cur = self.anchor.unwrap_or(if down { usize::MAX } else { n });
                let idx = if down {
                    if cur == usize::MAX { 0 } else { (cur + 1).min(n - 1) }
                } else {
                    cur.saturating_sub(1).min(n - 1)
                };
                self.selection.clear();
                self.selection.insert(ids[idx]);
                self.anchor = Some(idx);
                self.ensure_visible(idx);
            }
        }
        self.acts.extend(acts);
    }

    fn player_bar(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        let (state, pos, dur) = self.status();
        let w = rect.width();
        let cw = (w * 0.46).clamp(280.0, 560.0);
        let cx = rect.center().x;
        let center = Rect::from_min_max(pos2(cx - cw / 2.0, rect.top()), pos2(cx + cw / 2.0, rect.bottom()));

        // ---- botones
        let row_y = rect.top() + 28.0;
        let play_r = 19.0;
        let place = |cx: f32, size: f32| -> Rect { Rect::from_center_size(pos2(cx, row_y), vec2(size, size)) };

        let play_rect = place(cx, play_r * 2.0);
        let presp = ui.allocate_rect(play_rect, Sense::click());
        let pr = if presp.hovered() { play_r + 1.0 } else { play_r };
        ui.painter().circle_filled(play_rect.center(), pr, TEXT);
        let icon = if state == PlayState::Playing { Icon::Pause } else { Icon::Play };
        paint_icon(ui.painter(), Rect::from_center_size(play_rect.center(), vec2(18.0, 18.0)), icon, BG_BAR);
        if presp.on_hover_text(if state == PlayState::Playing { tr("Pausa (Espacio)") } else { tr("Reproducir (Espacio)") }).clicked() {
            self.acts.push(Act::Toggle);
        }

        let btn = |ui: &mut egui::Ui, dx: f32, size: f32, icon: Icon, active: bool, tip: &str| -> bool {
            let r = place(cx + dx, size);
            let mut child = ui.new_child(UiBuilder::new().max_rect(r));
            icon_button(&mut child, size, icon, active, tip).clicked()
        };
        if btn(ui, -54.0, 32.0, Icon::Prev, false, tr("Anterior (Ctrl+←)")) {
            self.acts.push(Act::Prev);
        }
        if btn(ui, 54.0, 32.0, Icon::Next, false, tr("Siguiente (Ctrl+→)")) {
            self.acts.push(Act::Next);
        }
        if btn(ui, -104.0, 32.0, Icon::Shuffle, self.cfg.shuffle, tr("Aleatorio")) {
            self.acts.push(Act::ToggleShuffle);
        }
        let (ricon, rtip) = match self.cfg.repeat {
            Repeat::Off => (Icon::Repeat, tr("Repetir: no")),
            Repeat::All => (Icon::Repeat, tr("Repetir: playlist")),
            Repeat::One => (Icon::RepeatOne, tr("Repetir: esta canción")),
        };
        if btn(ui, 104.0, 32.0, ricon, self.cfg.repeat != Repeat::Off, rtip) {
            self.acts.push(Act::CycleRepeat);
        }

        // ---- barra de progreso
        let bar_y = rect.top() + 62.0;
        let time_w = 46.0;
        let bar_w = cw - 2.0 * time_w - 16.0;
        let frac = match dur {
            Some(d) if d > 0.0 => (pos / d) as f32,
            _ => 0.0,
        };
        let shown_pos = match (self.seek_preview, dur) {
            (Some(f), Some(d)) => f as f64 * d,
            _ => pos,
        };
        let has_track = self.now.is_some();
        text_at(
            ui,
            pos2(center.left() + time_w, bar_y),
            Align2::RIGHT_CENTER,
            &if has_track { fmt_time(shown_pos) } else { "0:00".into() },
            font(12.0),
            DIM,
            time_w,
        );
        text_at(
            ui,
            pos2(center.right() - time_w, bar_y),
            Align2::LEFT_CENTER,
            &dur.map(fmt_time).unwrap_or_else(|| if has_track { "–:––".into() } else { "0:00".into() }),
            font(12.0),
            DIM,
            time_w,
        );
        let bar_rect = Rect::from_center_size(pos2(cx, bar_y), vec2(bar_w, 16.0));
        let mut child = ui.new_child(UiBuilder::new().max_rect(bar_rect));
        let (resp, touched) = bar(&mut child, bar_w, frac, self.seek_preview);
        if let (Some(f), Some(d)) = (touched, dur) {
            if resp.drag_stopped() || resp.clicked() {
                self.seek_preview = None;
                self.acts.push(Act::Seek(f as f64 * d));
            } else {
                self.seek_preview = Some(f);
            }
        } else if !resp.dragged() {
            self.seek_preview = None;
        }
        if let Some(d) = dur {
            if resp.hovered() && !resp.dragged() {
                if let Some(p) = resp.hover_pos() {
                    let f = ((p.x - bar_rect.left()) / bar_rect.width()).clamp(0.0, 1.0);
                    resp.on_hover_text_at_pointer(fmt_time(f as f64 * d));
                }
            }
        }

        // ---- ahora suena (izquierda)
        let left_w = (center.left() - rect.left() - 32.0).max(0.0);
        if left_w > 60.0 {
            if let Some(t) = self.now.and_then(|n| self.track(n)).cloned() {
                let area = Rect::from_min_size(pos2(rect.left() + 16.0, rect.top() + 18.0), vec2(left_w, 46.0));
                let r = ui.allocate_rect(area, Sense::click());
                let hovered = r.hovered();
                let title_c = if hovered { ACCENT } else { TEXT };
                text_at(ui, area.left_top() + vec2(0.0, 6.0), Align2::LEFT_TOP, &t.title, font_strong(14.0), title_c, left_w);
                let sub = if t.artist.is_empty() { self.now.and_then(|n| self.pl(n.pl)).map(|p| p.name.clone()).unwrap_or_default() } else { t.artist.clone() };
                text_at(ui, area.left_top() + vec2(0.0, 27.0), Align2::LEFT_TOP, &sub, font(12.5), DIM, left_w);
                if r.on_hover_text(tr("Ir a la canción")).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.acts.push(Act::GotoNow);
                }
                // Estrellas de la canción que suena: se puede puntuar sin buscarla.
                if let Some(n) = self.now {
                    let rating = self.ratings.get(&t.path);
                    let step = 14.0;
                    let first = area.left_top() + vec2(6.0, 53.0);
                    let srect = Rect::from_min_max(first - vec2(7.0, 8.0), first + vec2(4.0 * step + 7.0, 8.0));
                    let sresp = ui.interact(srect, Id::unique("now_stars"), Sense::click());
                    let hover_n = if sresp.hovered() {
                        ui.input(|i| i.pointer.hover_pos())
                            .map(|p| (((p.x - first.x + step / 2.0) / step).floor() as i32 + 1).clamp(1, 5) as u8)
                    } else {
                        None
                    };
                    let fill = if hover_n.is_some() { ACCENT } else { STAR_ON };
                    stars_row(ui.painter(), first, step, STAR_R, hover_n.unwrap_or(rating), fill, Some(STAR_OFF));
                    if let Some(h) = hover_n {
                        let tip = if h == rating { tr("Clic para quitar las estrellas").to_string() } else if h == 1 { tr("1 estrella").to_string() } else { tf!("{} estrellas", h) };
                        if sresp.on_hover_text(tip).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            self.acts.push(Act::Rate { from: n.pl, ids: vec![n.track], stars: if h == rating { 0 } else { h } });
                        }
                    }
                }
            } else {
                text_at(ui, pos2(rect.left() + 16.0, rect.center().y), Align2::LEFT_CENTER, tr("Nada sonando"), font(13.0), FAINT, left_w);
            }
        }

        // ---- volumen (derecha)
        let right_w = rect.right() - center.right() - 24.0;
        if right_w > 110.0 {
            let vol_w = (right_w - 78.0).min(110.0);
            let vy = rect.center().y;
            let bar_r = Rect::from_min_size(pos2(rect.right() - 18.0 - vol_w, vy - 8.0), vec2(vol_w, 16.0));
            let icon_r = Rect::from_center_size(pos2(bar_r.left() - 20.0, vy), vec2(30.0, 30.0));
            let (level, muted) = self.out_volume();
            let vol = if muted { 0.0 } else { level };
            let vicon = if vol <= 0.0 {
                Icon::Muted
            } else {
                Icon::Volume(if vol < 0.34 { 0 } else if vol < 0.67 { 1 } else { 2 })
            };
            let mut child = ui.new_child(UiBuilder::new().max_rect(icon_r));
            if icon_button(&mut child, 30.0, vicon, false, if muted { tr("Activar sonido") } else { tr("Silenciar") }).clicked() {
                self.acts.push(Act::ToggleMute);
            }
            let mut child = ui.new_child(UiBuilder::new().max_rect(bar_r));
            let (resp, touched) = bar(&mut child, vol_w, vol, None);
            if let Some(f) = touched {
                self.acts.push(Act::Volume(f));
            }
            if resp.hovered() {
                let dy = ui.input(|i| i.smooth_scroll_delta.y);
                if dy != 0.0 {
                    self.acts.push(Act::Volume(vol + dy * 0.001));
                }
            }
            resp.on_hover_text(tf!("Volumen {} %", format!("{:.0}", vol * 100.0)));
            self.cast_button(ui, Rect::from_center_size(pos2(icon_r.left() - 18.0, vy), vec2(30.0, 30.0)), bar_r);
        }

        if state == PlayState::Playing {
            // Redibujar solo cuando cambia el segundo del contador: ~1 vez por segundo.
            let wait = (1.0 - pos.fract()).clamp(0.05, 1.0) + 0.02;
            ui.ctx().request_repaint_after(Duration::from_secs_f64(wait));
        }
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        // Pie fijo con acciones secundarias.
        let mix_info = if self.mix.is_empty() { None } else { Some((self.mix.len(), self.mix_len())) };
        egui::Panel::bottom("side_foot")
            .frame(Frame::NONE.inner_margin(Margin { left: 0, right: 0, top: 6, bottom: 10 }))
            .show_separator_line(false)
            .show(ui, |ui| {
                // Resumen de la mezcla (listas con el LED encendido).
                if let Some((lists, songs)) = mix_info {
                    Frame::NONE
                        .fill(ACCENT.linear_multiply(0.07))
                        .stroke(Stroke::new(1.0, ACCENT.linear_multiply(0.35)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 4.0;
                            let l = if lists == 1 { tr("1 lista").to_string() } else { tf!("{} listas", lists) };
                            ui.label(egui::RichText::new(tf!("MEZCLA · {}", l)).size(11.0).color(ACCENT).extra_letter_spacing(1.0));
                            let c = if songs == 1 { tr("1 canción").to_string() } else { tf!("{} canciones", songs) };
                            ui.label(egui::RichText::new(c).size(12.5).color(DIM));
                            ui.horizontal(|ui| {
                                if pill_button(ui, Icon::Shuffle, tr("Aleatorio")).on_hover_text(tr("Reproducir la mezcla en aleatorio")).clicked() {
                                    self.acts.push(Act::LibShuffle);
                                }
                                let r = ui.add(egui::Label::new(egui::RichText::new(tr("Apagar")).size(12.5).color(FAINT)).sense(Sense::click()));
                                if r.hovered() {
                                    ui.painter().text(r.rect.left_center(), Align2::LEFT_CENTER, tr("Apagar"), font(12.5), TEXT);
                                }
                                if r.on_hover_text(tr("Apagar todos los LEDs")).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    self.acts.push(Act::ClearMix);
                                }
                            });
                        });
                    ui.add_space(10.0);
                }
                ui.spacing_mut().item_spacing.y = 2.0;
                // Con un móvil conectado, su nombre: se ve de un vistazo que ya está listo.
                let phones = self.phones.list();
                let sync = match phones.as_slice() {
                    [one] => tf!("Sincronizar con {}", one.name),
                    _ => tr("Sincronizar con el móvil…").to_string(),
                };
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click());
                let c = match (resp.hovered(), phones.is_empty()) {
                    (true, _) => TEXT,
                    (false, false) => DIM,
                    (false, true) => FAINT,
                };
                let icon_w = if phones.is_empty() { 0.0 } else { 18.0 };
                if icon_w > 0.0 {
                    paint_icon(ui.painter(), Rect::from_center_size(pos2(r.left() + 6.0, r.center().y), vec2(13.0, 13.0)), Icon::Phone, ACCENT);
                }
                text_at(ui, pos2(r.left() + icon_w, r.center().y), Align2::LEFT_CENTER, &sync, font(12.5), c, r.width() - icon_w);
                if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.acts.push(Act::Sync);
                }
                // El último cambia el idioma: se muestra el nombre del otro, en su propio idioma.
                let other_lang = if i18n::is_english() { "Español" } else { "English" };
                for (label, act) in [(tr("Importar playlist…"), 0), (tr("Abrir carpeta de playlists"), 1), (other_lang, 2)] {
                    let r = ui.add(egui::Label::new(egui::RichText::new(label).size(12.5).color(FAINT)).sense(Sense::click()));
                    let r = r.on_hover_cursor(CursorIcon::PointingHand);
                    if r.hovered() {
                        ui.painter().text(r.rect.left_center(), Align2::LEFT_CENTER, label, font(12.5), DIM);
                    }
                    if r.clicked() {
                        self.acts.push(match act {
                            0 => Act::Import,
                            1 => Act::OpenDataFolder,
                            _ => Act::ToggleLang,
                        });
                    }
                }
            });

        // Marca
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
        eq_bars(ui.painter(), pos2(r.left() + 12.0, r.center().y - 1.0), ACCENT);
        ui.painter().text(pos2(r.left() + 26.0, r.center().y), Align2::LEFT_CENTER, APP_NAME, font_strong(17.0), TEXT);
        ui.add_space(10.0);

        let drag_payload = egui::DragAndDrop::payload::<DragTracks>(ui.ctx());
        let playing_pl = self.now.map(|n| n.pl);
        let (state, _, _) = self.status();

        // Abierto ahora: lo que se ha abierto con Kachiri sin estar en la biblioteca. Va arriba del
        // todo, con el nombre del archivo, y deja claro que es temporal.
        if !self.loose.tracks.is_empty() || self.view == Some(LOOSE) {
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(tr("ABIERTO AHORA")).size(11.0).color(ACCENT).extra_letter_spacing(1.2));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, 22.0, Icon::Close, false, tr("Cerrarlo (no borra nada del disco)")).clicked() {
                        self.acts.push(Act::ClearLoose);
                    }
                });
            });
            ui.add_space(4.0);
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
            let selected = self.view == Some(LOOSE);
            let bg = if selected {
                SELECTED
            } else if resp.hovered() {
                HOVER
            } else {
                Color32::TRANSPARENT
            };
            ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
            let is_playing = playing_pl == Some(LOOSE) && state != PlayState::Stopped;
            let name_c = if is_playing { ACCENT } else if selected { TEXT } else { DIM };
            let right_pad = if is_playing { 26.0 } else { 8.0 };
            text_at(
                ui,
                pos2(rect.left() + 12.0, rect.center().y),
                Align2::LEFT_CENTER,
                &self.loose.name,
                font(14.0),
                name_c,
                rect.width() - 12.0 - right_pad,
            );
            if is_playing {
                eq_bars(ui.painter(), pos2(rect.right() - 14.0, rect.center().y), ACCENT);
            }
            let name = self.loose.name.clone();
            let resp = resp.on_hover_text(tf!("{}\nNo está en tu biblioteca ni en una playlist: se quita al cerrar Kachiri.\nClic derecho para guardarlo como playlist.", name));
            if resp.clicked() {
                self.acts.push(Act::View(LOOSE));
            }
            resp.context_menu(|ui| {
                ui.set_min_width(190.0);
                if ui.button(tr("Guardar como playlist…")).clicked() {
                    self.acts.push(Act::SaveLoose);
                    ui.close();
                }
                if ui.button(tr("Cerrar")).clicked() {
                    self.acts.push(Act::ClearLoose);
                    ui.close();
                }
            });
            // En una ventana muy baja, ese sitio lo necesitan las playlists.
            if ui.available_height() > 260.0 {
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.label(egui::RichText::new(tr("Temporal: se quita al cerrar")).size(11.5).color(FAINT));
                });
            }
            ui.add_space(14.0);
        }

        // Biblioteca
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            ui.label(egui::RichText::new(tr("BIBLIOTECA")).size(11.0).color(FAINT).extra_letter_spacing(1.2));
        });
        ui.add_space(4.0);
        {
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
            let selected = self.view == Some(LIB);
            let bg = if selected {
                SELECTED
            } else if resp.hovered() {
                HOVER
            } else {
                Color32::TRANSPARENT
            };
            ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
            let is_playing = playing_pl == Some(LIB) && state != PlayState::Stopped;
            let name_c = if is_playing { ACCENT } else if selected { TEXT } else { DIM };
            let count_txt = if self.lib_scanning && self.library.tracks.is_empty() {
                "…".to_string()
            } else {
                self.library.tracks.len().to_string()
            };
            let cg = galley(ui, &count_txt, font(11.5), FAINT, 60.0);
            let right_pad = cg.size().x + 14.0 + if is_playing { 18.0 } else { 0.0 };
            if led(ui, rect, Id::unique(("led", LIB)), self.mix.contains(&LIB)).clicked() {
                self.acts.push(Act::ToggleMix(LIB));
            }
            text_at(
                ui,
                pos2(rect.left() + 28.0, rect.center().y),
                Align2::LEFT_CENTER,
                tr("Toda la música"),
                font(14.0),
                name_c,
                rect.width() - 28.0 - right_pad,
            );
            ui.painter().galley(pos2(rect.right() - 10.0 - cg.size().x, rect.center().y - cg.size().y / 2.0), cg, FAINT);
            if is_playing {
                eq_bars(ui.painter(), pos2(rect.right() - right_pad + 10.0, rect.center().y), ACCENT);
            }
            if resp.clicked() {
                self.acts.push(Act::View(LIB));
            }
        }
        ui.add_space(14.0);

        // Cabecera de sección
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            ui.label(egui::RichText::new("PLAYLISTS").size(11.0).color(FAINT).extra_letter_spacing(1.2));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, 22.0, Icon::Plus, false, tr("Nueva playlist")).clicked() {
                    self.acts.push(Act::NewPlaylist);
                }
            });
        });
        ui.add_space(4.0);

        egui::ScrollArea::vertical().id_salt("side_scroll").auto_shrink([false, false]).min_scrolled_height(0.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let rows: Vec<(u64, String, usize)> = self.playlists.iter().map(|p| (p.uid, p.name.clone(), p.tracks.len())).collect();
            if rows.is_empty() {
                ui.add_space(8.0);
                ui.label(egui::RichText::new(tr("Aún no hay playlists.\nPulsa + para crear una.")).size(12.5).color(FAINT));
            }
            for (uid, name, count) in rows {
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
                let selected = self.view == Some(uid);
                let is_drop_target = drag_payload.as_ref().is_some_and(|d| d.from != uid) && resp.contains_pointer();

                if let Some(ren) = self.rename.as_mut().filter(|r| r.uid == uid) {
                    ui.painter().rect_filled(rect, CornerRadius::same(6), SELECTED);
                    let id = Id::unique(("rename", uid));
                    let mut child = ui.new_child(UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 4.0))));
                    let out = egui::TextEdit::singleline(&mut ren.text)
                        .id(id)
                        .font(font(14.0))
                        .margin(Margin::symmetric(6, 3))
                        .desired_width(rect.width() - 12.0)
                        .show(&mut child);
                    if ren.fresh {
                        ren.fresh = false;
                        let mut st = out.state;
                        let n = ren.text.chars().count();
                        st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(n),
                        )));
                        st.store(ui.ctx(), id);
                        out.response.request_focus();
                    } else if out.response.lost_focus() {
                        if ui.input(|i| i.key_pressed(Key::Escape)) {
                            self.acts.push(Act::CancelRename);
                        } else {
                            self.acts.push(Act::CommitRename);
                        }
                    }
                    continue;
                }

                let bg = if is_drop_target {
                    ACCENT.linear_multiply(0.18)
                } else if selected {
                    SELECTED
                } else if resp.hovered() {
                    HOVER
                } else {
                    Color32::TRANSPARENT
                };
                ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
                if is_drop_target {
                    ui.painter().rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, ACCENT), egui::StrokeKind::Inside);
                }
                let is_playing = playing_pl == Some(uid) && state != PlayState::Stopped;
                let count_txt = count.to_string();
                let cg = galley(ui, &count_txt, font(11.5), FAINT, 60.0);
                let right_pad = cg.size().x + 14.0 + if is_playing { 18.0 } else { 0.0 };
                let name_c = if is_playing { ACCENT } else if selected { TEXT } else { DIM };
                if led(ui, rect, Id::unique(("led", uid)), self.mix.contains(&uid)).clicked() {
                    self.acts.push(Act::ToggleMix(uid));
                }
                text_at(
                    ui,
                    pos2(rect.left() + 28.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    &name,
                    font(14.0),
                    name_c,
                    rect.width() - 28.0 - right_pad,
                );
                ui.painter().galley(pos2(rect.right() - 10.0 - cg.size().x, rect.center().y - cg.size().y / 2.0), cg, FAINT);
                if is_playing {
                    eq_bars(ui.painter(), pos2(rect.right() - right_pad + 10.0, rect.center().y), ACCENT);
                }

                if let Some(p) = resp.dnd_release_payload::<DragTracks>() {
                    if p.from != uid {
                        self.acts.push(Act::CopyTo { from: p.from, ids: p.ids.clone(), to: uid });
                    }
                }
                if resp.clicked() {
                    self.acts.push(Act::View(uid));
                }
                if resp.double_clicked() {
                    self.acts.push(Act::StartRename(uid));
                }
                resp.context_menu(|ui| {
                    if ui.button(tr("Renombrar")).clicked() {
                        self.acts.push(Act::StartRename(uid));
                        ui.close();
                    }
                    if ui.button(tr("Mostrar archivo")).clicked() {
                        self.acts.push(Act::Reveal(playlist_path(&self.dir, &name)));
                        ui.close();
                    }
                    ui.separator();
                    if ui.button(egui::RichText::new(tr("Eliminar…")).color(DANGER)).clicked() {
                        self.acts.push(Act::AskDelete(uid));
                        ui.close();
                    }
                });
            }
        });
    }

    fn tracklist(&mut self, ui: &mut egui::Ui) {
        let Some(vid) = self.view.filter(|v| self.pl(*v).is_some()) else {
            ui.add_space(ui.available_height() * 0.3);
            ui.vertical_centered(|ui| {
                ui.label(egui::RichText::new(tr("Sin playlists")).font(font_strong(20.0)).color(TEXT));
                ui.add_space(4.0);
                ui.label(egui::RichText::new(tr("Crea una o arrastra canciones a la ventana.")).color(DIM));
                ui.add_space(14.0);
                if pill_button(ui, Icon::Plus, tr("Nueva playlist")).clicked() {
                    self.acts.push(Act::NewPlaylist);
                }
            });
            return;
        };
        let is_lib = vid == LIB;
        let is_loose = vid == LOOSE;
        // Sin carpeta de música todavía: en vez de una lista vacía, explicar el primer paso.
        if is_lib && self.loaded && self.cfg.lib_folders.is_empty() && self.library.tracks.is_empty() {
            self.welcome(ui);
            return;
        }

        let (name, count, total, unknown) = {
            let p = self.pl(vid).unwrap();
            (p.name.clone(), p.tracks.len(), p.total_secs(), p.tracks.iter().any(|t| t.dur.is_none()))
        };

        // ---- cabecera
        let avail = ui.available_width();
        let compact = avail < 560.0;
        let buttons_w = match (compact, is_lib, is_loose) {
            (true, true, _) => 112.0,
            (true, ..) => 76.0,
            (false, true, _) => 372.0,
            (false, _, true) => 300.0,
            (false, ..) => 206.0,
        };
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(vec2((avail - buttons_w - 16.0).max(60.0), 50.0), Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add(egui::Label::new(egui::RichText::new(&name).font(font_strong(22.0)).color(TEXT)).truncate());
                let canc = if count == 1 { tr("1 canción").to_string() } else { tf!("{} canciones", count) };
                let dur = if count == 0 { String::new() } else { format!(" · {}{}", if unknown { "≈ " } else { "" }, fmt_total(total)) };
                let extra = if is_lib && self.lib_scanning {
                    tr(" · buscando…")
                } else if is_loose {
                    tr(" · temporal: se quita al cerrar Kachiri")
                } else {
                    ""
                };
                ui.add(egui::Label::new(egui::RichText::new(format!("{canc}{dur}{extra}")).size(12.5).color(DIM)).truncate());
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if is_lib {
                    let (l1, l2) = if compact { ("", "") } else { (tr("Aleatorio"), tr("Carpetas")) };
                    let r = pill_button(ui, Icon::Shuffle, l1).on_hover_text(tr("Reproducir en aleatorio (lo que se ve en la lista)"));
                    if r.clicked() {
                        self.acts.push(Act::LibShuffle);
                    }
                    if pill_button(ui, Icon::Folder, l2).on_hover_text(tr("Elegir qué carpetas forman tu biblioteca")).clicked() {
                        self.acts.push(Act::LibFolders(true));
                    }
                    // Filtro por estrellas
                    let sf = self.cfg.lib_stars;
                    let label = match sf {
                        StarFilter::Any => tr("Estrellas").to_string(),
                        StarFilter::AtLeast(n) => tf!("{} o más", n),
                        StarFilter::Exactly(n) => tf!("Solo {}", n),
                        StarFilter::Unrated => tr("Sin estrellas").to_string(),
                    };
                    let r = pill_button(ui, Icon::Star, if compact { "" } else { &label })
                        .on_hover_text(tr("Ver solo canciones con ciertas estrellas"));
                    egui::Popup::menu(&r).show(|ui| {
                        let mut pick = |ui: &mut egui::Ui, n: u8, text: &str, f: StarFilter| {
                            if star_menu_item(ui, n, text, sf == f).clicked() {
                                self.acts.push(Act::StarFilter(f));
                                ui.close();
                            }
                        };
                        pick(ui, 0, tr("Todas las canciones"), StarFilter::Any);
                        ui.separator();
                        for n in (1..=4).rev() {
                            pick(ui, n, tr("o más"), StarFilter::AtLeast(n));
                        }
                        ui.separator();
                        for n in (1..=5).rev() {
                            pick(ui, n, tr("exactamente"), StarFilter::Exactly(n));
                        }
                        ui.separator();
                        pick(ui, 0, tr("Sin estrellas"), StarFilter::Unrated);
                    });
                } else if is_loose {
                    let (l1, l2) = if compact { ("", "") } else { (tr("Cerrar"), tr("Guardar como playlist")) };
                    if pill_button(ui, Icon::Close, l1).on_hover_text(tr("Quitar de Kachiri lo abierto ahora (no borra nada del disco)")).clicked() {
                        self.acts.push(Act::ClearLoose);
                    }
                    let r = pill_button(ui, Icon::Plus, l2)
                        .on_hover_text(tr("Guardarlo como una playlist normal, con el nombre que quieras, para que no se pierda al cerrar"));
                    if r.clicked() {
                        self.acts.push(Act::SaveLoose);
                    }
                } else {
                    let (l1, l2) = if compact { ("", "") } else { (tr("Archivos"), tr("Carpeta")) };
                    if pill_button(ui, Icon::Plus, l1).on_hover_text(tr("Añadir canciones")).clicked() {
                        self.acts.push(Act::AddFiles(vid));
                    }
                    if pill_button(ui, Icon::Folder, l2).on_hover_text(tr("Añadir una carpeta entera")).clicked() {
                        self.acts.push(Act::AddFolder(vid));
                    }
                }
            });
        });
        ui.add_space(if is_lib { 8.0 } else { 12.0 });

        // ---- buscador con etiquetas (solo en Toda la música)
        if is_lib && count > 0 {
            self.search_bar(ui);
            ui.add_space(10.0);
        }
        let rows = self.view_rows(vid);
        let shown = rows.len();

        let full_w = ui.available_width();
        // Columnas según el ancho: título · artista · álbum, y se van quitando si no caben.
        let ncols = if full_w > 760.0 { 3 } else if full_w > 560.0 { 2 } else { 1 };
        let wide = ncols >= 2;
        let idx_w = 44.0;
        let dur_w = 58.0;
        // Columna de estrellas, a la izquierda de la duración.
        let stars_w = 80.0;
        let star_step = 14.0;
        let star_x = full_w - dur_w - stars_w + 9.5; // centro de la primera estrella
        let flex = full_w - idx_w - dur_w - stars_w - 8.0;
        let title_w = match ncols {
            3 => flex * 0.42,
            2 => flex * 0.56,
            _ => flex,
        };
        let artist_x = idx_w + title_w + 12.0;
        let artist_w = if ncols == 3 { flex * 0.29 - 14.0 } else { flex - title_w - 16.0 };
        let album_x = artist_x + artist_w + 14.0;
        let album_w = flex - title_w - artist_w - 30.0;

        // ---- cabecera de columnas (en la biblioteca, al pulsarlas se ordena)
        let (hr, _) = ui.allocate_exact_size(vec2(full_w, 22.0), Sense::hover());
        let hf = font(11.0);
        let mut cols: Vec<(&str, Option<LibSort>, Pos2, Align2)> = vec![
            ("#", Some(LibSort::Folder), pos2(hr.left() + idx_w - 14.0, hr.center().y), Align2::RIGHT_CENTER),
            (tr("TÍTULO"), Some(LibSort::Title), pos2(hr.left() + idx_w, hr.center().y), Align2::LEFT_CENTER),
            (tr("DURACIÓN"), Some(LibSort::Duration), pos2(hr.right() - 12.0, hr.center().y), Align2::RIGHT_CENTER),
        ];
        if ncols == 3 {
            cols.push((tr("ÁLBUM"), Some(LibSort::Album), pos2(hr.left() + album_x, hr.center().y), Align2::LEFT_CENTER));
        }
        if wide {
            cols.push((tr("ARTISTA"), Some(LibSort::Artist), pos2(hr.left() + artist_x, hr.center().y), Align2::LEFT_CENTER));
        }
        for (label, sort, pos, align) in cols {
            let g = ui.painter().layout_no_wrap(label.to_owned(), hf.clone(), FAINT);
            let r = align.anchor_size(pos, g.size()).expand2(vec2(4.0, 3.0));
            if !is_lib {
                ui.painter().galley(r.min + vec2(4.0, 3.0), g, FAINT);
                continue;
            }
            let sort = sort.unwrap();
            let resp = ui.interact(r, Id::unique(("sort", label)), Sense::click());
            let active = self.cfg.lib_sort == sort;
            let c = if active { ACCENT } else if resp.hovered() { TEXT } else { FAINT };
            ui.painter().galley(r.min + vec2(4.0, 3.0), g, c);
            if active {
                // Flechita de orden
                let x = if align == Align2::RIGHT_CENTER { r.left() - 6.0 } else { r.right() + 5.0 };
                let y = r.center().y;
                let d = if self.cfg.lib_desc { 1.0 } else { -1.0 };
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![pos2(x - 3.5, y - 1.8 * d), pos2(x + 3.5, y - 1.8 * d), pos2(x, y + 2.2 * d)],
                    ACCENT,
                    Stroke::NONE,
                ));
            }
            let tip = match sort {
                LibSort::Folder => tr("Ordenar por carpetas"),
                LibSort::Title => tr("Ordenar por título"),
                LibSort::Artist => tr("Ordenar por artista"),
                LibSort::Album => tr("Ordenar por álbum"),
                LibSort::Duration => tr("Ordenar por duración"),
                LibSort::Rating => tr("Ordenar por estrellas"),
            };
            if resp.on_hover_text(tip).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                self.acts.push(Act::LibSort(sort));
            }
        }
        {
            // Cabecera de la columna de estrellas (en la biblioteca, ordena por estrellas).
            let c = pos2(hr.left() + star_x + 2.0 * star_step, hr.center().y);
            let r = Rect::from_center_size(c, vec2(18.0, 18.0));
            let active = is_lib && self.cfg.lib_sort == LibSort::Rating;
            if is_lib {
                let resp = ui.interact(r, Id::unique("sort_stars"), Sense::click());
                let col = if active { ACCENT } else if resp.hovered() { TEXT } else { FAINT };
                star(ui.painter(), c, STAR_R, col);
                if resp.on_hover_text(tr("Ordenar por estrellas")).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.acts.push(Act::LibSort(LibSort::Rating));
                }
            } else {
                star(ui.painter(), c, STAR_R, FAINT);
            }
        }
        ui.painter().hline(hr.x_range(), hr.bottom() + 2.0, Stroke::new(1.0, LINE));
        ui.add_space(6.0);

        if shown == 0 {
            ui.add_space(ui.available_height() * 0.22);
            ui.vertical_centered(|ui| {
                if is_loose {
                    ui.label(egui::RichText::new(tr("Abriendo…")).font(font_strong(17.0)).color(TEXT));
                } else if !is_lib {
                    ui.label(egui::RichText::new(tr("Playlist vacía")).font(font_strong(17.0)).color(TEXT));
                    ui.add_space(2.0);
                    ui.label(egui::RichText::new(tr("Arrastra canciones o carpetas aquí, o usa los botones de arriba.")).color(DIM));
                } else if !self.loaded {
                    ui.label(egui::RichText::new(tr("Cargando tu música…")).font(font_strong(17.0)).color(TEXT));
                } else if self.lib_scanning && count == 0 {
                    ui.label(egui::RichText::new(tr("Buscando canciones…")).font(font_strong(17.0)).color(TEXT));
                } else if count == 0 {
                    ui.label(egui::RichText::new(tr("No hay canciones en esas carpetas")).font(font_strong(17.0)).color(TEXT));
                    ui.add_space(14.0);
                    if pill_button(ui, Icon::Folder, tr("Carpetas")).clicked() {
                        self.acts.push(Act::LibFolders(true));
                    }
                } else {
                    let what = if self.lib_filter.trim().is_empty() {
                        tr("Ninguna canción cumple los filtros").to_string()
                    } else {
                        tf!("Nada coincide con «{}»", self.lib_filter.trim())
                    };
                    ui.label(
                        egui::RichText::new(what)
                            .font(font_strong(16.0))
                            .color(TEXT),
                    );
                }
            });
            return;
        }

        let (state, _, _) = self.status();
        let now = self.now;
        // Reordenar arrastrando solo en playlists (la biblioteca sigue el orden elegido arriba).
        let payload = egui::DragAndDrop::payload::<DragTracks>(ui.ctx()).filter(|d| d.from == vid && !is_lib);
        let mut drop_line: Option<f32> = None;
        let mut drop_to: Option<usize> = None;
        let mut released_at: Option<usize> = None;

        ui.spacing_mut().item_spacing.y = 0.0;
        let mut sa = egui::ScrollArea::vertical().id_salt(("tracks", vid)).auto_shrink([false, false]);
        if let Some(t) = self.scroll_target.take() {
            sa = sa.vertical_scroll_offset(t);
        }
        let out = sa.show_rows(ui, ROW_H, shown, |ui, range| {
            let pl = match vid {
                LIB => &self.library,
                LOOSE => &self.loose,
                _ => self.playlists.iter().find(|p| p.uid == vid).unwrap(),
            };
            let clip = ui.clip_rect();
            for ri in range {
                let i = rows[ri];
                let t = &pl.tracks[i];
                let (rect, resp) = ui.allocate_exact_size(vec2(full_w, ROW_H), Sense::click_and_drag());
                // Estrellas: zona propia encima de la fila (un clic puntúa, no selecciona ni reproduce).
                let first_star = pos2(rect.left() + star_x, rect.center().y);
                let srect = Rect::from_min_max(
                    pos2(first_star.x - 7.0, rect.top()),
                    pos2(first_star.x + 4.0 * star_step + 7.0, rect.bottom()),
                );
                let sresp = ui.interact(srect, Id::unique(("stars", vid, t.id)), Sense::click());
                let rating = self.ratings.get(&t.path);
                let row_hot = (resp.hovered() || sresp.hovered()) && payload.is_none();
                let selected = self.selection.contains(&t.id);
                let is_now = now.is_some_and(|n| n.pl == vid && n.track == t.id);
                let bg = if selected {
                    SELECTED
                } else if row_hot {
                    HOVER
                } else {
                    Color32::TRANSPARENT
                };
                if bg != Color32::TRANSPARENT {
                    ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
                }
                let cy = rect.center().y;
                if is_now {
                    let c = if state == PlayState::Playing { ACCENT } else { DIM };
                    eq_bars(ui.painter(), pos2(rect.left() + idx_w - 20.0, cy), c);
                } else {
                    ui.painter().text(
                        pos2(rect.left() + idx_w - 14.0, cy),
                        Align2::RIGHT_CENTER,
                        (ri + 1).to_string(),
                        font(12.5),
                        FAINT,
                    );
                }
                let title_c = if t.missing {
                    FAINT
                } else if is_now {
                    ACCENT
                } else {
                    TEXT
                };
                let title_txt = if t.missing { tf!("{}  (no encontrado)", t.title) } else { t.title.clone() };
                if wide {
                    text_at(ui, pos2(rect.left() + idx_w, cy), Align2::LEFT_CENTER, &title_txt, font(14.0), title_c, title_w);
                    text_at(ui, pos2(rect.left() + artist_x, cy), Align2::LEFT_CENTER, &t.artist, font(13.5), DIM, artist_w);
                    if ncols == 3 {
                        text_at(ui, pos2(rect.left() + album_x, cy), Align2::LEFT_CENTER, &t.album, font(13.5), DIM, album_w);
                    }
                } else {
                    let s = if t.artist.is_empty() { title_txt } else { format!("{title_txt}  ·  {}", t.artist) };
                    text_at(ui, pos2(rect.left() + idx_w, cy), Align2::LEFT_CENTER, &s, font(14.0), title_c, title_w);
                }
                let d = t.dur.map(fmt_time).unwrap_or_default();
                ui.painter().text(pos2(rect.right() - 12.0, cy), Align2::RIGHT_CENTER, d, font(12.5), DIM);

                let hover_n = if sresp.hovered() {
                    ui.input(|i| i.pointer.hover_pos())
                        .map(|p| (((p.x - first_star.x + star_step / 2.0) / star_step).floor() as i32 + 1).clamp(1, 5) as u8)
                } else {
                    None
                };
                // Puntuadas: estrellas claras. Vacías: solo al pasar el ratón o seleccionar la fila,
                // muy tenues. Al apuntar a una, se ve en el color de acento lo que quedaría.
                match hover_n {
                    Some(h) => stars_row(ui.painter(), first_star, star_step, STAR_R, h, ACCENT, Some(STAR_OFF)),
                    None if rating > 0 => stars_row(
                        ui.painter(),
                        first_star,
                        star_step,
                        STAR_R,
                        rating,
                        STAR_ON,
                        (row_hot || selected).then_some(STAR_OFF),
                    ),
                    None if row_hot || selected => stars_row(ui.painter(), first_star, star_step, STAR_R, 0, STAR_ON, Some(STAR_OFF)),
                    None => {}
                }
                if let Some(h) = hover_n {
                    let tip = if h == rating { tr("Clic para quitar las estrellas").to_string() } else if h == 1 { tr("1 estrella").to_string() } else { tf!("{} estrellas", h) };
                    if sresp.on_hover_text(tip).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        self.acts.push(Act::Rate { from: vid, ids: vec![t.id], stars: if h == rating { 0 } else { h } });
                    }
                }

                // --- ratón
                if resp.clicked() {
                    let m = ui.input(|i| i.modifiers);
                    if m.command {
                        if !self.selection.remove(&t.id) {
                            self.selection.insert(t.id);
                        }
                        self.anchor = Some(ri);
                    } else if m.shift {
                        let a = self.anchor.unwrap_or(ri).min(rows.len() - 1);
                        let (lo, hi) = (a.min(ri), a.max(ri));
                        self.selection = rows[lo..=hi].iter().map(|&k| pl.tracks[k].id).collect();
                    } else {
                        self.selection.clear();
                        self.selection.insert(t.id);
                        self.anchor = Some(ri);
                    }
                }
                if resp.double_clicked() {
                    self.acts.push(Act::Play(vid, t.id));
                }
                if resp.secondary_clicked() && !selected {
                    self.selection.clear();
                    self.selection.insert(t.id);
                    self.anchor = Some(ri);
                }
                if resp.drag_started() {
                    if !self.selection.contains(&t.id) {
                        self.selection.clear();
                        self.selection.insert(t.id);
                        self.anchor = Some(ri);
                    }
                    let ids: Vec<u64> = pl.tracks.iter().filter(|t| self.selection.contains(&t.id)).map(|t| t.id).collect();
                    resp.dnd_set_drag_payload(DragTracks { from: vid, ids });
                }
                if payload.is_some() && resp.contains_pointer() {
                    if let Some(p) = ui.input(|i| i.pointer.hover_pos()) {
                        let at = if p.y < cy { ri } else { ri + 1 };
                        drop_to = Some(at);
                        drop_line = Some(if p.y < cy { rect.top() } else { rect.bottom() });
                    }
                }
                if !is_lib && resp.dnd_release_payload::<DragTracks>().is_some_and(|d| d.from == vid) {
                    if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
                        released_at = Some(if p.y < cy { ri } else { ri + 1 });
                    }
                }

                let sel_count = self.selection.len().max(1);
                let (path, tid) = (t.path.clone(), t.id);
                let (t_artist, t_album) = (t.artist.clone(), t.album.clone());
                let others: Vec<(u64, String)> =
                    if resp.secondary_clicked() || resp.context_menu_opened() {
                        self.playlists.iter().filter(|p| p.uid != vid).map(|p| (p.uid, p.name.clone())).collect()
                    } else {
                        Vec::new()
                    };
                let sel_ids: Vec<u64> = if resp.context_menu_opened() || resp.secondary_clicked() {
                    pl.tracks.iter().filter(|t| self.selection.contains(&t.id)).map(|t| t.id).collect()
                } else {
                    Vec::new()
                };
                resp.context_menu(|ui| {
                    ui.set_min_width(200.0);
                    if ui.button(tr("Reproducir")).clicked() {
                        self.acts.push(Act::Play(vid, tid));
                        ui.close();
                    }
                    ui.menu_button(tr("Añadir a"), |ui| {
                        for (uid, n) in &others {
                            if ui.button(n).clicked() {
                                self.acts.push(Act::CopyTo { from: vid, ids: sel_ids.clone(), to: *uid });
                                ui.close();
                            }
                        }
                        if !others.is_empty() {
                            ui.separator();
                        }
                        if ui.button(tr("Nueva playlist…")).clicked() {
                            self.acts.push(Act::NewPlaylistWith(vid, sel_ids.clone()));
                            ui.close();
                        }
                    });
                    ui.menu_button(tr("Estrellas"), |ui| {
                        for n in (1..=5).rev() {
                            if star_menu_item(ui, n, "", sel_count == 1 && rating == n).clicked() {
                                self.acts.push(Act::Rate { from: vid, ids: sel_ids.clone(), stars: n });
                                ui.close();
                            }
                        }
                        ui.separator();
                        if star_menu_item(ui, 0, tr("Quitar estrellas"), false).clicked() {
                            self.acts.push(Act::Rate { from: vid, ids: sel_ids.clone(), stars: 0 });
                            ui.close();
                        }
                    });
                    // Filtros rápidos: se suman a los de "Toda la música".
                    let short = |s: &str| if s.chars().count() > 28 { format!("{}…", s.chars().take(27).collect::<String>()) } else { s.to_string() };
                    if !t_artist.is_empty() && ui.button(tf!("Filtrar por artista «{}»", short(&t_artist))).clicked() {
                        self.acts.push(Act::AddTag(FilterTag { field: TagField::Artist, text: t_artist.clone() }));
                        ui.close();
                    }
                    if !t_album.is_empty() && ui.button(tf!("Filtrar por álbum «{}»", short(&t_album))).clicked() {
                        self.acts.push(Act::AddTag(FilterTag { field: TagField::Album, text: t_album.clone() }));
                        ui.close();
                    }
                    if ui.button(tr("Mostrar en la carpeta")).clicked() {
                        self.acts.push(Act::Reveal(path.clone()));
                        ui.close();
                    }
                    ui.separator();
                    if is_lib {
                        // Aquí hay dos maneras de quitarla: se pregunta cuál.
                        let label = if sel_count > 1 { tf!("Quitar {} canciones…", sel_count) } else { tr("Quitar…").to_string() };
                        if ui.button(egui::RichText::new(label).color(DANGER)).clicked() {
                            self.acts.push(Act::AskRemove);
                            ui.close();
                        }
                    } else {
                        let label = if sel_count > 1 {
                            tf!("Quitar {} canciones", sel_count)
                        } else if is_loose {
                            tr("Quitar de la lista").to_string()
                        } else {
                            tr("Quitar de la playlist").to_string()
                        };
                        if ui.button(egui::RichText::new(label).color(DANGER)).clicked() {
                            self.acts.push(Act::RemoveSelected);
                            ui.close();
                        }
                    }
                });
            }
            // Desplazamiento automático al arrastrar cerca de los bordes.
            if payload.is_some() {
                if let Some(p) = ui.input(|i| i.pointer.hover_pos()) {
                    if clip.x_range().contains(p.x) {
                        let edge = 28.0;
                        let dy = if p.y < clip.top() + edge && p.y > clip.top() - 40.0 {
                            8.0
                        } else if p.y > clip.bottom() - edge && p.y < clip.bottom() + 40.0 {
                            -8.0
                        } else {
                            0.0
                        };
                        if dy != 0.0 {
                            ui.scroll_with_delta(vec2(0.0, dy));
                            ui.ctx().request_repaint();
                        }
                    }
                }
            }
        });
        self.list_offset = out.state.clamped_offset().y;
        self.list_view_h = out.inner_rect.height();

        // Soltar debajo de la última fila = al final.
        if payload.is_some() {
            if let Some(p) = ui.input(|i| i.pointer.hover_pos()) {
                let content_bottom = out.inner_rect.top() + shown as f32 * ROW_H - out.state.clamped_offset().y;
                if out.inner_rect.contains(p) && p.y > content_bottom {
                    drop_to = Some(shown);
                    drop_line = Some(content_bottom);
                    if ui.input(|i| i.pointer.any_released()) {
                        released_at = Some(shown);
                    }
                }
            }
        }
        if let (Some(y), Some(_)) = (drop_line, drop_to) {
            let r = out.inner_rect;
            ui.painter().with_clip_rect(r.expand(2.0)).hline(r.x_range(), y, Stroke::new(2.0, ACCENT));
        }
        if let Some(at) = released_at {
            self.acts.push(Act::MoveSelected(at));
            egui::DragAndDrop::clear_payload(ui.ctx());
        }
    }

    /// Primer arranque (o biblioteca sin carpetas): qué hay que hacer y el botón para hacerlo.
    fn welcome(&mut self, ui: &mut egui::Ui) {
        let h = ui.available_height();
        ui.add_space((h * 0.5 - 130.0).max(12.0));
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let (r, _) = ui.allocate_exact_size(vec2(40.0, 26.0), Sense::hover());
            eq_bars_big(ui.painter(), r.center(), ACCENT);
            ui.add_space(16.0);
            ui.label(egui::RichText::new(tr("Elige tu carpeta de música")).font(font_strong(23.0)).color(TEXT));
            ui.add_space(10.0);
            let w = ui.available_width().min(560.0);
            ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.label(
                    egui::RichText::new(
                        tr("Dile a Kachiri dónde guardas tu música y la tendrás toda aquí para escucharla, buscarla y puntuarla."),
                    )
                    .size(14.5)
                    .color(DIM),
                );
                ui.label(
                    egui::RichText::new(tr("Busca también en las subcarpetas, y no mueve ni cambia ningún archivo."))
                        .size(14.5)
                        .color(DIM),
                );
            });
            ui.add_space(22.0);
            if primary_button(ui, Icon::Folder, tr("Elegir carpeta de música")).clicked() {
                self.acts.push(Act::LibAddFolder);
            }
            ui.add_space(20.0);
            ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.label(
                    egui::RichText::new(tr("También puedes arrastrar la carpeta a esta ventana. Después podrás añadir más."))
                        .size(12.5)
                        .color(FAINT),
                );
                ui.label(
egui::RichText::new(tr("Para oír un audio suelto sin añadirlo a tu música, ábrelo con Kachiri desde tu explorador de archivos."))
                        .size(12.5)
                        .color(FAINT),
                );
            });
        });
    }

    /// Buscador de "Toda la música": las búsquedas fijadas con Enter quedan como etiquetas y se suman.
    fn search_bar(&mut self, ui: &mut egui::Ui) {
        let id = Id::unique("lib_search");
        let focused = ui.memory(|m| m.has_focus(id));
        let stroke = if focused { Stroke::new(1.0, ACCENT) } else { Stroke::new(1.0, LINE) };
        let tags = self.cfg.lib_tags.clone();
        let was_empty = self.lib_filter.is_empty();
        Frame::NONE
            .fill(Color32::from_gray(0x0d))
            .stroke(stroke)
            .corner_radius(CornerRadius::same(7))
            .inner_margin(Margin::symmetric(6, 3))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
                    let sf = self.cfg.lib_stars;
                    if sf != StarFilter::Any {
                        let (n, text) = match sf {
                            StarFilter::AtLeast(n) => (n, tr("o más")),
                            StarFilter::Exactly(n) => (n, tr("exactamente")),
                            _ => (0, tr("Sin estrellas")),
                        };
                        if star_chip(ui, n, text).clicked() {
                            self.acts.push(Act::StarFilter(StarFilter::Any));
                        }
                    }
                    for (i, tag) in tags.iter().enumerate() {
                        if tag_chip(ui, tag).clicked() {
                            self.acts.push(Act::RemoveTag(i));
                        }
                    }
                    let any_filter = !tags.is_empty() || sf != StarFilter::Any;
                    let hint = if !any_filter {
                        tr("Buscar título, artista, álbum o archivo · Enter para fijarla y sumar otra   (Ctrl+F)")
                    } else {
                        tr("Sumar otra búsqueda…")
                    };
                    // El cuadro de texto ocupa lo que queda de la línea (dejando sitio a "Quitar filtros").
                    let reserve = if any_filter { 100.0 } else { 0.0 };
                    let w = (ui.available_size_before_wrap().x - reserve - 14.0).max(160.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.lib_filter)
                            .id(id)
                            .frame(egui::Frame::NONE)
                            .hint_text(hint)
                            .font(font(13.5))
                            .margin(Margin::symmetric(4, 0))
                            .align(Align2::LEFT_CENTER)
                            .min_size(vec2(0.0, 24.0))
                            .desired_width(w),
                    );
                    if self.focus_search {
                        self.focus_search = false;
                        resp.request_focus();
                    }
                    let (enter, esc, back) =
                        ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape), i.key_pressed(Key::Backspace)));
                    if resp.lost_focus() && enter {
                        let text = self.lib_filter.trim().to_string();
                        if !text.is_empty() {
                            self.acts.push(Act::AddTag(FilterTag { field: TagField::Any, text }));
                            self.lib_filter.clear();
                        }
                        // Seguir escribiendo la siguiente búsqueda sin volver a hacer clic.
                        self.focus_search = true;
                    }
                    if esc && (resp.has_focus() || resp.lost_focus()) {
                        self.lib_filter.clear();
                    }
                    if back && resp.has_focus() && was_empty && !tags.is_empty() {
                        self.acts.push(Act::RemoveTag(tags.len() - 1));
                    }
                    if any_filter {
                        let r = ui.add(
                            egui::Label::new(egui::RichText::new(tr("Quitar filtros")).size(12.0).color(FAINT)).sense(Sense::click()),
                        );
                        if r.hovered() {
                            ui.painter().text(r.rect.left_center(), Align2::LEFT_CENTER, tr("Quitar filtros"), font(12.0), TEXT);
                        }
                        if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            self.acts.push(Act::ClearTags);
                        }
                    }
                });
            });
    }

    fn overlays(&mut self, ctx: &egui::Context) {
        // Etiqueta que sigue al ratón al arrastrar canciones.
        if let Some(d) = egui::DragAndDrop::payload::<DragTracks>(ctx) {
            ctx.set_cursor_icon(CursorIcon::Grabbing);
            if let Some(p) = ctx.input(|i| i.pointer.hover_pos()) {
                let n = d.ids.len();
                let txt = if n == 1 { tr("1 canción").to_string() } else { tf!("{} canciones", n) };
                let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("drag_label")));
                let g = painter.layout_no_wrap(txt, font(12.5), BG_BAR);
                let r = Rect::from_min_size(p + vec2(14.0, 10.0), g.size() + vec2(16.0, 8.0));
                painter.rect_filled(r, CornerRadius::same(10), ACCENT);
                painter.galley(r.min + vec2(8.0, 4.0), g, BG_BAR);
            }
        }

        // Archivos del sistema arrastrados sobre la ventana.
        let hovering_files = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if hovering_files {
            let screen = ctx.content_rect();
            let painter = ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("drop_overlay")));
            painter.rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(170));
            let r = screen.shrink(18.0);
            painter.rect_stroke(r, CornerRadius::same(14), Stroke::new(2.0, ACCENT), egui::StrokeKind::Inside);
            let (title, sub) = if self.view == Some(LIB) {
                (tr("Suelta carpetas o canciones para añadirlas"), tr("a Toda la música").to_string())
            } else {
                let target =
                    self.view.and_then(|v| self.pl(v)).map(|p| p.name.clone()).unwrap_or_else(|| tr("una playlist nueva").into());
                (tr("Suelta para añadir"), tf!("a «{}»", target))
            };
            painter.text(screen.center() - vec2(0.0, 12.0), Align2::CENTER_CENTER, title, font_strong(20.0), TEXT);
            painter.text(screen.center() + vec2(0.0, 16.0), Align2::CENTER_CENTER, sub, font(14.0), DIM);
        }

        // Confirmar borrado
        if let Some(uid) = self.confirm_delete {
            let name = self.pl(uid).map(|p| p.name.clone()).unwrap_or_default();
            let resp = egui::Modal::new(Id::unique("confirm_delete")).frame(modal_frame(ctx)).show(ctx, |ui| {
                ui.set_width(340.0);
                ui.label(egui::RichText::new(tf!("¿Eliminar «{}»?", name)).font(font_strong(16.0)).color(TEXT));
                ui.add_space(4.0);
                ui.label(egui::RichText::new(tr("Se borra el archivo de la playlist. Las canciones no se tocan.")).color(DIM));
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(egui::RichText::new(tr("  Eliminar  ")).color(DANGER)).clicked() {
                        self.acts.push(Act::Delete(uid));
                    }
                    if ui.button(tr("  Cancelar  ")).clicked() {
                        self.confirm_delete = None;
                    }
                });
            });
            if resp.should_close() {
                self.confirm_delete = None;
            }
        }

        // Quitar canciones de la biblioteca: de la lista, o del disco.
        if let Some(songs) = self.confirm_remove.clone() {
            let n = songs.len();
            let resp = egui::Modal::new(Id::unique("confirm_remove")).frame(modal_frame(ctx)).show(ctx, |ui| {
                ui.set_width(400.0);
                let title = match songs.first() {
                    Some((_, t)) if n == 1 => tf!("¿Quitar «{}»?", t),
                    _ => tf!("¿Quitar {} canciones?", n),
                };
                ui.add(egui::Label::new(egui::RichText::new(title).font(font_strong(16.0)).color(TEXT)).truncate());
                ui.add_space(8.0);
                let paths = || songs.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>();
                let one = |a: &'static str, b: &'static str| if n == 1 { tr(a) } else { tr(b) };
                let help = one(
                    "El archivo se queda en su carpeta y en tus playlists. Si te arrepientes, la vuelves a poner desde «Carpetas».",
                    "Los archivos se quedan en su carpeta y en tus playlists. Si te arrepientes, las vuelves a poner desde «Carpetas».",
                );
                if option_row(ui, Icon::Close, tr("Quitar de Toda la música"), help, TEXT) {
                    self.acts.push(Act::Hide(paths()));
                }
                ui.add_space(4.0);
                let help = one(
                    "Se va de tu disco, y también de tus playlists. Se puede recuperar desde la Papelera.",
                    "Se van de tu disco, y también de tus playlists. Se pueden recuperar desde la Papelera.",
                );
                if option_row(ui, Icon::Trash, tr("Mandar a la Papelera"), help, DANGER) {
                    self.acts.push(Act::Trash(paths()));
                }
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(tr("  Cancelar  ")).clicked() {
                        self.confirm_remove = None;
                    }
                });
            });
            if resp.should_close() {
                self.confirm_remove = None;
            }
        }

        // Carpetas de la biblioteca
        if self.show_lib_folders {
            let folders = self.cfg.lib_folders.clone();
            let hidden = self.cfg.lib_hidden.clone();
            let scanning = self.lib_scanning;
            let resp = egui::Modal::new(Id::unique("lib_folders")).frame(modal_frame(ctx)).show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(egui::RichText::new(tr("De dónde sale Toda la música")).font(font_strong(17.0)).color(TEXT));
                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new(
                        tr("Kachiri busca canciones en estas carpetas y en todas sus subcarpetas. Las canciones sueltas que arrastres a Toda la música también aparecen aquí."),
                    )
                    .size(13.0)
                    .color(DIM),
                );
                ui.add_space(12.0);
                if folders.is_empty() {
                    ui.label(egui::RichText::new(tr("Todavía no hay nada.")).color(FAINT));
                }
                egui::ScrollArea::vertical().id_salt("lib_sources").max_height(306.0).auto_shrink([false, true]).show(ui, |ui| {
                for (i, f) in folders.iter().enumerate() {
                    let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
                    if row.hovered() {
                        ui.painter().rect_filled(rect, CornerRadius::same(6), HOVER);
                    }
                    // Carpeta, o canción suelta (se distingue por la extensión, sin tocar el disco).
                    if is_audio(f) {
                        eq_bars(ui.painter(), pos2(rect.left() + 16.0, rect.center().y), DIM);
                    } else {
                        paint_icon(
                            ui.painter(),
                            Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), vec2(14.0, 14.0)),
                            Icon::Folder,
                            DIM,
                        );
                    }
                    let path = f.to_string_lossy();
                    text_at(
                        ui,
                        pos2(rect.left() + 32.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        &path,
                        font(13.5),
                        TEXT,
                        rect.width() - 32.0 - 92.0,
                    );
                    let br = Rect::from_min_size(pos2(rect.right() - 84.0, rect.center().y - 12.0), vec2(78.0, 24.0));
                    let b = ui.put(br, egui::Button::new(egui::RichText::new(tr("Quitar")).size(12.5).color(DIM)));
                    if b.clicked() {
                        self.acts.push(Act::LibRemoveFolder(i));
                    }
                    row.on_hover_text(path.as_ref());
                }
                // Canciones quitadas de la biblioteca, para poder volver a ponerlas.
                if !hidden.is_empty() {
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new(tr("Canciones que has quitado")).size(12.5).color(DIM));
                    ui.add_space(2.0);
                }
                for f in &hidden {
                    let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    if row.hovered() {
                        ui.painter().rect_filled(rect, CornerRadius::same(6), HOVER);
                    }
                    let name = f.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
                    text_at(ui, pos2(rect.left() + 10.0, rect.center().y), Align2::LEFT_CENTER, &name, font(13.0), FAINT, rect.width() - 10.0 - 140.0);
                    let br = Rect::from_min_size(pos2(rect.right() - 132.0, rect.center().y - 12.0), vec2(126.0, 24.0));
                    let label = egui::RichText::new(tr("Volver a poner")).size(12.5).color(DIM);
                    let b = ui.put(br, egui::Button::new(label).wrap_mode(egui::TextWrapMode::Extend));
                    if b.clicked() {
                        self.acts.push(Act::Unhide(f.clone()));
                    }
                    row.on_hover_text(f.to_string_lossy());
                }
                });
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if pill_button(ui, Icon::Plus, tr("Añadir carpeta")).clicked() {
                        self.acts.push(Act::LibAddFolder);
                    }
                    if !folders.is_empty() {
                        let label = if scanning { tr("Buscando…") } else { tr("Buscar canciones nuevas") };
                        if pill_button(ui, Icon::Repeat, label).clicked() && !scanning {
                            self.acts.push(Act::LibRescan);
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(tr("  Listo  ")).clicked() {
                            self.acts.push(Act::LibFolders(false));
                        }
                    });
                });
            });
            if resp.should_close() {
                self.show_lib_folders = false;
            }
        }

        self.sync_overlay(ctx);

        // Avisos breves
        if let Some((msg, t)) = &self.toast {
            let age = t.elapsed().as_secs_f32();
            if age > 3.5 {
                self.toast = None;
            } else {
                let msg = msg.clone();
                egui::Area::new(Id::unique("toast"))
                    .order(Order::Foreground)
                    .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -100.0))
                    .interactable(false)
                    .show(ctx, |ui| {
                        Frame::NONE
                            .fill(Color32::from_gray(0x2b))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(14, 8))
                            .stroke(Stroke::new(1.0, LINE))
                            .show(ui, |ui| {
                                ui.label(egui::RichText::new(msg).color(TEXT).size(13.0));
                            });
                    });
                ctx.request_repaint_after(Duration::from_secs_f32(3.6 - age));
            }
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, _ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.process_events();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let perf_t0 = self.perf.as_ref().map(|_| Instant::now());

        // Recordar si la ventana está maximizada y, si no lo está, su tamaño.
        // (Minimizada no cuenta: se conserva lo que hubiera antes de minimizar.)
        let (minimized, maximized, rect) = ctx.input(|i| {
            let v = i.viewport();
            (v.minimized.unwrap_or(false), v.maximized.unwrap_or(false), v.inner_rect)
        });
        if !minimized && maximized != self.cfg.maximized {
            self.cfg.maximized = maximized;
            self.touch_cfg();
        }
        if let (false, false, Some(r)) = (minimized, maximized, rect) {
            if (r.width() - self.cfg.width).abs() > 1.0 || (r.height() - self.cfg.height).abs() > 1.0 {
                self.cfg.width = r.width();
                self.cfg.height = r.height();
                self.touch_cfg();
            }
        }

        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if !dropped.is_empty() {
            self.handle_drop(dropped);
        }

        self.keyboard(&ctx);

        egui::Panel::bottom("player")
            .exact_size(86.0)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(BG_BAR))
            .show(ui, |ui| {
                ui.painter().hline(ui.max_rect().x_range(), ui.max_rect().top(), Stroke::new(1.0, LINE));
                self.player_bar(ui)
            });

        let side = egui::Panel::left("sidebar")
            .resizable(true)
            .default_size(self.cfg.sidebar)
            .size_range(160.0..=360.0)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(BG_SIDE).inner_margin(Margin { left: 10, right: 10, top: 12, bottom: 0 }))
            .show(ui, |ui| self.sidebar(ui));
        let sw = side.response.rect.width();
        if (sw - self.cfg.sidebar).abs() > 1.0 {
            self.cfg.sidebar = sw;
            self.touch_cfg();
        }

        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(BG).inner_margin(Margin { left: 20, right: 14, top: 18, bottom: 4 }))
            .show(ui, |ui| self.tracklist(ui));

        self.overlays(&ctx);

        for act in std::mem::take(&mut self.acts) {
            self.apply(act);
        }
        // Aplicar enseguida lo que se haya pedido (no esperar al siguiente evento).
        self.process_events();

        if let Some(t0) = self.boot_t0.take() {
            eprintln!("perf: arranque, {} µs hasta preparar el primer fotograma (datos cargados: {})", t0.elapsed().as_micros(), self.loaded);
        }
        // Diagnóstico (KACHIRI_PERF=1): cuánto tarda Kachiri en preparar cada fotograma.
        if let (Some(t0), Some(p)) = (perf_t0, self.perf.as_mut()) {
            let us = t0.elapsed().as_micros() as u64;
            p.0 += 1;
            p.1 += us;
            p.2 = p.2.max(us);
            if p.0 >= 100 {
                eprintln!("perf: {} fotogramas, media {} µs, máx {} µs", p.0, p.1 / p.0, p.2);
                *p = (0, 0, 0);
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Lo que se recuerda para la próxima vez es la canción de la biblioteca o de una playlist;
        // si lo último fue un archivo suelto (o ya no hay nada puesto), se conserva lo apuntado.
        if self.now.is_some_and(|n| n.pl != LOOSE) {
            let st = self.out_status();
            self.cfg.last_pos = if st.token == self.token && self.token != 0 && st.state != PlayState::Stopped {
                st.pos
            } else {
                self.resume_pos.unwrap_or(0.0)
            };
        }
        for p in self.playlists.iter().filter(|p| p.dirty) {
            let _ = save_playlist(&self.dir, p);
        }
        if self.library.dirty {
            self.save_library();
        }
        self.cfg.save(&self.cfg_path);
        self.cast_finish();
    }
}

/// Ruta como dirección "file://", con todo lo que no sea letra, número o "/-._~" codificado.
#[cfg(not(windows))]
fn file_uri(path: &std::path::Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut uri = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

fn main() -> eframe::Result {
    // En Linux, que el sistema de sonido (y OBS, el mezclador de volumen…) vea a Kachiri con su
    // nombre. Es la vía que da PipeWire para esto; se respeta si el usuario ya la ha definido.
    #[cfg(target_os = "linux")]
    if std::env::var_os("PIPEWIRE_PROPS").is_none() {
        // SAFETY: es lo primero que hace el programa; aún no hay ningún otro hilo.
        unsafe {
            std::env::set_var(
                "PIPEWIRE_PROPS",
                format!(
                    r#"{{ application.name = "{n}" node.name = "{n}" media.name = "{n}" application.icon-name = "{i}" }}"#,
                    n = app::NAME,
                    i = app::ID
                ),
            );
        }
    }

    if std::env::args().nth(1).is_some_and(|a| a == "--version" || a == "-V") {
        println!("{} {}", app::NAME, env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    let t0 = Instant::now();
    // Rutas completas: si se las pasamos a otro Kachiri, su carpeta de trabajo puede ser otra.
    let args: Vec<PathBuf> = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .map(|p| std::path::absolute(&p).unwrap_or(p))
        .collect();
    let dirs = Dirs::find();

    // Un solo Kachiri por carpeta de datos: si ya hay uno abierto, se le pasan los archivos y
    // este termina aquí, sin crear ventana ni leer nada más.
    let waker = Waker::default();
    let (open_tx, open_rx) = mpsc::channel::<Vec<PathBuf>>();
    {
        let waker = waker.clone();
        let on_open = move |paths: Vec<PathBuf>| {
            let _ = open_tx.send(paths);
            waker.wake();
        };
        match single::claim(dirs.key(), &args, on_open) {
            single::Claim::Sent => return Ok(()),
            single::Claim::Primary { listening } => {
                if std::env::var_os("KACHIRI_PERF").is_some() {
                    eprintln!("perf: arranque, {} µs en comprobar si ya había otro Kachiri (escuchando: {listening})", t0.elapsed().as_micros());
                }
            }
        }
    }

    let cfg = Config::load(&dirs.settings());
    i18n::init(&cfg.lang);
    // El audio arranca antes que la ventana: si nos han abierto con un archivo, empieza a sonar
    // mientras la ventana se crea, en vez de después.
    let audio = Audio::spawn(waker.clone(), if cfg.muted { 0.0 } else { cfg.volume }, Some(dirs.audio_log()));
    let playing = args.iter().find(|p| is_audio(p) && p.is_file()).cloned();
    if let Some(p) = &playing {
        audio.load(p.clone(), 0.0, true, 1);
    }
    if std::env::var_os("KACHIRI_PERF").is_some() {
        eprintln!("perf: arranque, {} µs hasta mandar el audio", t0.elapsed().as_micros());
    }
    let boot = Boot { dirs, cfg, args, audio, waker, open_rx, playing, t0 };
    let (width, height, maximized) = (boot.cfg.width, boot.cfg.height, boot.cfg.maximized);
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_app_id(app::ID)
            .with_inner_size([width, height])
            .with_maximized(maximized)
            .with_min_inner_size([520.0, 340.0])
            .with_icon(std::sync::Arc::new(app_icon())),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    // En Linux, arrastrar archivos a la ventana solo funciona por X11 (XWayland en Wayland).
    // KACHIRI_WAYLAND=1 fuerza Wayland nativo si se prefiere.
    #[cfg(target_os = "linux")]
    if std::env::var_os("DISPLAY").is_some() && std::env::var_os("KACHIRI_WAYLAND").is_none() {
        options.event_loop_builder = Some(Box::new(|b| {
            use winit::platform::x11::EventLoopBuilderExtX11;
            b.with_x11();
        }));
    }
    eframe::run_native(APP_NAME, options, Box::new(move |cc| Ok(Box::new(App::new(cc, boot)))))
}
