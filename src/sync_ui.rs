//! La ventana de "Sincronizar con el móvil".
//!
//! Siempre en el mismo orden: conectar → elegir el modo → ver qué va a pasar → hacerlo → resumen.
//! No se toca nada hasta que se ha visto el plan y se pulsa Sincronizar.

use std::borrow::Cow;
use std::sync::Arc;

use super::*;
use crate::phone::{Found, News, OpenError, Session};
use crate::sync::{Mode, Outcome, PcPlaylist, PcSnapshot, PcSong, Plan, Progress};

const W: f32 = 520.0;

enum Stage {
    /// Sin móvil a la vista (o sin elegir, si hay varios).
    Waiting,
    /// Abriéndolo y leyendo lo que tiene.
    Reading,
    Failed(OpenError),
    /// Leído. El plan llega enseguida (o cuando termine de leerse la biblioteca del PC).
    Preview,
    Running { p: Progress, since: Instant, stopping: bool },
    Finished { plan: Arc<Plan>, out: Box<Outcome> },
}

pub struct SyncWindow {
    stage: Stage,
    session: Option<Session>,
    phone: Option<Found>,
    model: String,
    mode: Mode,
    plan: Option<Arc<Plan>>,
    /// Hay que pedir el plan en cuanto la biblioteca del PC esté al día.
    want_plan: bool,
    /// Pedirle al explorador de archivos que suelte el móvil antes de abrirlo.
    release: bool,
    /// Listas desplegadas en la vista previa.
    open: HashSet<&'static str>,
}

fn mode_key(m: Mode) -> &'static str {
    match m {
        Mode::PcToPhone => "to_phone",
        Mode::PhoneToPc => "to_pc",
        Mode::Newest => "newest",
    }
}

fn mode_of(s: &str) -> Mode {
    match s {
        "to_pc" => Mode::PhoneToPc,
        "newest" => Mode::Newest,
        _ => Mode::PcToPhone,
    }
}

/// Tamaño legible: "812 MB", "7,3 GB".
fn fmt_size(b: u64) -> String {
    let mb = b as f64 / 1e6;
    let s = if mb >= 1000.0 {
        format!("{:.1} GB", mb / 1000.0)
    } else if mb >= 1.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{:.0} KB", (b as f64 / 1e3).max(1.0))
    };
    if i18n::is_english() { s } else { s.replace('.', ",") }
}

fn songs_n(n: usize) -> String {
    if n == 1 { tr("1 canción").to_string() } else { tf!("{} canciones", n) }
}

fn lists_n(n: usize) -> String {
    if n == 1 { tr("1 playlist").to_string() } else { tf!("{} playlists", n) }
}

fn stars_n(n: usize) -> String {
    if n == 1 { tr("Estrellas de 1 canción").to_string() } else { tf!("Estrellas de {} canciones", n) }
}

/// Una línea de la vista previa, con su lista desplegable.
struct Row<'a> {
    key: &'static str,
    text: String,
    color: Color32,
    items: Vec<Cow<'a, str>>,
}

impl App {
    /// Abre la ventana. Si hay un solo móvil conectado, va directamente a leerlo.
    pub(super) fn open_sync(&mut self) {
        self.phones.refresh();
        self.sync_win = Some(SyncWindow {
            stage: Stage::Waiting,
            session: None,
            phone: None,
            model: String::new(),
            mode: mode_of(&self.cfg.sync_mode),
            plan: None,
            want_plan: false,
            release: false,
            open: HashSet::new(),
        });
        // Que el plan salga de lo que hay ahora en las carpetas, no de lo que había al abrir Kachiri.
        if self.loaded && !self.cfg.lib_folders.is_empty() {
            self.rescan_library(false);
        }
        self.sync_tick();
    }

    fn sync_connect(&mut self, w: &mut SyncWindow, phone: Found) {
        let release = std::mem::take(&mut w.release);
        w.session = Some(Session::open(phone.id.clone(), release, self.waker.clone()));
        w.model = phone.name.clone();
        w.phone = Some(phone);
        w.plan = None;
        w.stage = Stage::Reading;
    }

    /// Novedades del móvil. Va con los demás avisos, así la copia sigue con la ventana minimizada.
    pub(super) fn sync_tick(&mut self) {
        let Some(mut w) = self.sync_win.take() else { return };
        let phones = self.phones.list();
        let busy = matches!(w.stage, Stage::Running { .. } | Stage::Finished { .. });
        if !busy && w.phone.as_ref().is_some_and(|p| !phones.iter().any(|q| q.id == p.id)) {
            // Se ha desenchufado: volver a esperar.
            w.session = None;
            w.phone = None;
            w.plan = None;
            w.stage = Stage::Waiting;
        }
        if matches!(w.stage, Stage::Waiting) && phones.len() == 1 {
            self.sync_connect(&mut w, phones[0].clone());
        }
        for n in w.session.as_ref().map(|s| s.news()).unwrap_or_default() {
            match n {
                News::Ready { model } => {
                    // El nombre que le puso su dueño, si el sistema lo sabe; si no, el modelo.
                    if w.model == "Android" {
                        w.model = model;
                    }
                    w.stage = Stage::Preview;
                    w.want_plan = true;
                }
                News::Planned(plan) => {
                    // Si entre medias se ha elegido otro modo, este plan ya no es el que se pide.
                    if plan.mode == Some(w.mode) {
                        w.plan = Some(plan);
                    }
                }
                News::Progress(new) => {
                    if let Stage::Running { p, .. } = &mut w.stage {
                        *p = new;
                    }
                }
                News::Done(plan, out) => {
                    w.session = None;
                    w.open.clear();
                    self.reload_after_sync(&out);
                    w.stage = Stage::Finished { plan, out };
                }
                News::Failed(e) => w.stage = Stage::Failed(e),
            }
        }
        let ready = self.loaded && !self.lib_scanning && self.scan_pending == 0;
        if w.want_plan && ready && self.lib_offline.is_empty() && !self.sync_roots().is_empty() {
            w.want_plan = false;
            w.plan = None;
            let pc = self.sync_snapshot();
            if let Some(s) = &w.session {
                s.plan(pc, w.mode);
            }
        }
        self.sync_win = Some(w);
    }

    /// Carpetas de la biblioteca (las canciones sueltas que se añaden no son carpetas).
    fn sync_roots(&self) -> Vec<PathBuf> {
        self.cfg.lib_folders.iter().filter(|f| !is_audio(f)).cloned().collect()
    }

    /// Foto de lo que hay en el PC, para el hilo del móvil.
    fn sync_snapshot(&mut self) -> PcSnapshot {
        // Lo pendiente de guardar, guardado: las playlists se comparan también por su fecha.
        let mut err = None;
        for p in self.playlists.iter_mut().filter(|p| p.dirty) {
            match save_playlist(&self.dir, p) {
                Ok(()) => p.dirty = false,
                Err(e) => err = Some(tf!("No se pudo guardar «{}»: {}", p.name, e)),
            }
        }
        if let Some(e) = err {
            self.notify(e);
        }
        if self.library.dirty {
            self.save_library();
        }
        let song = |t: &Track| PcSong {
            path: t.path.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: t.album.clone(),
            dur: t.dur,
        };
        // La biblioteca, más las canciones de playlists que no están en ella: si no viajaran, las
        // playlists del móvil quedarían con huecos.
        let mut seen: HashSet<&std::path::Path> = HashSet::new();
        let songs = self
            .library
            .tracks
            .iter()
            .chain(self.playlists.iter().flat_map(|p| &p.tracks))
            .filter(|t| !t.missing && seen.insert(&t.path))
            .map(song)
            .collect();
        PcSnapshot {
            roots: self.sync_roots(),
            songs,
            hidden: self.cfg.lib_hidden.clone(),
            ratings: self.ratings.entries().map(|(p, r)| (p.clone(), r.clone())).collect(),
            playlists: self
                .playlists
                .iter()
                .map(|p| PcPlaylist {
                    name: p.name.clone(),
                    file: playlist_path(&self.dir, &p.name),
                    tracks: p.tracks.iter().map(song).collect(),
                })
                .collect(),
            playlists_dir: self.dir.clone(),
            ratings_file: self.dirs.ratings(),
            base_dir: self.dirs.devices(),
        }
    }

    /// Vuelve a leer lo que la sincronización ha cambiado en el PC, sin cortar lo que suena ni
    /// perder qué lista se ve o qué LEDs están encendidos (los ids de las listas cambian).
    fn reload_after_sync(&mut self, out: &Outcome) {
        self.ratings.reload();
        let names: HashMap<u64, String> = self.playlists.iter().map(|p| (p.uid, p.name.clone())).collect();
        let playing = self.now.and_then(|n| self.path_of(n.pl, n.track).map(|p| (n, p)));
        let mut next_id = self.next_id;
        self.playlists = load_all(&self.dir, &mut next_id);
        self.next_id = next_id;
        self.sort_playlists();
        let by_name: HashMap<String, u64> = self.playlists.iter().map(|p| (p.name.clone(), p.uid)).collect();
        let new_uid = |old: u64| names.get(&old).and_then(|n| by_name.get(n).copied());
        self.mix = self.mix.iter().filter_map(|&u| if u == LIB { Some(LIB) } else { new_uid(u) }).collect();
        if let Some(v) = self.view.filter(|v| names.contains_key(v)) {
            self.view = Some(new_uid(v).unwrap_or(LIB));
        }
        if let Some(c) = self.play_ctx.filter(|c| names.contains_key(c)) {
            self.play_ctx = new_uid(c);
        }
        if let Some((n, path)) = playing.filter(|(n, _)| names.contains_key(&n.pl)) {
            // La canción que suena, en su lista nueva (o en la biblioteca, si la lista ya no está).
            self.now = [new_uid(n.pl), Some(LIB)].into_iter().flatten().find_map(|pl| {
                let t = self.pl(pl)?.tracks.iter().find(|t| t.path == path)?;
                Some(Now { pl, track: t.id })
            });
        }
        // El historial apunta a canciones por su id, que ya no vale.
        self.history.retain(|(pl, _)| !names.contains_key(pl));
        self.selection.clear();
        self.anchor = None;
        self.rename = None;
        self.lists_rev += 1;
        let jobs: Vec<ScanJob> =
            self.playlists.iter().flat_map(|p| p.tracks.iter().map(|t| (t.id, t.path.clone(), !t.known))).collect();
        self.scan(jobs);
        self.save_mix_cfg();
        if out.pc_library_changed {
            self.rescan_library(false);
        } else if self.cfg.lib_sort == LibSort::Rating {
            self.sort_library();
        }
    }

    pub(super) fn sync_overlay(&mut self, ctx: &egui::Context) {
        let Some(mut w) = self.sync_win.take() else { return };
        let mut close = false;
        let mut retry = false;
        let mut choose: Option<Found> = None;
        let mut touched = false;
        let running = matches!(w.stage, Stage::Running { .. });
        let resp = egui::Modal::new(Id::unique("sync")).frame(modal_frame(ctx)).show(ctx, |ui| {
            // En una ventana pequeña, que quepa entera.
            let screen = ui.ctx().content_rect();
            ui.set_width(W.min(screen.width() - 80.0));
            let list_h = (screen.height() - 360.0).clamp(70.0, 300.0);
            let title = if w.model.is_empty() { tr("Sincronizar con el móvil").to_string() } else { tf!("Sincronizar con {}", w.model) };
            ui.label(egui::RichText::new(title).font(font_strong(17.0)).color(TEXT));
            ui.add_space(2.0);
            match &mut w.stage {
                Stage::Waiting => {
                    let phones = self.phones.list();
                    if phones.len() > 1 {
                        text(ui, tr("Hay varios dispositivos conectados. ¿Con cuál?"), DIM);
                        ui.add_space(10.0);
                        for p in phones {
                            if pill_button(ui, Icon::Phone, &p.name).clicked() {
                                choose = Some(p);
                            }
                        }
                    } else {
                        text(ui, tr("La música, las playlists y las estrellas, iguales aquí y en Kachiri para Android. Por cable, sin internet ni cuentas."), DIM);
                        ui.add_space(12.0);
                        step(ui, 1, tr("Conecta el móvil a este equipo con un cable USB y desbloquéalo."));
                        step(ui, 2, tr("En el móvil, baja las notificaciones, toca la que habla de USB y elige «Transferencia de archivos»."));
                        step(ui, 3, tr("Si es la primera vez, abre Kachiri en el móvil para que prepare su sitio."));
                        ui.add_space(6.0);
                        waiting(ui, tr("Esperando al móvil…"));
                    }
                    close |= footer(ui, None, tr("  Cerrar  ")).1;
                }
                Stage::Reading => {
                    ui.add_space(12.0);
                    waiting(ui, tr("Leyendo lo que hay en el móvil…"));
                    close |= footer(ui, None, tr("  Cancelar  ")).1;
                }
                Stage::Failed(e) => {
                    ui.add_space(8.0);
                    let (head, help) = explain(e);
                    ui.label(egui::RichText::new(head).size(14.5).color(TEXT));
                    ui.add_space(2.0);
                    text(ui, &help, DIM);
                    if *e == OpenError::Locked {
                        // Sigue solo en cuanto se desbloquee.
                        ui.add_space(8.0);
                        waiting(ui, tr("Esperando al móvil…"));
                        close |= footer(ui, None, tr("  Cancelar  ")).1;
                    } else {
                        w.release = matches!(e, OpenError::Busy { file_manager: true, .. });
                        let label = if w.release { tr("Soltarlo y seguir") } else { tr("Volver a intentar") };
                        let (again, no) = footer(ui, Some((Icon::Repeat, label, true)), tr("  Cerrar  "));
                        retry |= again;
                        close |= no;
                    }
                }
                Stage::Preview => {
                    ui.add_space(8.0);
                    for (m, name, help) in [
                        (Mode::PcToPhone, tr("Del PC al móvil"), tr("El móvil queda igual que este equipo.")),
                        (Mode::PhoneToPc, tr("Del móvil al PC"), tr("Pasa aquí lo nuevo, cambiado o borrado en el móvil. Lo que el móvil nunca ha tenido no se toca.")),
                        (Mode::Newest, tr("Lo más reciente de cada lado"), tr("Cada cambio pasa al otro lado. Si algo cambió en los dos, gana lo último.")),
                    ] {
                        if mode_row(ui, name, help, w.mode == m) && w.mode != m {
                            w.mode = m;
                            w.plan = None;
                            w.want_plan = true;
                            w.open.clear();
                            self.cfg.sync_mode = mode_key(m).into();
                            touched = true;
                        }
                    }
                    ui.add_space(6.0);
                    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                    ui.painter().rect_filled(line, CornerRadius::ZERO, LINE);
                    ui.add_space(6.0);
                    let mut go = None;
                    if let Some(f) = self.lib_offline.first() {
                        warn(ui, &tf!("No se encuentra «{}», una de las carpetas de tu biblioteca. Conecta ese disco (o quita la carpeta) antes de sincronizar: si no, parecería que sus canciones se han borrado.", f.display()));
                    } else if self.sync_roots().is_empty() {
                        warn(ui, tr("Primero elige tu carpeta de música en Toda la música: es la que se sincroniza."));
                    } else if let Some(plan) = &w.plan {
                        preview(ui, plan, &mut w.open, list_h);
                        if !plan.is_empty() && plan.missing_space().is_none() {
                            go = Some(plan.clone());
                        }
                    } else if self.lib_scanning || self.scan_pending > 0 || !self.loaded {
                        waiting(ui, tr("Leyendo tu biblioteca…"));
                    } else {
                        waiting(ui, tr("Comparando los dos lados…"));
                    }
                    let (yes, no) = footer(ui, Some((Icon::Sync, tr("Sincronizar"), go.is_some())), tr("  Cancelar  "));
                    close |= no;
                    if let (true, Some(plan), Some(s)) = (yes, go, &w.session) {
                        s.apply(plan);
                        w.stage = Stage::Running { p: Progress::default(), since: Instant::now(), stopping: false };
                    }
                }
                Stage::Running { p, since, stopping } => {
                    ui.add_space(12.0);
                    running_view(ui, p, *since, *stopping);
                    if footer(ui, None, tr("  Parar  ")).1 && !*stopping {
                        *stopping = true;
                        if let Some(s) = &w.session {
                            s.cancel();
                        }
                    }
                }
                Stage::Finished { plan, out } => {
                    ui.add_space(8.0);
                    summary(ui, plan, out, &mut w.open, list_h);
                    if out.cancelled || out.lost {
                        let (again, no) = footer(ui, Some((Icon::Sync, tr("Seguir"), true)), tr("  Cerrar  "));
                        retry |= again;
                        close |= no;
                    } else {
                        close |= footer(ui, None, tr("  Listo  ")).1;
                    }
                }
            }
        });
        if touched {
            self.touch_cfg();
        }
        // Mientras copia, un clic fuera no la cierra: hay que pulsar Parar.
        if (resp.should_close() && !running) || close {
            return;
        }
        if retry {
            w.stage = Stage::Waiting;
            w.session = None;
            w.phone = None;
            w.plan = None;
            w.open.clear();
            self.phones.refresh();
        }
        if let Some(p) = choose {
            self.sync_connect(&mut w, p);
        }
        self.sync_win = Some(w);
        self.sync_tick();
    }
}

// ------------------------------------------------------------------------- piezas

fn text(ui: &mut egui::Ui, s: &str, c: Color32) {
    ui.add(egui::Label::new(egui::RichText::new(s).size(13.0).color(c)).wrap());
}

fn waiting(ui: &mut egui::Ui, s: &str) {
    ui.horizontal(|ui| {
        ui.add(egui::Spinner::new().size(14.0).color(ACCENT));
        ui.label(egui::RichText::new(s).size(13.0).color(DIM));
    });
}

fn warn(ui: &mut egui::Ui, s: &str) {
    Frame::NONE
        .fill(ACCENT.linear_multiply(0.07))
        .stroke(Stroke::new(1.0, ACCENT.linear_multiply(0.35)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            text(ui, s, TEXT);
        });
}

fn step(ui: &mut egui::Ui, n: u32, s: &str) {
    ui.horizontal_top(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 10.5, Color32::from_gray(0x32));
        ui.painter().text(r.center(), Align2::CENTER_CENTER, n.to_string(), font_strong(12.0), ACCENT);
        ui.vertical(|ui| {
            ui.add_space(2.0);
            text(ui, s, TEXT);
        });
    });
    ui.add_space(4.0);
}

/// Pie de la ventana: (botón principal pulsado, botón de cerrar pulsado).
fn footer(ui: &mut egui::Ui, main: Option<(Icon, &str, bool)>, other: &str) -> (bool, bool) {
    ui.add_space(12.0);
    let mut out = (false, false);
    // Alto fijo: si no, al plegar una lista el pie se quedaría a mitad de la ventana vieja.
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 40.0), Layout::right_to_left(Align::Center), |ui| {
        if let Some((icon, label, on)) = main {
            ui.add_enabled_ui(on, |ui| {
                out.0 = primary_button(ui, icon, label).clicked() && on;
            });
        }
        out.1 = ui.button(other).clicked();
    });
    out
}

fn mode_row(ui: &mut egui::Ui, name: &str, help: &str, on: bool) -> bool {
    let w = ui.available_width();
    let help_g = ui.painter().layout(help.to_owned(), font(12.5), DIM, w - 46.0);
    let (r, resp) = ui.allocate_exact_size(vec2(w, 32.0 + help_g.size().y), Sense::click());
    let bg = if on {
        SELECTED
    } else if resp.hovered() {
        HOVER
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(r, CornerRadius::same(6), bg);
    let c = pos2(r.left() + 17.0, r.top() + 15.0);
    ui.painter().circle_stroke(c, 6.5, Stroke::new(1.5, if on { ACCENT } else { FAINT }));
    if on {
        ui.painter().circle_filled(c, 3.5, ACCENT);
    }
    ui.painter().text(pos2(r.left() + 34.0, r.top() + 15.0), Align2::LEFT_CENTER, name, font(14.0), TEXT);
    ui.painter().galley(pos2(r.left() + 34.0, r.top() + 25.0), help_g, DIM);
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn explain(e: &OpenError) -> (String, String) {
    let s = |a: &str, b: &str| (a.to_string(), b.to_string());
    match e {
        OpenError::Locked => s(tr("El móvil está bloqueado"), tr("Desbloquéalo: hasta entonces no deja ver sus archivos.")),
        OpenError::NotFileTransfer => s(
            tr("El móvil no está en modo «Transferencia de archivos»"),
            tr("Baja las notificaciones del móvil, toca la que habla de USB y elige «Transferencia de archivos»."),
        ),
        OpenError::NoApp => s(
            tr("Falta abrir Kachiri en el móvil"),
            tr("Instala Kachiri para Android y ábrelo una vez: así prepara el sitio donde se guardan las playlists y las estrellas."),
        ),
        OpenError::Busy { file_manager: true, .. } => s(
            tr("Lo tiene abierto el explorador de archivos"),
            tr("Solo un programa a la vez puede hablar con el móvil. Kachiri puede pedirle que lo suelte; si estabas copiando algo con él, espera a que termine."),
        ),
        OpenError::Busy { by, .. } => (
            tr("Otro programa está usando el móvil").to_string(),
            if by.is_empty() {
                tr("Solo un programa a la vez puede hablar con el móvil. Cierra el que lo esté usando y vuelve a intentarlo.").to_string()
            } else {
                tf!("Solo un programa a la vez puede hablar con el móvil. Cierra «{}» y vuelve a intentarlo.", by)
            },
        ),
        OpenError::NoPermission => s(
            tr("El sistema no deja a Kachiri hablar con el móvil"),
            tr("Desenchufa el móvil y vuelve a enchufarlo. Si sigue igual, instala el paquete «libmtp» de tu distribución, que trae el permiso."),
        ),
        OpenError::Gone => s(tr("Se ha perdido la conexión con el móvil"), tr("Comprueba el cable y vuelve a intentarlo.")),
        OpenError::Other(t) => (tr("No se puede leer el móvil").to_string(), t.clone()),
    }
}

fn running_view(ui: &mut egui::Ui, p: &Progress, since: Instant, stopping: bool) {
    let frac = if p.total_bytes > 0 {
        (p.done_bytes as f64 / p.total_bytes as f64) as f32
    } else if p.files_total > 0 {
        p.files_done as f32 / p.files_total as f32
    } else {
        0.0
    };
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(3), Color32::from_gray(0x32));
    let mut on = r;
    on.set_width(r.width() * frac.clamp(0.0, 1.0));
    ui.painter().rect_filled(on, CornerRadius::same(3), ACCENT);
    ui.add_space(6.0);
    let head = if stopping {
        tr("Parando…").to_string()
    } else if p.files_total == 0 {
        tr("Empezando…").to_string()
    } else if p.current.is_empty() {
        tr("Terminando: estrellas y playlists…").to_string()
    } else {
        tf!("Canción {} de {}", (p.files_done + 1).min(p.files_total), p.files_total)
    };
    let mut right = String::new();
    if p.total_bytes > 0 {
        right = tf!("{} de {}", fmt_size(p.done_bytes), fmt_size(p.total_bytes));
        let secs = since.elapsed().as_secs_f64();
        if secs > 4.0 && p.done_bytes > 5_000_000 && p.done_bytes < p.total_bytes {
            let left = (p.total_bytes - p.done_bytes) as f64 * secs / p.done_bytes as f64;
            let left = if left < 60.0 { tr("menos de 1 min").to_string() } else { tf!("quedan {} min", (left / 60.0).ceil() as u64) };
            right = format!("{right} · {left}");
        }
    }
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    text_at(ui, r.left_center(), Align2::LEFT_CENTER, &head, font(13.0), TEXT, r.width() * 0.5);
    text_at(ui, r.right_center(), Align2::RIGHT_CENTER, &right, font(13.0), DIM, r.width() * 0.6);
    // Hueco fijo para el nombre: así la ventana no baila al pasar de una canción a otra.
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    text_at(ui, r.left_center(), Align2::LEFT_CENTER, &p.current, font(12.5), FAINT, r.width());
    ui.add_space(4.0);
    text(ui, tr("No desconectes el móvil hasta que termine."), FAINT);
}

/// Lo que va a pasar, con sus listas desplegables.
fn preview(ui: &mut egui::Ui, plan: &Plan, open: &mut HashSet<&'static str>, max_h: f32) {
    if plan.is_empty() {
        text(ui, tr("Todo está al día: no hay nada que hacer."), TEXT);
    }
    let path = |p: &std::path::Path| Cow::Owned(p.to_string_lossy().into_owned());
    fn names(v: &[String]) -> Vec<Cow<'_, str>> {
        v.iter().map(|x| x.as_str().into()).collect()
    }
    let to_pc_only = plan.mode == Some(Mode::PhoneToPc);
    let mut phone: Vec<Row> = Vec::new();
    let mut pc: Vec<Row> = Vec::new();
    if !plan.to_phone.is_empty() {
        phone.push(Row {
            key: "to_phone",
            text: tf!("Copiar {} ({})", songs_n(plan.to_phone.len()), fmt_size(plan.bytes_to_phone)),
            color: TEXT,
            items: plan.to_phone.iter().map(|x| x.1.as_str().into()).collect(),
        });
    }
    if !plan.del_phone.is_empty() {
        phone.push(Row {
            key: "del_phone",
            text: if plan.mode == Some(Mode::PcToPhone) {
                tf!("Borrar {} que no hay en el PC", songs_n(plan.del_phone.len()))
            } else {
                tf!("Borrar {} que quitaste del PC", songs_n(plan.del_phone.len()))
            },
            color: DANGER,
            items: names(&plan.del_phone),
        });
    }
    if !plan.pl_to_phone.is_empty() {
        phone.push(Row {
            key: "pl_to_phone",
            text: tf!("Poner al día {}", lists_n(plan.pl_to_phone.len())),
            color: TEXT,
            items: names(&plan.pl_to_phone),
        });
    }
    if !plan.pl_del_phone.is_empty() {
        phone.push(Row {
            key: "pl_del_phone",
            text: tf!("Borrar {}", lists_n(plan.pl_del_phone.len())),
            color: DANGER,
            items: names(&plan.pl_del_phone),
        });
    }
    if plan.stars_to_phone > 0 {
        phone.push(Row { key: "", text: stars_n(plan.stars_to_phone), color: TEXT, items: Vec::new() });
    }
    let (over, new): (Vec<_>, Vec<_>) = plan.to_pc.iter().partition(|x| x.3);
    if !new.is_empty() {
        let bytes = new.iter().map(|x| x.2).sum();
        pc.push(Row {
            key: "to_pc",
            text: tf!("Copiar {} ({})", songs_n(new.len()), fmt_size(bytes)),
            color: TEXT,
            items: new.iter().map(|x| x.0.as_str().into()).collect(),
        });
    }
    if !over.is_empty() {
        pc.push(Row {
            key: "over_pc",
            text: tf!("Sustituir {} (lo de antes va a la Papelera)", songs_n(over.len())),
            color: TEXT,
            items: over.iter().map(|x| x.0.as_str().into()).collect(),
        });
    }
    if !plan.del_pc.is_empty() {
        pc.push(Row {
            key: "del_pc",
            text: tf!("Mandar a la Papelera {} que borraste en el móvil", songs_n(plan.del_pc.len())),
            color: DANGER,
            items: plan.del_pc.iter().map(|x| path(&x.1)).collect(),
        });
    }
    if !plan.pl_to_pc.is_empty() {
        pc.push(Row {
            key: "pl_to_pc",
            text: tf!("Poner al día {}", lists_n(plan.pl_to_pc.len())),
            color: TEXT,
            items: names(&plan.pl_to_pc),
        });
    }
    if !plan.pl_del_pc.is_empty() {
        pc.push(Row {
            key: "pl_del_pc",
            text: tf!("Mandar a la Papelera {}", lists_n(plan.pl_del_pc.len())),
            color: DANGER,
            items: names(&plan.pl_del_pc),
        });
    }
    if plan.stars_to_pc > 0 {
        pc.push(Row { key: "", text: stars_n(plan.stars_to_pc), color: TEXT, items: Vec::new() });
    }
    let mut notes: Vec<Row> = Vec::new();
    if !plan.duplicates.is_empty() {
        notes.push(Row {
            key: "dup",
            text: tf!("Sin copiar {}: ya va otra con la misma carpeta y nombre", songs_n(plan.duplicates.len())),
            color: DIM,
            items: plan.duplicates.iter().map(|p| path(p)).collect(),
        });
    }
    if to_pc_only && plan.pc_only_untouched > 0 {
        notes.push(Row {
            key: "",
            text: tf!("Sin tocar {} de este equipo que no hay en el móvil", songs_n(plan.pc_only_untouched)),
            color: DIM,
            items: Vec::new(),
        });
    }
    if plan.mode != Some(Mode::PcToPhone) && plan.foreign_entries > 0 {
        notes.push(Row {
            key: "",
            text: tf!("Sin copiar {} de playlists del móvil, por estar fuera de Música/Kachiri", songs_n(plan.foreign_entries)),
            color: DIM,
            items: Vec::new(),
        });
    }
    egui::ScrollArea::vertical().id_salt("sync_plan").max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
        for (head, rows) in [(tr("EN EL MÓVIL"), phone), (tr("EN ESTE EQUIPO"), pc), (tr("A TENER EN CUENTA"), notes)] {
            if !rows.is_empty() {
                section(ui, head, rows, open);
            }
        }
    });
    if let Some(n) = plan.missing_space() {
        ui.add_space(6.0);
        warn(ui, &tf!("No cabe en el móvil: faltan {}. Haz sitio en el móvil o quita música de tu biblioteca.", fmt_size(n)));
    }
}

fn section(ui: &mut egui::Ui, head: &str, rows: Vec<Row>, open: &mut HashSet<&'static str>) {
    ui.label(egui::RichText::new(head).size(11.0).color(FAINT).extra_letter_spacing(1.2));
    for row in rows {
        let can_open = !row.items.is_empty();
        let is_open = can_open && open.contains(row.key);
        let sense = if can_open { Sense::click() } else { Sense::hover() };
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), sense);
        if can_open && resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(5), HOVER);
        }
        if can_open {
            let icon = if is_open { Icon::Down } else { Icon::Right };
            paint_icon(ui.painter(), Rect::from_center_size(pos2(r.left() + 9.0, r.center().y), vec2(12.0, 12.0)), icon, DIM);
        } else {
            ui.painter().circle_filled(pos2(r.left() + 9.0, r.center().y), 2.0, FAINT);
        }
        text_at(ui, pos2(r.left() + 22.0, r.center().y), Align2::LEFT_CENTER, &row.text, font(13.5), row.color, r.width() - 26.0);
        if can_open && resp.on_hover_cursor(CursorIcon::PointingHand).clicked() && !open.remove(row.key) {
            open.insert(row.key);
        }
        if is_open {
            // Las listas pueden ser de mil canciones: solo se pinta lo que se ve.
            let line = 18.0;
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), line * row.items.len() as f32), Sense::hover());
            let clip = ui.clip_rect();
            let first = ((clip.top() - r.top()) / line).floor().max(0.0) as usize;
            let last = (((clip.bottom() - r.top()) / line).ceil().max(0.0) as usize).min(row.items.len());
            for i in first..last {
                let y = r.top() + line * (i as f32 + 0.5);
                text_at(ui, pos2(r.left() + 22.0, y), Align2::LEFT_CENTER, &row.items[i], font(12.0), DIM, r.width() - 30.0);
            }
        }
    }
    ui.add_space(8.0);
}

fn summary(ui: &mut egui::Ui, plan: &Plan, out: &Outcome, open: &mut HashSet<&'static str>, max_h: f32) {
    let head = if out.lost {
        tr("Se ha perdido la conexión con el móvil a mitad. Lo que ya se había copiado está bien; al seguir, continúa por donde iba.")
    } else if out.cancelled {
        tr("Parado. Lo que ya se había copiado se queda; al seguir, continúa por donde iba.")
    } else if out.errors.is_empty() {
        tr("Hecho. Ya puedes desconectar el móvil.")
    } else {
        tr("Terminado, pero algunas cosas no han podido ser. Lo que falta se volverá a intentar la próxima vez.")
    };
    text(ui, head, TEXT);
    ui.add_space(8.0);
    let line = |s: String| Row { key: "", text: s, color: DIM, items: Vec::new() };
    let mut phone = Vec::new();
    let mut pc = Vec::new();
    if out.copied_to_phone > 0 {
        phone.push(line(tf!("Copiadas: {}", songs_n(out.copied_to_phone))));
    }
    if out.deleted_phone > 0 {
        phone.push(line(tf!("Borradas: {}", songs_n(out.deleted_phone))));
    }
    if out.copied_to_pc > 0 {
        pc.push(line(tf!("Copiadas: {}", songs_n(out.copied_to_pc))));
    }
    if out.trashed_pc > 0 {
        pc.push(line(tf!("En la Papelera: {}", songs_n(out.trashed_pc))));
    }
    if !out.lost && !out.cancelled {
        if !plan.pl_del_phone.is_empty() {
            phone.push(line(tf!("Borradas: {}", lists_n(plan.pl_del_phone.len()))));
        }
        if !plan.pl_del_pc.is_empty() {
            pc.push(line(tf!("En la Papelera: {}", lists_n(plan.pl_del_pc.len()))));
        }
        for (rows, lists, stars) in [
            (&mut phone, plan.pl_to_phone.len(), plan.stars_to_phone),
            (&mut pc, plan.pl_to_pc.len(), plan.stars_to_pc),
        ] {
            if lists > 0 {
                rows.push(line(tf!("Al día: {}", lists_n(lists))));
            }
            if stars > 0 {
                rows.push(line(stars_n(stars)));
            }
        }
    }
    let mut errors: Vec<Row> = Vec::new();
    if !out.errors.is_empty() {
        errors.push(Row {
            key: "errors",
            text: if out.errors.len() == 1 { tr("1 problema").to_string() } else { tf!("{} problemas", out.errors.len()) },
            color: DANGER,
            items: out.errors.iter().map(|e| e.as_str().into()).collect(),
        });
    }
    egui::ScrollArea::vertical().id_salt("sync_done").max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
        for (head, rows) in [(tr("EN EL MÓVIL"), phone), (tr("EN ESTE EQUIPO"), pc), (tr("NO HA PODIDO SER"), errors)] {
            if !rows.is_empty() {
                section(ui, head, rows, open);
            }
        }
    });
}
