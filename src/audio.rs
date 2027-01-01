//! Motor de audio en su propio hilo.
//!
//! Todo el audio se decodifica dentro de este proceso (rodio + symphonia) y sale
//! por la API nativa del sistema (WASAPI en Windows, ALSA/PipeWire en Linux).
//! Así OBS ve el ejecutable de Kachiri como la aplicación que suena.
//!
//! El hilo del motor duerme siempre que puede:
//! - Sonando: despierta una vez por segundo (vigilar que el audio avanza). La interfaz
//!   calcula la posición entre medias, sin preguntarle.
//! - En pausa o parado: nada. A los 30 s suelta el dispositivo de audio, así Kachiri deja de
//!   enviarle silencio, y al seguir abre la salida que el sistema tenga elegida en ese momento.
//! - Cambios de salida: los avisa el sistema (ver `avisos` en Windows); no se sondea.

use std::fs::File;
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::HostTrait;
use rodio::Source;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayState {
    Stopped,
    Playing,
    Paused,
}

#[derive(Clone, Debug)]
pub struct Status {
    pub token: u64,
    pub state: PlayState,
    pub pos: f64,
    pub dur: Option<f64>,
    /// Cuándo se midió `pos`. Mientras `running`, la posición real es `pos` más lo transcurrido.
    at: Instant,
    running: bool,
}

impl Status {
    /// Un estado medido ahora mismo.
    pub fn at(token: u64, state: PlayState, pos: f64, dur: Option<f64>, running: bool) -> Status {
        Status { token, state, pos, dur, at: Instant::now(), running }
    }

    /// Avanza de verdad (ni cargando, ni en pausa).
    #[cfg(test)]
    pub fn running(&self) -> bool {
        self.running
    }

    /// El mismo estado, con la posición calculada para este instante.
    pub fn now(&self) -> Status {
        let mut s = self.clone();
        if s.running {
            s.pos += s.at.elapsed().as_secs_f64();
            if let Some(d) = s.dur {
                s.pos = s.pos.min(d);
            }
            s.at = Instant::now();
        }
        s
    }
}

pub enum Event {
    Ended {
        token: u64,
        pos: f64,
    },
    Failed {
        token: u64,
        msg: String,
    },
    /// Aviso sin más consecuencias (p. ej. "esperando a la salida de audio").
    Notice(String),
}

enum Cmd {
    Load {
        path: PathBuf,
        start: f64,
        autoplay: bool,
        token: u64,
    },
    Play,
    Pause,
    Stop,
    Seek(f64),
    Volume(f32),
    SourceEnded(u64),
    /// Error de la salida número `n` (cada salida abierta lleva su número). `lost`: ya no vale y hay que reabrirla.
    DeviceError {
        n: u64,
        lost: bool,
        text: String,
    },
    /// El sistema avisa de que han cambiado los dispositivos de audio o cuál es el predeterminado.
    #[cfg_attr(not(windows), allow(dead_code))]
    DevicesChanged,
}

pub struct Audio {
    tx: mpsc::Sender<Cmd>,
    status: Arc<Mutex<Status>>,
    pub events: mpsc::Receiver<Event>,
}

impl Audio {
    /// `waker` despierta la interfaz cuando cambia algo; puede conectarse a la ventana más tarde.
    pub fn spawn(waker: crate::wake::Waker, volume: f32, log: Option<PathBuf>) -> Self {
        let (tx, rx) = mpsc::channel();
        let (ev_tx, ev_rx) = mpsc::channel();
        let status = Arc::new(Mutex::new(Status::at(0, PlayState::Stopped, 0.0, None, false)));
        let engine = Engine {
            self_tx: tx.clone(),
            events: ev_tx,
            status: status.clone(),
            waker,
            sink: None,
            player: None,
            path: None,
            token: 0,
            volume,
            state: PlayState::Stopped,
            dur: None,
            sink_gen: 0,
            sink_dev: None,
            resume: None,
            idle_since: None,
            poll: false,
            last_poll: Instant::now(),
            fail_logged: None,
            notice_logged: None,
            stall_pos: 0.0,
            stall_since: Instant::now(),
            last_pub: (0, PlayState::Stopped, None, false),
            wake_ui: false,
            log,
        };
        thread::Builder::new()
            .name("audio".into())
            .spawn(move || engine.run(rx))
            .expect("no se pudo crear el hilo de audio");
        Self {
            tx,
            status,
            events: ev_rx,
        }
    }

    pub fn load(&self, path: PathBuf, start: f64, autoplay: bool, token: u64) {
        let _ = self.tx.send(Cmd::Load {
            path,
            start,
            autoplay,
            token,
        });
    }
    pub fn play(&self) {
        let _ = self.tx.send(Cmd::Play);
    }
    pub fn pause(&self) {
        let _ = self.tx.send(Cmd::Pause);
    }
    pub fn stop(&self) {
        let _ = self.tx.send(Cmd::Stop);
    }
    pub fn seek(&self, secs: f64) {
        let _ = self.tx.send(Cmd::Seek(secs));
    }
    pub fn set_volume(&self, v: f32) {
        let _ = self.tx.send(Cmd::Volume(v));
    }
    /// Estado actual, con la posición calculada para este instante.
    pub fn status(&self) -> Status {
        self.status.lock().unwrap().now()
    }
}

/// Curva de volumen perceptual: el 50 % del slider suena a "la mitad", no casi igual que el 100 %.
fn curve(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    v * v
}

struct Engine {
    self_tx: mpsc::Sender<Cmd>,
    events: mpsc::Sender<Event>,
    status: Arc<Mutex<Status>>,
    waker: crate::wake::Waker,
    sink: Option<SinkHost>,
    player: Option<rodio::Player>,
    path: Option<PathBuf>,
    token: u64,
    volume: f32,
    state: PlayState,
    dur: Option<f64>,
    /// Número de la salida abierta ahora; los avisos de salidas anteriores se ignoran.
    sink_gen: u64,
    /// Identificador del dispositivo que era el predeterminado al abrir la salida.
    sink_dev: Option<String>,
    /// Sin salida de audio: lo que había que estar reproduciendo, para seguir en cuanto vuelva.
    resume: Option<Resume>,
    /// Desde cuándo está la salida abierta sin sonar nada (para soltarla al rato).
    idle_since: Option<Instant>,
    /// Solo si el sistema no puede avisarnos de los cambios de salida: mirarlo cada 2 s mientras suena.
    poll: bool,
    last_poll: Instant,
    fail_logged: Option<Instant>,
    notice_logged: Option<Instant>,
    stall_pos: f64,
    stall_since: Instant,
    /// Lo último publicado (para pedir que se redibuje solo cuando cambia algo).
    last_pub: (u64, PlayState, Option<u64>, bool),
    wake_ui: bool,
    log: Option<PathBuf>,
}

struct Resume {
    path: PathBuf,
    pos: f64,
    play: bool,
    token: u64,
    since: Instant,
    told: bool,
    /// Cuándo toca el siguiente intento de abrir la salida, y cuántos van.
    next_try: Instant,
    tries: u32,
}

impl Resume {
    fn new(path: PathBuf, pos: f64, play: bool, token: u64) -> Self {
        let now = Instant::now();
        Resume {
            path,
            pos,
            play,
            token,
            since: now,
            told: false,
            next_try: now,
            tries: 0,
        }
    }
}

/// Cuánto se sigue intentando abrir la salida antes de dejarlo en pausa.
const RESUME_PATIENCE: Duration = Duration::from_secs(120);
/// Tiempo en pausa (o parado) tras el que se suelta el dispositivo de audio.
const IDLE_CLOSE: Duration = Duration::from_secs(30);

impl Engine {
    fn run(mut self, rx: mpsc::Receiver<Cmd>) {
        self.watch_devices();
        loop {
            let cmd = match self.next_wake() {
                Some(w) => match rx.recv_timeout(w) {
                    Ok(c) => Some(c),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                },
                None => match rx.recv() {
                    Ok(c) => Some(c),
                    Err(_) => break,
                },
            };
            if let Some(cmd) = cmd {
                self.handle(cmd);
            }
            self.tick();
            if self.publish() || std::mem::take(&mut self.wake_ui) {
                self.waker.wake();
            }
        }
    }

    /// Cuánto puede dormir el hilo si no llega ninguna orden (None = indefinidamente).
    fn next_wake(&self) -> Option<Duration> {
        let until = |t: Instant| t.saturating_duration_since(Instant::now());
        if let Some(r) = &self.resume {
            // Sin salida: reintentar cuando toque; en pausa no hay nada que hacer.
            return r.play.then(|| until(r.next_try));
        }
        self.sink.as_ref()?;
        if self.state == PlayState::Playing {
            return Some(Duration::from_secs(1));
        }
        self.idle_since.map(|t| until(t + IDLE_CLOSE))
    }

    /// Trabajo periódico: reintentos, vigilancia y soltar la salida cuando no se usa.
    fn tick(&mut self) {
        if let Some(r) = &self.resume {
            if r.play && Instant::now() >= r.next_try {
                self.try_resume();
            }
            return;
        }
        if self.sink.is_none() {
            return;
        }
        if self.state == PlayState::Playing {
            self.idle_since = None;
            self.check_stall();
            if self.poll && self.last_poll.elapsed() >= Duration::from_secs(2) {
                self.check_default();
            }
        } else {
            let since = *self.idle_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= IDLE_CLOSE {
                self.release_output();
            }
        }
    }

    /// Pide al sistema que avise cuando cambien los dispositivos de audio.
    fn watch_devices(&mut self) {
        #[cfg(windows)]
        {
            let tx = self.self_tx.clone();
            match avisos::vigilar(move || {
                let _ = tx.send(Cmd::DevicesChanged);
            }) {
                Ok(()) => self.log("avisos de cambio de salida: activados"),
                Err(e) => {
                    self.poll = true;
                    self.log(&format!(
                        "avisos de cambio de salida: no disponibles ({e}); se comprobará cada 2 s mientras suena"
                    ));
                }
            }
        }
        // En Linux, PipeWire/PulseAudio mueven ellos mismos el audio a la salida nueva.
    }

    fn log(&self, msg: &str) {
        let Some(path) = &self.log else { return };
        use std::io::Write;
        // Que no crezca sin fin: si pasa de 64 KB, se empieza de nuevo.
        let append = std::fs::metadata(path)
            .map(|m| m.len() < 64 * 1024)
            .unwrap_or(true);
        let file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(append)
            .truncate(!append)
            .open(path);
        if let Ok(mut f) = file {
            let _ = writeln!(f, "{} {}", utc_now(), msg);
        }
    }

    fn emit(&mut self, ev: Event) {
        let _ = self.events.send(ev);
        self.wake_ui = true;
    }

    /// Si está "sonando" pero la posición no avanza en 3 s, la salida se ha muerto sin avisar
    /// (pasa en Linux si se reinicia PipeWire/PulseAudio): se vuelve a abrir.
    fn check_stall(&mut self) {
        let pos = self.pos();
        if !self.advancing() || (pos - self.stall_pos).abs() > 0.01 {
            self.stall_pos = pos;
            self.stall_since = Instant::now();
        } else if self.stall_since.elapsed() > Duration::from_secs(3) {
            self.log(&format!("la salida no avanza (posición {pos:.1} s)"));
            self.stall_since = Instant::now();
            self.rebuild();
        }
    }

    /// Si la salida abierta ya no es la que el sistema tiene como predeterminada, cambiar a la nueva.
    fn check_default(&mut self) {
        self.last_poll = Instant::now();
        if self.sink.is_none() {
            return;
        }
        let now = default_device_id();
        if now.is_some() && now != self.sink_dev {
            self.log(&format!(
                "la salida predeterminada ha cambiado ({:?} -> {:?})",
                self.sink_dev, now
            ));
            self.rebuild();
        }
    }

    fn pos(&self) -> f64 {
        if let Some(r) = &self.resume {
            return r.pos;
        }
        self.player
            .as_ref()
            .map(|p| p.get_pos().as_secs_f64())
            .unwrap_or(0.0)
    }

    /// ¿Está saliendo audio ahora mismo (y por tanto la posición avanza sola)?
    fn advancing(&self) -> bool {
        self.resume.is_none()
            && self
                .player
                .as_ref()
                .is_some_and(|p| !p.empty() && !p.is_paused())
    }

    /// Publica el estado para la interfaz. Devuelve true si ha cambiado algo que haya que redibujar.
    fn publish(&mut self) -> bool {
        let pos = self.pos();
        let running = self.state == PlayState::Playing && self.advancing();
        let key = (self.token, self.state, self.dur.map(f64::to_bits), running);
        let changed = key != self.last_pub;
        self.last_pub = key;
        let mut s = self.status.lock().unwrap();
        s.token = self.token;
        s.state = self.state;
        s.pos = pos;
        s.dur = self.dur;
        s.at = Instant::now();
        s.running = running;
        changed
    }

    fn handle(&mut self, cmd: Cmd) {
        // Dejar constancia de los avisos del sistema (como mucho una línea cada 5 s: llegan en ráfagas).
        if matches!(cmd, Cmd::DevicesChanged)
            && self
                .notice_logged
                .is_none_or(|t| t.elapsed() > Duration::from_secs(5))
        {
            self.notice_logged = Some(Instant::now());
            self.log(&format!(
                "el sistema avisa de un cambio en los dispositivos de audio (salida abierta: {})",
                if self.sink.is_some() { "sí" } else { "no" }
            ));
        }
        // Antes de ponerse a sonar, comprobar que la salida abierta sigue siendo la que usa el sistema.
        if matches!(cmd, Cmd::Play | Cmd::Load { .. }) && self.sink.is_some() {
            self.check_default();
        }
        // Sin salida de audio: se apunta lo que se pide y se aplica cuando vuelva.
        if self.resume.is_some() {
            match cmd {
                Cmd::Load {
                    path,
                    start,
                    autoplay,
                    token,
                } => {
                    let told = self.resume.as_ref().is_some_and(|r| r.told);
                    let mut r = Resume::new(path.clone(), start, autoplay, token);
                    r.told = told;
                    self.resume = Some(r);
                    self.token = token;
                    self.path = Some(path);
                    self.dur = None;
                    self.state = if autoplay {
                        PlayState::Playing
                    } else {
                        PlayState::Paused
                    };
                }
                Cmd::Play => {
                    let r = self.resume.as_mut().unwrap();
                    let now = Instant::now();
                    r.play = true;
                    r.since = now;
                    r.next_try = now;
                    r.tries = 0;
                    self.state = PlayState::Playing;
                }
                Cmd::Pause => {
                    self.resume.as_mut().unwrap().play = false;
                    self.state = PlayState::Paused;
                }
                Cmd::Seek(secs) => {
                    self.resume.as_mut().unwrap().pos = secs.max(0.0);
                    self.wake_ui = true;
                }
                Cmd::Stop => {
                    self.resume = None;
                    self.player = None;
                    self.path = None;
                    self.dur = None;
                    self.state = PlayState::Stopped;
                }
                Cmd::Volume(v) => self.volume = v,
                Cmd::DevicesChanged => {
                    // Puede que la salida ya esté lista: probar enseguida (dejando un instante
                    // para que el sistema termine, porque estos avisos llegan en ráfagas).
                    let r = self.resume.as_mut().unwrap();
                    if r.play {
                        r.next_try = r.next_try.min(Instant::now() + Duration::from_millis(150));
                    }
                }
                Cmd::SourceEnded(_) | Cmd::DeviceError { .. } => {}
            }
            return;
        }
        match cmd {
            Cmd::Load {
                path,
                start,
                autoplay,
                token,
            } => self.load(path, start, autoplay, token),
            Cmd::Play => match &self.player {
                Some(p) if !p.empty() => {
                    p.play();
                    self.state = PlayState::Playing;
                }
                _ => {
                    // La pista había terminado: volver a cargarla desde el principio.
                    if let Some(path) = self.path.clone() {
                        self.load(path, 0.0, true, self.token);
                    }
                }
            },
            Cmd::Pause => {
                if let Some(p) = &self.player {
                    if !p.empty() {
                        p.pause();
                        self.state = PlayState::Paused;
                    }
                }
            }
            Cmd::Stop => {
                self.player = None;
                self.path = None;
                self.dur = None;
                self.state = PlayState::Stopped;
            }
            Cmd::Seek(secs) => {
                let secs = secs.max(0.0);
                self.wake_ui = true;
                match &self.player {
                    Some(p) if !p.empty() => {
                        let _ = p.try_seek(Duration::from_secs_f64(secs));
                    }
                    _ => {
                        if let Some(path) = self.path.clone() {
                            self.load(path, secs, true, self.token);
                        }
                    }
                }
            }
            Cmd::Volume(v) => {
                self.volume = v;
                if let Some(p) = &self.player {
                    p.set_volume(curve(v));
                }
            }
            Cmd::SourceEnded(token) => {
                if token == self.token && self.state != PlayState::Stopped {
                    let pos = self.pos();
                    self.state = PlayState::Stopped;
                    self.player = None;
                    self.emit(Event::Ended { token, pos });
                }
            }
            Cmd::DeviceError { n, lost, text } => {
                if n == self.sink_gen {
                    self.log(&format!("aviso de la salida: {text}"));
                    if lost && self.sink.is_some() {
                        self.rebuild();
                    }
                }
            }
            Cmd::DevicesChanged => self.check_default(),
        }
    }

    fn open_sink(&mut self) -> Result<SinkHost, String> {
        self.sink_gen += 1;
        let n = self.sink_gen;
        let tx = self.self_tx.clone();
        let dev_id = default_device_id();
        match SinkHost::open(n, tx) {
            Ok(sink) => {
                self.fail_logged = None;
                self.log(&format!("salida abierta: {}", sink.info));
                self.sink_dev = dev_id;
                self.idle_since = None;
                self.last_poll = Instant::now();
                Ok(sink)
            }
            Err(e) => {
                // Mientras se reintenta, apuntar el fallo de vez en cuando, no en cada intento.
                if self
                    .fail_logged
                    .is_none_or(|t| t.elapsed() > Duration::from_secs(10))
                {
                    self.fail_logged = Some(Instant::now());
                    self.log(&format!("no se pudo abrir la salida: {e}"));
                }
                Err(e)
            }
        }
    }

    fn fail(&mut self, token: u64, msg: String) {
        self.state = PlayState::Stopped;
        self.player = None;
        self.emit(Event::Failed { token, msg });
    }

    fn load(&mut self, path: PathBuf, start: f64, autoplay: bool, token: u64) {
        // Soltar el reproductor anterior primero para que deje de sonar al instante.
        self.player = None;
        self.token = token;
        self.dur = None;
        self.state = PlayState::Stopped;
        self.path = Some(path.clone());

        if self.sink.is_none() {
            match self.open_sink() {
                Ok(s) => self.sink = Some(s),
                Err(_) => {
                    // Puede que los auriculares aún se estén conectando: esperar y seguir solos.
                    let mut r = Resume::new(path, start, autoplay, token);
                    r.tries = 1;
                    r.next_try = Instant::now() + Duration::from_millis(250);
                    self.resume = Some(r);
                    self.state = if autoplay {
                        PlayState::Playing
                    } else {
                        PlayState::Paused
                    };
                    return;
                }
            }
        }
        let file = match File::open(&path) {
            Ok(f) => f,
            Err(_) => return self.fail(token, "No se encuentra el archivo".into()),
        };
        let song = match rodio::Decoder::try_from(file) {
            Ok(d) => Some(Song::from(d)),
            Err(_) => Song::other(&path),
        };
        let Some(song) = song else {
            return self.fail(token, "Formato no soportado o archivo dañado".into());
        };
        self.dur = song.dur;

        let player = rodio::Player::connect_new(&self.sink.as_ref().unwrap().mixer);
        player.set_volume(curve(self.volume));
        if !autoplay {
            player.pause();
        }
        (song.append)(&player);
        let tx = self.self_tx.clone();
        player.append(rodio::source::EmptyCallback::new(Box::new(move || {
            let _ = tx.send(Cmd::SourceEnded(token));
        })));
        if start > 0.5 {
            let _ = player.try_seek(Duration::from_secs_f64(start));
        }
        self.player = Some(player);
        self.stall_pos = start;
        self.stall_since = Instant::now();
        self.state = if autoplay {
            PlayState::Playing
        } else {
            PlayState::Paused
        };
    }

    /// La salida de audio desapareció o cambió (auriculares conectados o desconectados, otra salida
    /// elegida en Windows, PipeWire reiniciado…): se abre la predeterminada y se sigue por donde
    /// iba. Si aún no está lista, se reintenta (cada vez más espaciado, y al momento si el sistema
    /// avisa de un cambio) hasta que lo esté.
    fn rebuild(&mut self) {
        let was = self.state;
        let pos = self.pos();
        self.log(&format!(
            "cambio de salida (estado {was:?}, posición {pos:.1} s)"
        ));
        self.player = None;
        self.sink = None;
        self.sink_dev = None;
        self.idle_since = None;
        match (self.path.clone(), was) {
            // En pausa no se abre nada todavía: se abrirá al darle a reproducir.
            (Some(path), PlayState::Playing | PlayState::Paused) => {
                self.resume = Some(Resume::new(
                    path,
                    pos,
                    was == PlayState::Playing,
                    self.token,
                ));
            }
            _ => {
                self.state = PlayState::Stopped;
            }
        }
    }

    /// Lleva un rato en pausa o parado: soltar el dispositivo. Mientras no suena nada, Kachiri no
    /// le envía silencio ni mantiene despierto el audio del sistema; al seguir se abre la salida
    /// que haya elegida en ese momento.
    fn release_output(&mut self) {
        let pos = self.pos();
        let loaded = self.player.as_ref().is_some_and(|p| !p.empty());
        self.player = None;
        self.sink = None;
        self.sink_dev = None;
        self.idle_since = None;
        if let (Some(path), PlayState::Paused, true) = (self.path.clone(), self.state, loaded) {
            self.resume = Some(Resume::new(path, pos, false, self.token));
        }
        self.log("salida cerrada (30 s sin sonar)");
    }

    /// Intenta abrir la salida y seguir con la canción apuntada.
    fn try_resume(&mut self) {
        let Some(r) = &self.resume else { return };
        if !r.play {
            return;
        }
        match self.open_sink() {
            Ok(s) => {
                self.sink = Some(s);
                let r = self.resume.take().unwrap();
                if r.told {
                    self.emit(Event::Notice("Salida de audio recuperada".into()));
                }
                self.load(r.path, r.pos, r.play, r.token);
            }
            Err(e) => {
                let r = self.resume.as_mut().unwrap();
                // Reintentos cada vez más espaciados: 0,25 s, 0,5 s, 1 s y luego cada 2 s.
                r.tries += 1;
                let delay = Duration::from_millis(250u64 << (r.tries - 1).min(3));
                r.next_try = Instant::now() + delay;
                let mut ev = None;
                if !r.told && r.since.elapsed() > Duration::from_secs(3) {
                    r.told = true;
                    ev = Some(Event::Notice("Esperando a la salida de audio…".into()));
                }
                if r.since.elapsed() > RESUME_PATIENCE {
                    // Mucho rato sin salida: se queda en pausa; al darle a reproducir se vuelve a intentar.
                    r.play = false;
                    self.state = PlayState::Paused;
                    ev = Some(Event::Failed {
                        token: r.token,
                        msg: format!("No hay salida de audio ({e})"),
                    });
                }
                if let Some(ev) = ev {
                    self.emit(ev);
                }
            }
        }
    }
}

/// Una canción abierta, lista para dársela al reproductor, la decodifique quien la decodifique.
struct Song {
    dur: Option<f64>,
    append: Box<dyn FnOnce(&rodio::Player)>,
}

impl Song {
    fn from(source: impl Source + Send + 'static) -> Song {
        Song { dur: source.total_duration().map(|d| d.as_secs_f64()), append: Box::new(move |p| p.append(source)) }
    }

    /// Lo que el decodificador general no sabe abrir: Opus (notas de voz, .opus, muchos .ogg), que tiene
    /// el suyo, y en Windows lo que sepa decodificar el propio sistema (AAC).
    fn other(path: &std::path::Path) -> Option<Song> {
        if let Some(opus) = crate::opus::OpusSource::open(path) {
            return Some(Song::from(opus));
        }
        #[cfg(windows)]
        if let Some(windows) = crate::mf::WindowsSource::open(path) {
            return Some(Song::from(windows));
        }
        None
    }
}

/// Una salida de audio abierta en su propio hilo, que la mantiene viva hasta que se suelta.
///
/// Abrir cada salida en un hilo nuevo hace que cada cambio de dispositivo sea como arrancar de
/// cero, sin estado heredado del intento anterior.
struct SinkHost {
    mixer: rodio::mixer::Mixer,
    info: String,
    stop: Option<mpsc::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl SinkHost {
    fn open(n: u64, tx: mpsc::Sender<Cmd>) -> Result<SinkHost, String> {
        let (res_tx, res_rx) = mpsc::channel::<Result<(rodio::mixer::Mixer, String), String>>();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let thread = thread::Builder::new()
            .name(format!("salida-{n}"))
            .spawn(move || {
                let (sink, name) = match open_device_sink(n, tx) {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = res_tx.send(Err(e));
                        return;
                    }
                };
                let c = sink.config();
                let info = format!(
                    "{name} ({} Hz, {} canales)",
                    c.sample_rate(),
                    c.channel_count()
                );
                if res_tx.send(Ok((sink.mixer().clone(), info))).is_err() {
                    return; // nadie la quiere ya
                }
                // Mantener la salida abierta hasta que el motor la suelte.
                let _ = stop_rx.recv();
                drop(sink);
            })
            .map_err(|e| e.to_string())?;
        match res_rx.recv_timeout(Duration::from_secs(15)) {
            Ok(Ok((mixer, info))) => Ok(SinkHost {
                mixer,
                info,
                stop: Some(stop_tx),
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => Err("el dispositivo no responde".into()),
        }
    }
}

impl Drop for SinkHost {
    fn drop(&mut self) {
        // Cerrar la salida y esperar a que se suelte antes de abrir otra.
        self.stop.take();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Abre la salida que el sistema tiene elegida ahora mismo. Devuelve también su nombre.
///
/// En Linux se habla directamente con PipeWire (el sistema de sonido de las distribuciones
/// actuales); si no está en marcha, cpal pasa solo a ALSA, que funciona en cualquier sistema.
fn open_device_sink(
    n: u64,
    tx: mpsc::Sender<Cmd>,
) -> Result<(rodio::MixerDeviceSink, String), String> {
    use cpal::traits::DeviceTrait;
    let host = cpal::default_host();
    let default = host.default_output_device();
    // En Windows se abre el dispositivo concreto que ahora es el predeterminado, no el alias
    // "predeterminado": con el alias, cpal 0.18 deja hilos del sistema en un modo COM que luego
    // hace fallar la reapertura ("No se puede cambiar el modo de subproceso…") hasta reiniciar.
    // Del cambio de predeterminado nos enteramos por los avisos de Windows (módulo `avisos`).
    let specific = if cfg!(windows) {
        let id = default
            .as_ref()
            .and_then(|d| d.id().ok())
            .map(|i| i.to_string());
        id.and_then(|id| {
            host.output_devices()
                .ok()?
                .find(|d| d.id().ok().map(|i| i.to_string()).as_deref() == Some(id.as_str()))
        })
    } else {
        None
    };
    let device = specific
        .or(default)
        .ok_or_else(|| "no hay ninguna salida de audio".to_string())?;
    // Nombre legible para el registro: "Auriculares (Pixel Buds Pro) [id]".
    let id = device.id().map(|i| i.to_string()).unwrap_or_default();
    let name = match device.description() {
        Ok(d) => format!("{} [{id}]", d.name()),
        Err(_) => id,
    };
    let mut sink = rodio::DeviceSinkBuilder::from_device(device)
        .map_err(|e| err_text(&e))?
        // Que el sistema elija el tamaño del búfer: algunos auriculares Bluetooth rechazan uno fijo.
        .with_buffer_size(cpal::BufferSize::Default)
        .with_error_callback({
            let mut last_note: Option<Instant> = None;
            move |err: cpal::Error| {
                use cpal::ErrorKind::*;
                let lost = matches!(
                    err.kind(),
                    DeviceNotAvailable | StreamInvalidated | HostUnavailable
                );
                // Los avisos sin importancia pueden llegar a cientos por segundo: como mucho uno cada minuto.
                if !lost && last_note.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
                    return;
                }
                last_note = Some(Instant::now());
                let _ = tx.send(Cmd::DeviceError {
                    n,
                    lost,
                    text: format!("{:?}: {}", err.kind(), err_text(&err)),
                });
            }
        })
        .open_sink_or_fallback()
        .map_err(|e| err_text(&e))?;
    sink.log_on_drop(false);
    Ok((sink, name))
}

/// Identificador del dispositivo de salida predeterminado ahora mismo.
///
/// Solo hace falta en Windows: allí Kachiri abre un dispositivo concreto y tiene que saber si el
/// predeterminado ha pasado a ser otro. En Linux el servidor de sonido (PipeWire o PulseAudio)
/// mueve él mismo el audio a la salida nueva, sin cortes, así que no hay nada que comparar.
#[cfg(windows)]
fn default_device_id() -> Option<String> {
    use cpal::traits::DeviceTrait;
    cpal::default_host()
        .default_output_device()
        .and_then(|d| d.id().ok())
        .map(|id| id.to_string())
}

#[cfg(not(windows))]
fn default_device_id() -> Option<String> {
    None
}

/// Texto de un error con sus causas ("No se pudo abrir: el dispositivo está ocupado").
fn err_text<E: std::error::Error + ?Sized>(e: &E) -> String {
    let mut s = e.to_string();
    let mut src = e.source();
    while let Some(c) = src {
        s.push_str(": ");
        s.push_str(&c.to_string());
        src = c.source();
    }
    s
}

/// Fecha y hora UTC sin dependencias ("2026-12-17 18:30:05 UTC").
fn utc_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as i64;
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // Algoritmo de días civiles (Howard Hinnant).
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Avisos de Windows cuando cambian los dispositivos de audio.
///
/// Es la vía que Windows ofrece para esto (IMMNotificationClient): Kachiri se apunta una vez y
/// Windows llama cuando el usuario elige otra salida o se conecta/desconecta un dispositivo.
/// No hay que preguntar cada cierto tiempo.
#[cfg(windows)]
mod avisos {
    use std::sync::mpsc;
    use std::time::Duration;

    use windows::core::{implement, PCWSTR};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
        IMMNotificationClient_Impl, MMDeviceEnumerator, DEVICE_STATE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    #[implement(IMMNotificationClient)]
    struct Cliente(Box<dyn Fn() + Send + Sync>);

    // Estas funciones las llama Windows desde sus propios hilos: solo dejan el aviso en la cola
    // del motor y vuelven (nada de COM ni esperas aquí dentro).
    #[allow(non_snake_case)]
    impl IMMNotificationClient_Impl for Cliente_Impl {
        fn OnDefaultDeviceChanged(
            &self,
            flow: EDataFlow,
            role: ERole,
            _id: &PCWSTR,
        ) -> windows::core::Result<()> {
            if flow == eRender && role == eConsole {
                (self.0)();
            }
            Ok(())
        }
        fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> windows::core::Result<()> {
            (self.0)();
            Ok(())
        }
        fn OnDeviceAdded(&self, _id: &PCWSTR) -> windows::core::Result<()> {
            (self.0)();
            Ok(())
        }
        fn OnDeviceRemoved(&self, _id: &PCWSTR) -> windows::core::Result<()> {
            (self.0)();
            Ok(())
        }
        fn OnPropertyValueChanged(&self, _id: &PCWSTR, _key: &PROPERTYKEY) -> windows::core::Result<()> {
            Ok(())
        }
    }

    /// Se apunta a los avisos y devuelve cuando el registro está hecho (o ha fallado).
    /// El registro vive en un hilo propio, dormido, hasta que se cierra Kachiri.
    pub fn vigilar(aviso: impl Fn() + Send + Sync + 'static) -> Result<(), String> {
        let (tx, rx) = mpsc::channel::<Result<(), String>>();
        std::thread::Builder::new()
            .name("avisos-audio".into())
            .spawn(move || {
                let registro = (|| unsafe {
                    // Apartamento multihilo: este hilo no tiene que atender mensajes de ventana.
                    CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
                    let enumerador: IMMDeviceEnumerator =
                        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                    let cliente: IMMNotificationClient = Cliente(Box::new(aviso)).into();
                    enumerador.RegisterEndpointNotificationCallback(&cliente)?;
                    Ok::<_, windows::core::Error>((enumerador, cliente))
                })();
                match registro {
                    Ok(_vivo) => {
                        let _ = tx.send(Ok(()));
                        // Mantener vivo el registro mientras dure el proceso.
                        loop {
                            std::thread::park();
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| "sin respuesta".to_string())?
    }
}
