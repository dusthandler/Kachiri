//! Teclas multimedia y controles del sistema.
//!
//! Con esto responden a Kachiri las teclas de reproducir/pausa/siguiente/anterior del teclado, los
//! botones de los auriculares y los controles que trae el propio sistema (el panel multimedia de
//! Windows; en Linux, el del escritorio, KDE Connect, `playerctl`… todo lo que hable MPRIS), que
//! además muestran qué está sonando. No hay atajos globales propios ni se escucha el teclado:
//! es el sistema quien avisa, igual que a cualquier otro reproductor.
//!
//! Si el sistema no ofrece el servicio (un Linux sin D-Bus de sesión, p. ej.), Kachiri sigue
//! funcionando igual, sin esta parte.

use std::ffi::c_void;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig};

use crate::audio::PlayState;
use crate::wake::Waker;

/// Lo que se le cuenta al sistema sobre la canción actual.
struct NowPlaying {
    title: String,
    artist: String,
    album: String,
    dur: Option<f64>,
}

pub struct Media {
    controls: Option<MediaControls>,
    rx: mpsc::Receiver<MediaControlEvent>,
    shown: Option<NowPlaying>,
    /// Último estado comunicado: (estado, posición, cuándo).
    told: Option<(PlayState, f64, Instant)>,
}

impl Media {
    /// `hwnd`: la ventana de Kachiri (Windows lo necesita para saber de quién son los controles).
    pub fn new(hwnd: Option<*mut c_void>, waker: Waker) -> Self {
        let (tx, rx) = mpsc::channel();
        let mut controls = if cfg!(windows) && hwnd.is_none() {
            None
        } else {
            MediaControls::new(PlatformConfig { display_name: crate::app::NAME, dbus_name: crate::app::ID, hwnd }).ok()
        };
        if let Some(c) = controls.as_mut() {
            let attached = c.attach(move |ev: MediaControlEvent| {
                let _ = tx.send(ev);
                waker.wake();
            });
            if attached.is_err() {
                controls = None;
            }
        }
        Self { controls, rx, shown: None, told: None }
    }

    /// Órdenes llegadas del sistema desde la última vez.
    pub fn events(&self) -> Vec<MediaControlEvent> {
        self.rx.try_iter().collect()
    }

    /// Pone al día lo que ve el sistema. Solo le habla cuando algo ha cambiado: otra canción,
    /// otro estado, o un salto dentro de la canción.
    /// `now`: (título, artista, álbum, duración) de la canción actual.
    pub fn update(&mut self, now: Option<(&str, &str, &str, Option<f64>)>, state: PlayState, pos: f64) {
        let Some(c) = self.controls.as_mut() else { return };
        let same = match (&self.shown, now) {
            (None, None) => true,
            (Some(s), Some((t, a, al, d))) => s.title == t && s.artist == a && s.album == al && s.dur == d,
            _ => false,
        };
        if !same {
            let _ = match now {
                Some((title, artist, album, dur)) => c.set_metadata(MediaMetadata {
                    title: Some(title),
                    artist: (!artist.is_empty()).then_some(artist),
                    album: (!album.is_empty()).then_some(album),
                    duration: dur.filter(|d| d.is_finite() && *d > 0.0).map(Duration::from_secs_f64),
                    cover_url: None,
                }),
                None => c.set_metadata(MediaMetadata::default()),
            };
            self.shown = now.map(|(t, a, al, dur)| NowPlaying { title: t.into(), artist: a.into(), album: al.into(), dur });
            self.told = None;
        }
        let state = if now.is_none() { PlayState::Stopped } else { state };
        let jumped = match self.told {
            None => true,
            Some((s, p, at)) => {
                let expected = if s == PlayState::Playing { p + at.elapsed().as_secs_f64() } else { p };
                s != state || (pos - expected).abs() > 1.5
            }
        };
        if jumped {
            let progress = Some(MediaPosition(Duration::from_secs_f64(pos.max(0.0))));
            let _ = c.set_playback(match state {
                PlayState::Playing => MediaPlayback::Playing { progress },
                PlayState::Paused => MediaPlayback::Paused { progress },
                PlayState::Stopped => MediaPlayback::Stopped,
            });
            self.told = Some((state, pos, Instant::now()));
        }
    }
}
