//! Emitir, en la interfaz: el botón junto al volumen, la lista de altavoces y por dónde sale el
//! sonido en cada momento (este equipo o el altavoz elegido).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, CornerRadius, CursorIcon, Rect, Sense, UiBuilder, pos2, vec2};

use crate::audio::{Event, PlayState, Status};
use crate::cast::{Cast, CastEvent, Media, Speaker, mdns};
use crate::i18n::tr;
use crate::library::Track;
use crate::theme::*;
use crate::{Act, App};

/// Lo que dura una búsqueda (ver `mdns::search`).
const SEARCH: Duration = Duration::from_secs(8);

#[derive(Default)]
pub struct Casting {
    session: Option<Cast>,
    /// Conectado del todo: el sonido ya sale por el altavoz.
    ready: bool,
    /// Al conectar, que siga sonando (se cambia de un altavoz a otro con la música puesta).
    resume: bool,
    /// Altavoces vistos, y si han contestado en la última búsqueda.
    speakers: Vec<(Speaker, bool)>,
    search: Option<Search>,
}

struct Search {
    rx: mpsc::Receiver<Speaker>,
    stop: Arc<AtomicBool>,
    since: Instant,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub fn media_of(t: &Track) -> Media {
    Media { path: t.path.clone(), title: t.title.clone(), artist: t.artist.clone(), album: t.album.clone(), dur: t.dur }
}

impl App {
    // ------------------------------------------------------------ la salida del sonido

    /// El altavoz por el que suena, si se está emitiendo.
    pub fn casting(&self) -> Option<&Cast> {
        self.cast.session.as_ref().filter(|_| self.cast.ready)
    }

    pub fn out_status(&self) -> Status {
        self.casting().map_or_else(|| self.audio.status(), Cast::status)
    }

    pub fn out_volume(&self) -> (f32, bool) {
        self.casting().map_or((self.cfg.volume, self.cfg.muted), |c| (c.volume().level, c.volume().muted))
    }

    /// Carga una canción con el número de turno actual (`token`).
    pub fn out_load(&self, song: Media, start: f64, play: bool) {
        match self.casting() {
            Some(c) => c.load(song, start, play, self.token),
            None => self.audio.load(song.path, start, play, self.token),
        }
    }

    pub fn out_play(&self) {
        self.casting().map_or_else(|| self.audio.play(), Cast::play)
    }

    pub fn out_pause(&self) {
        self.casting().map_or_else(|| self.audio.pause(), Cast::pause)
    }

    pub fn out_stop(&self) {
        self.casting().map_or_else(|| self.audio.stop(), Cast::stop)
    }

    pub fn out_seek(&self, secs: f64) {
        self.casting().map_or_else(|| self.audio.seek(secs), |c| c.seek(secs))
    }

    // ------------------------------------------------------------ cambiar de salida

    pub fn cast_to(&mut self, speaker: Speaker) {
        if self.cast.session.as_ref().is_some_and(|c| c.speaker.id == speaker.id) {
            return;
        }
        // De un altavoz a otro: el primero se calla ya, y la música sigue cuando conteste el segundo.
        let playing = self.cast.ready && self.status().0 == PlayState::Playing;
        self.cast_end(false);
        self.cast.resume = playing;
        self.cast.session = Some(Cast::connect(speaker, self.waker.clone()));
    }

    /// Dejar de emitir: la canción vuelve a este equipo por donde iba (sonando solo si `play`).
    pub fn cast_end(&mut self, play: bool) {
        let (state, pos, _) = self.status();
        let was_ready = std::mem::take(&mut self.cast.ready);
        if self.cast.session.take().is_none() || !was_ready || state == PlayState::Stopped {
            return;
        }
        let Some(song) = self.now.and_then(|n| self.track(n)).map(media_of) else { return };
        self.token += 1;
        self.resume_pos = Some(pos);
        self.out_load(song, pos, play && state == PlayState::Playing);
    }

    /// Lo que haya contado el altavoz. Devuelve lo que se trata igual que si sonara aquí.
    pub fn cast_tick(&mut self) -> Vec<Event> {
        let Some(c) = &self.cast.session else { return Vec::new() };
        let mut out = Vec::new();
        for ev in c.events.try_iter().collect::<Vec<_>>() {
            match ev {
                CastEvent::Ready => {
                    let (state, pos, _) = self.status();
                    let play = std::mem::take(&mut self.cast.resume) || state == PlayState::Playing;
                    if state != PlayState::Stopped {
                        self.audio.stop();
                    }
                    self.cast.ready = true;
                    if let (true, Some(song)) = (state != PlayState::Stopped, self.now.and_then(|n| self.track(n)).map(media_of)) {
                        self.token += 1;
                        self.out_load(song, pos, play);
                    }
                }
                CastEvent::Gone(why) => {
                    let name = self.cast.session.as_ref().map(|c| c.speaker.name.clone()).unwrap_or_default();
                    // En pausa: nadie espera que de pronto suene el ordenador.
                    self.cast_end(false);
                    self.cast.resume = false;
                    self.notify(format!("{name}: {why}"));
                }
                CastEvent::Play(ev) => out.push(ev),
            }
        }
        out
    }

    /// Al cerrar Kachiri, el altavoz deja de sonar (la música salía de aquí).
    pub fn cast_finish(&mut self) {
        if let Some(c) = self.cast.session.take() {
            c.finish();
        }
    }

    // ------------------------------------------------------------ el botón y la lista

    pub fn cast_button(&mut self, ui: &mut egui::Ui, rect: Rect, vol_bar: Rect) {
        let name = self.cast.session.as_ref().map(|c| c.speaker.name.clone());
        let tip = match &name {
            Some(n) if self.cast.ready => tf!("Emitiendo en {}", n),
            Some(n) => tf!("Conectando con {}…", n),
            None => tr("Emitir en un altavoz o una tele").to_string(),
        };
        let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
        let r = icon_button(&mut child, rect.width(), Icon::Cast, self.cast.session.is_some(), &tip);
        // Dónde suena, siempre a la vista bajo el volumen.
        if let Some(n) = &name {
            let right = pos2(vol_bar.right(), vol_bar.bottom() + 12.0);
            let color = if self.cast.ready { ACCENT } else { DIM };
            text_at(ui, right, Align2::RIGHT_CENTER, n, font(11.5), color, vol_bar.right() - rect.left());
        }
        let shown = egui::Popup::menu(&r).width(270.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| self.speaker_list(ui));
        if shown.is_none() {
            self.cast.search = None;
        }
    }

    fn start_search(&mut self) {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let waker = self.waker.clone();
        self.cast.speakers.iter_mut().for_each(|s| s.1 = false);
        mdns::search(
            move |s| {
                let _ = tx.send(s);
                waker.wake();
            },
            stop.clone(),
        );
        self.cast.search = Some(Search { rx, stop, since: Instant::now() });
    }

    fn speaker_list(&mut self, ui: &mut egui::Ui) {
        if self.cast.search.is_none() {
            self.start_search();
        }
        let Some(search) = &self.cast.search else { return };
        let found: Vec<Speaker> = search.rx.try_iter().collect();
        let left = SEARCH.saturating_sub(search.since.elapsed());
        let list = &mut self.cast.speakers;
        for s in found {
            match list.iter_mut().find(|(o, _)| o.id == s.id) {
                Some(o) => *o = (s, true),
                None => list.push((s, true)),
            }
        }
        list.sort_by_cached_key(|(s, _)| (s.name.to_lowercase(), s.id.clone()));
        let current = self.cast.session.as_ref().map(|c| c.speaker.clone());
        if left.is_zero() {
            // Los de otras veces que ya no contestan se quitan al acabar.
            list.retain(|(s, seen)| *seen || current.as_ref().is_some_and(|c| c.id == s.id));
        } else {
            ui.ctx().request_repaint_after(left + Duration::from_millis(50));
        }

        ui.add_space(4.0);
        ui.label(egui::RichText::new(tr("DÓNDE SUENA")).size(11.0).color(FAINT));
        ui.add_space(4.0);
        if speaker_row(ui, tr("Este equipo"), "", current.is_none(), false).clicked() {
            if current.is_some() {
                self.acts.push(Act::CastHere);
            }
            ui.close();
        }
        for (s, _) in &self.cast.speakers {
            let on = current.as_ref().is_some_and(|c| c.id == s.id);
            if speaker_row(ui, &s.name, &s.model, on, on && !self.cast.ready).clicked() {
                self.acts.push(Act::CastTo(s.clone()));
                ui.close();
            }
        }
        ui.add_space(6.0);
        if !left.is_zero() {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.add(egui::Spinner::new().size(12.0).color(ACCENT));
                ui.label(egui::RichText::new(tr("Buscando altavoces…")).size(12.5).color(DIM));
            });
        } else {
            if self.cast.speakers.is_empty() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(tr("No se ve ninguno. El altavoz tiene que estar encendido y en la misma red que este equipo.")).size(12.5).color(DIM),
                    )
                    .wrap(),
                );
                ui.add_space(4.0);
            }
            if ui.add(egui::Button::new(egui::RichText::new(tr("Buscar otra vez")).size(12.5)).frame(false)).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                self.start_search();
            }
        }
        ui.add_space(4.0);
    }
}

fn speaker_row(ui: &mut egui::Ui, name: &str, model: &str, on: bool, busy: bool) -> egui::Response {
    let h = if model.is_empty() { 34.0 } else { 42.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(6), HOVER);
    }
    let mark = Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), vec2(14.0, 14.0));
    if busy {
        ui.put(mark, egui::Spinner::new().size(13.0).color(ACCENT));
    } else if on {
        paint_icon(ui.painter(), mark, Icon::Check, ACCENT);
    }
    let w = rect.width() - 44.0;
    let x = rect.left() + 34.0;
    let color = if on { ACCENT } else { TEXT };
    if model.is_empty() {
        text_at(ui, pos2(x, rect.center().y), Align2::LEFT_CENTER, name, font(14.0), color, w);
    } else {
        text_at(ui, pos2(x, rect.top() + 14.0), Align2::LEFT_CENTER, name, font(14.0), color, w);
        text_at(ui, pos2(x, rect.top() + 30.0), Align2::LEFT_CENTER, model, font(11.5), DIM, w);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}
