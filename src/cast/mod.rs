//! Emitir a un altavoz o una tele con Google Cast.
//!
//! El altavoz se descarga la canción de este equipo (ver `server`) y la toca él; por la conexión
//! (ver `conn`) solo van las órdenes y el estado. Hacia el resto de Kachiri es un reproductor más,
//! con las mismas órdenes que el motor de audio: cargar, seguir, pausar, saltar, volumen.
//!
//! Todo ocurre en un hilo propio, que solo existe mientras se emite.

mod awake;
mod conn;
mod convert;
pub mod mdns;
mod server;

use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::audio::{Event, PlayState, Status};
use crate::i18n::tr;
use crate::wake::Waker;
use conn::{Conn, Message};
use server::{Body, Item, Server};

#[derive(Clone, Debug, PartialEq)]
pub struct Speaker {
    pub id: String,
    pub name: String,
    pub model: String,
    pub addr: SocketAddr,
}

/// Lo que se le cuenta al altavoz de una canción (lo enseñan los que tienen pantalla).
pub struct Media {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub dur: Option<f64>,
}

pub enum CastEvent {
    /// Conectado: ya se le puede mandar música.
    Ready,
    /// Se acabó (no se pudo conectar, se perdió la conexión o lo pararon desde otro sitio).
    Gone(String),
    Play(Event),
}

enum Cmd {
    Load { media: Media, start: f64, autoplay: bool, token: u64 },
    Play,
    Pause,
    Stop,
    Seek(f64),
    Volume(f32),
    Mute(bool),
    From(Option<Message>),
    Quit,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Volume {
    pub level: f32,
    pub muted: bool,
}

pub struct Cast {
    pub speaker: Speaker,
    pub events: mpsc::Receiver<CastEvent>,
    tx: mpsc::Sender<Cmd>,
    status: Arc<Mutex<Status>>,
    volume: Arc<Mutex<Volume>>,
    ended: mpsc::Receiver<()>,
}

impl Cast {
    pub fn connect(speaker: Speaker, waker: Waker) -> Cast {
        let (tx, rx) = mpsc::channel();
        let (ev_tx, events) = mpsc::channel();
        let (end_tx, ended) = mpsc::channel();
        let status = Arc::new(Mutex::new(Status::at(0, PlayState::Stopped, 0.0, None, false)));
        let volume = Arc::new(Mutex::new(Volume { level: 0.5, muted: false }));
        let (addr, self_tx, st, vol) = (speaker.addr, tx.clone(), status.clone(), volume.clone());
        let _ = thread::Builder::new().name("emitir".into()).spawn(move || {
            let out = Out { events: ev_tx, waker };
            if let Err(why) = run(addr, self_tx, rx, st.clone(), vol, &out) {
                out.send(CastEvent::Gone(why));
            }
            let _ = end_tx.send(());
        });
        Cast { speaker, events, tx, status, volume, ended }
    }

    pub fn load(&self, media: Media, start: f64, autoplay: bool, token: u64) {
        // Visible desde ya, sin esperar al altavoz.
        *self.status.lock().unwrap() =
            Status::at(token, if autoplay { PlayState::Playing } else { PlayState::Paused }, start, media.dur, false);
        let _ = self.tx.send(Cmd::Load { media, start, autoplay, token });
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
    pub fn set_volume(&self, level: f32) {
        *self.volume.lock().unwrap() = Volume { level, muted: false };
        let _ = self.tx.send(Cmd::Volume(level));
    }
    pub fn set_muted(&self, muted: bool) {
        self.volume.lock().unwrap().muted = muted;
        let _ = self.tx.send(Cmd::Mute(muted));
    }
    pub fn volume(&self) -> Volume {
        *self.volume.lock().unwrap()
    }
    pub fn status(&self) -> Status {
        self.status.lock().unwrap().now()
    }

    /// Al cerrar Kachiri: dejar el altavoz callado antes de irse, sin esperar más de la cuenta.
    pub fn finish(self) {
        let _ = self.tx.send(Cmd::Quit);
        let _ = self.ended.recv_timeout(Duration::from_millis(1500));
    }
}

impl Drop for Cast {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Quit);
    }
}

struct Out {
    events: mpsc::Sender<CastEvent>,
    waker: Waker,
}

impl Out {
    fn send(&self, ev: CastEvent) {
        let _ = self.events.send(ev);
        self.waker.wake();
    }
}

// ------------------------------------------------------------------------- la sesión

const NS_CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
const NS_HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
const NS_RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
const NS_MEDIA: &str = "urn:x-cast:com.google.cast.media";
const PLATFORM: &str = "receiver-0";
/// El reproductor de Google que llevan todos los altavoces y teles con Cast.
const RECEIVER_APP: &str = "CC1AD845";

const PING: Duration = Duration::from_secs(5);
/// Sin noticias durante este tiempo, el altavoz se da por perdido.
const LOST: Duration = Duration::from_secs(16);
/// Hay teles que tardan en despertar.
const LAUNCH: Duration = Duration::from_secs(30);
/// Al arrastrar el volumen no se manda cada paso, solo unos cuantos por segundo.
const VOLUME_STEP: Duration = Duration::from_millis(120);

/// La canción que tiene puesta el altavoz.
struct Loaded {
    token: u64,
    url: String,
    request: i64,
    /// Número que le da el altavoz; hasta que llega, las órdenes se quedan apuntadas.
    session: Option<i64>,
    want_play: bool,
    want_seek: Option<f64>,
    dur: Option<f64>,
    /// Ya terminó o falló: no se avisa dos veces.
    over: bool,
}

struct Session<'a> {
    conn: Conn,
    server: Server,
    status: Arc<Mutex<Status>>,
    volume: Arc<Mutex<Volume>>,
    out: &'a Out,
    app: Option<(String, String)>, // sesión y dirección de la app del altavoz
    request: i64,
    loaded: Option<Loaded>,
    volume_wanted: Option<f32>,
    volume_sent: Instant,
    awake: Option<awake::Awake>,
}

type End = Result<(), String>;

fn lost() -> String {
    tr("Se ha perdido la conexión con el altavoz").into()
}

fn run(
    addr: SocketAddr,
    tx: mpsc::Sender<Cmd>,
    rx: mpsc::Receiver<Cmd>,
    status: Arc<Mutex<Status>>,
    volume: Arc<Mutex<Volume>>,
    out: &Out,
) -> End {
    let no = |_: io::Error| -> String { tr("No se ha podido conectar con el altavoz").into() };
    convert::sweep();
    let conn = Conn::open(addr).map_err(no)?;
    conn.listen(move |m| {
        let _ = tx.send(Cmd::From(m));
    })
    .map_err(no)?;
    let server = Server::start(conn.local_ip().map_err(no)?).map_err(no)?;
    let old = Instant::now().checked_sub(Duration::from_secs(10)).unwrap_or_else(Instant::now);
    let mut s = Session { conn, server, status, volume, out, app: None, request: 0, loaded: None, volume_wanted: None, volume_sent: old, awake: None };
    s.conn.send(PLATFORM, NS_CONNECTION, &json!({"type": "CONNECT", "origin": {}})).map_err(no)?;
    s.ask(PLATFORM, NS_RECEIVER, json!({"type": "LAUNCH", "appId": RECEIVER_APP})).map_err(no)?;

    let begun = Instant::now();
    let (mut heard, mut ping) = (Instant::now(), Instant::now() + PING);
    loop {
        let now = Instant::now();
        if now >= ping {
            s.conn.send(PLATFORM, NS_HEARTBEAT, &json!({"type": "PING"})).map_err(|_| lost())?;
            ping = now + PING;
        }
        if now.duration_since(heard) > LOST {
            return Err(lost());
        }
        if s.app.is_none() && now.duration_since(begun) > LAUNCH {
            return Err(tr("El altavoz no contesta").into());
        }
        let mut until = ping;
        if let Some(v) = s.volume_wanted {
            let due = s.volume_sent + VOLUME_STEP;
            if now >= due {
                s.volume_wanted = None;
                s.volume_sent = now;
                s.ask(PLATFORM, NS_RECEIVER, json!({"type": "SET_VOLUME", "volume": {"level": v, "muted": false}})).map_err(|_| lost())?;
            } else {
                until = until.min(due);
            }
        }
        let cmd = match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(c) => c,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => Cmd::Quit,
        };
        match cmd {
            Cmd::Quit => {
                s.leave(&rx);
                return Ok(());
            }
            Cmd::From(None) => return Err(lost()),
            Cmd::From(Some(m)) => {
                heard = Instant::now();
                s.receive(m)?;
            }
            other => s.order(other).map_err(|_| lost())?,
        }
    }
}

impl Session<'_> {
    fn ask(&mut self, dest: &str, ns: &str, mut body: Value) -> io::Result<i64> {
        self.request += 1;
        body["requestId"] = self.request.into();
        self.conn.send(dest, ns, &body)?;
        Ok(self.request)
    }

    /// Una orden para la canción puesta.
    fn media(&mut self, mut body: Value) -> io::Result<()> {
        let Some(session) = self.loaded.as_ref().filter(|l| !l.over).and_then(|l| l.session) else { return Ok(()) };
        let Some((_, transport)) = self.app.clone() else { return Ok(()) };
        body["mediaSessionId"] = session.into();
        self.ask(&transport, NS_MEDIA, body).map(|_| ())
    }

    fn publish(&mut self, state: PlayState, pos: f64, running: bool) {
        let Some(l) = &self.loaded else { return };
        *self.status.lock().unwrap() = Status::at(l.token, state, pos, l.dur, running);
        // Mientras suena en el altavoz, este equipo no se puede dormir: es quien le da la música.
        match (state == PlayState::Playing, self.awake.is_some()) {
            (true, false) => self.awake = Some(awake::Awake::new()),
            (false, true) => self.awake = None,
            _ => {}
        }
        self.out.waker.wake();
    }

    fn pos(&self) -> f64 {
        self.status.lock().unwrap().now().pos
    }

    fn order(&mut self, cmd: Cmd) -> io::Result<()> {
        match cmd {
            Cmd::Load { media, start, autoplay, token } => return self.load(media, start, autoplay, token),
            Cmd::Play | Cmd::Pause => {
                let play = matches!(cmd, Cmd::Play);
                if let Some(l) = &mut self.loaded {
                    l.want_play = play;
                }
                let pos = self.pos();
                self.publish(if play { PlayState::Playing } else { PlayState::Paused }, pos, false);
                self.media(json!({"type": if play { "PLAY" } else { "PAUSE" }}))?;
            }
            Cmd::Seek(secs) => {
                if let Some(l) = self.loaded.as_mut().filter(|l| l.session.is_none()) {
                    l.want_seek = Some(secs);
                }
                let state = self.status.lock().unwrap().state;
                self.publish(state, secs, false);
                self.media(json!({"type": "SEEK", "currentTime": secs}))?;
            }
            Cmd::Stop => {
                self.media(json!({"type": "STOP"}))?;
                self.publish(PlayState::Stopped, 0.0, false);
                self.loaded = None;
            }
            Cmd::Volume(v) => self.volume_wanted = Some(v),
            Cmd::Mute(m) => {
                self.volume_sent = Instant::now();
                self.ask(PLATFORM, NS_RECEIVER, json!({"type": "SET_VOLUME", "volume": {"muted": m}}))?;
            }
            Cmd::From(_) | Cmd::Quit => {}
        }
        Ok(())
    }

    fn fail(&mut self, token: u64, msg: String) {
        if let Some(l) = &mut self.loaded {
            if l.over {
                return;
            }
            l.over = true;
        }
        self.publish(PlayState::Stopped, 0.0, false);
        self.out.send(CastEvent::Play(Event::Failed { token, msg }));
    }

    fn load(&mut self, media: Media, start: f64, autoplay: bool, token: u64) -> io::Result<()> {
        let Some((session, transport)) = self.app.clone() else { return Ok(()) };
        self.loaded = Some(Loaded {
            token,
            url: String::new(),
            request: 0,
            session: None,
            want_play: autoplay,
            want_seek: None,
            dur: media.dur,
            over: false,
        });
        self.publish(if autoplay { PlayState::Playing } else { PlayState::Paused }, start, false);
        let mut info = match convert::inspect(&media.path) {
            Ok(i) => i,
            Err(_) => {
                self.fail(token, "No se encuentra el archivo".into());
                return Ok(());
            }
        };
        let cover = info.cover.take();
        // Un archivo recién abierto aún no tiene la duración leída.
        let dur = media.dur.or(info.dur());
        if let Some(l) = &mut self.loaded {
            l.dur = dur;
        }
        let (body, mime) = match info.mime {
            Some(mime) => (Body::File(media.path), mime),
            None => match convert::Wav::start(&media.path, &info) {
                Ok(w) => (Body::Wav(w), "audio/wav"),
                Err(_) => {
                    self.fail(token, "Formato no soportado o archivo dañado".into());
                    return Ok(());
                }
            },
        };
        let (url, cover) = self.server.offer(token, Item { body, mime, cover });
        let mut meta = json!({"metadataType": 3, "title": media.title});
        if !media.artist.is_empty() {
            meta["artist"] = media.artist.into();
        }
        if !media.album.is_empty() {
            meta["albumName"] = media.album.into();
        }
        if let Some(c) = cover {
            meta["images"] = json!([{"url": c}]);
        }
        let mut what = json!({"contentId": url, "contentType": mime, "streamType": "BUFFERED", "metadata": meta});
        if let Some(d) = dur {
            what["duration"] = d.into();
        }
        let request = self.ask(
            &transport,
            NS_MEDIA,
            json!({"type": "LOAD", "sessionId": session, "media": what, "autoplay": autoplay, "currentTime": start}),
        )?;
        if let Some(l) = &mut self.loaded {
            l.url = url;
            l.request = request;
        }
        Ok(())
    }

    fn receive(&mut self, m: Message) -> End {
        let kind = m.body["type"].as_str().unwrap_or_default();
        let ours = self.app.as_ref().is_some_and(|(_, t)| *t == m.source);
        match (m.namespace.as_str(), kind) {
            (NS_HEARTBEAT, "PING") => self.conn.send(&m.source, NS_HEARTBEAT, &json!({"type": "PONG"})).map_err(|_| lost())?,
            (NS_CONNECTION, "CLOSE") if ours => return Err(tr("Se ha dejado de emitir desde el altavoz").into()),
            (NS_CONNECTION, "CLOSE") if m.source == PLATFORM => return Err(lost()),
            (NS_RECEIVER, "RECEIVER_STATUS") => self.receiver_status(&m.body["status"])?,
            (NS_RECEIVER, "LAUNCH_ERROR") => return Err(tr("El altavoz no deja emitir ahora mismo").into()),
            (NS_MEDIA, "MEDIA_STATUS") if ours => {
                for st in m.body["status"].as_array().into_iter().flatten() {
                    self.media_status(st)?;
                }
            }
            (NS_MEDIA, "LOAD_FAILED" | "LOAD_CANCELLED" | "INVALID_REQUEST") => {
                let failed = self.loaded.as_ref().filter(|l| Some(l.request) == m.body["requestId"].as_i64()).map(|l| l.token);
                if let (Some(token), true) = (failed, kind != "LOAD_CANCELLED") {
                    self.play_error(token);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn play_error(&mut self, token: u64) {
        let msg = if self.server.was_asked() {
            "El altavoz no ha podido con esta canción"
        } else {
            // Ni ha venido a por ella: no es la canción, es el cortafuegos o la red. Probar las
            // demás no serviría de nada.
            "El altavoz no llega a este equipo: permite Kachiri en el cortafuegos"
        };
        self.fail(token, msg.into());
    }

    fn receiver_status(&mut self, st: &Value) -> End {
        // Lo que se está cambiando desde aquí manda sobre lo que cuente el altavoz del momento anterior.
        if self.volume_wanted.is_none() && self.volume_sent.elapsed() > Duration::from_millis(800) {
            let mut v = self.volume.lock().unwrap();
            let before = *v;
            if let Some(l) = st["volume"]["level"].as_f64() {
                v.level = l.clamp(0.0, 1.0) as f32;
            }
            if let Some(m) = st["volume"]["muted"].as_bool() {
                v.muted = m;
            }
            if *v != before {
                self.out.waker.wake();
            }
        }
        let app = st["applications"].as_array().into_iter().flatten().find(|a| a["appId"] == RECEIVER_APP);
        let found = app.and_then(|a| Some((a["sessionId"].as_str()?.to_string(), a["transportId"].as_str()?.to_string())));
        match (&self.app, found) {
            (None, Some((session, transport))) => {
                self.conn.send(&transport, NS_CONNECTION, &json!({"type": "CONNECT", "origin": {}})).map_err(|_| lost())?;
                self.app = Some((session, transport));
                self.out.send(CastEvent::Ready);
            }
            (Some((mine, _)), other) if other.as_ref().map(|o| &o.0) != Some(mine) => {
                return Err(tr("Se ha dejado de emitir desde el altavoz").into());
            }
            _ => {}
        }
        Ok(())
    }

    fn media_status(&mut self, st: &Value) -> End {
        let state = st["playerState"].as_str().unwrap_or_default();
        let session = st["mediaSessionId"].as_i64();
        if let Some(url) = st["media"]["contentId"].as_str() {
            if !url.starts_with(&self.server.base()) {
                // Otra app ha puesto otra cosa en el altavoz.
                return if state == "IDLE" { Ok(()) } else { Err(tr("Otro dispositivo está usando el altavoz").into()) };
            }
            if let Some(l) = self.loaded.as_mut().filter(|l| l.url == url && l.session.is_none()) {
                l.session = session;
                // Lo que se pidió mientras cargaba.
                let (play, seek) = (l.want_play, l.want_seek.take());
                if let Some(t) = seek {
                    self.media(json!({"type": "SEEK", "currentTime": t})).map_err(|_| lost())?;
                }
                if play == (state == "PAUSED") {
                    self.media(json!({"type": if play { "PLAY" } else { "PAUSE" }})).map_err(|_| lost())?;
                }
            }
        }
        let Some(l) = self.loaded.as_mut().filter(|l| l.session.is_some() && l.session == session && !l.over) else { return Ok(()) };
        let token = l.token;
        // La que ya sabe Kachiri es mejor: con un AAC suelto, el altavoz la calcula a ojo (y muy mal).
        if l.dur.is_none() {
            l.dur = st["media"]["duration"].as_f64().filter(|d| *d > 0.0);
        }
        let dur = l.dur;
        let pos = st["currentTime"].as_f64().unwrap_or_else(|| self.pos());
        match state {
            "PLAYING" => self.publish(PlayState::Playing, pos, true),
            "PAUSED" => self.publish(PlayState::Paused, pos, false),
            "BUFFERING" | "LOADING" => {
                let play = self.loaded.as_ref().is_some_and(|l| l.want_play);
                self.publish(if play { PlayState::Playing } else { PlayState::Paused }, pos, false);
            }
            "IDLE" => match st["idleReason"].as_str().unwrap_or_default() {
                "FINISHED" => {
                    if let Some(l) = &mut self.loaded {
                        l.over = true;
                    }
                    self.publish(PlayState::Stopped, 0.0, false);
                    self.out.send(CastEvent::Play(Event::Ended { token, pos: dur.unwrap_or(0.0) }));
                }
                "ERROR" => self.play_error(token),
                "CANCELLED" => {
                    if let Some(l) = &mut self.loaded {
                        l.over = true;
                    }
                    self.publish(PlayState::Stopped, 0.0, false);
                }
                _ => {}
            },
            _ => {}
        }
        Ok(())
    }

    /// Dejar el altavoz libre y esperar un momento a que lo confirme.
    fn leave(&mut self, rx: &mpsc::Receiver<Cmd>) {
        let Some((session, _)) = self.app.take() else { return };
        if self.ask(PLATFORM, NS_RECEIVER, json!({"type": "STOP", "sessionId": session})).is_err() {
            return;
        }
        let limit = Instant::now() + Duration::from_millis(1000);
        while let Ok(c) = rx.recv_timeout(limit.saturating_duration_since(Instant::now())) {
            match c {
                Cmd::From(Some(m)) if m.namespace == NS_RECEIVER && m.body["requestId"] == self.request => return,
                Cmd::From(None) => return,
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpStream;
    use std::path::Path;
    use std::sync::atomic::AtomicBool;

    /// Una orden al altavoz de mentira, como si alguien lo tocara o lo mandara desde otro sitio.
    fn remote(cmd: &str) -> Value {
        let mut c = TcpStream::connect("127.0.0.1:8010").unwrap();
        writeln!(c, "{cmd}").unwrap();
        let mut line = String::new();
        BufReader::new(c).read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or(Value::Null)
    }

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let t = Instant::now();
        while !ok() {
            assert!(t.elapsed() < Duration::from_secs(12), "no llega: {what}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn event(c: &Cast) -> CastEvent {
        c.events.recv_timeout(Duration::from_secs(20)).expect("sin noticias del altavoz")
    }

    /// Con `tools/fake_speaker.py --speed 20` en marcha y una carpeta de canciones en KACHIRI_SONGS
    /// (KACHIRI_SPEAKER_IP: en qué dirección está).
    #[test]
    #[ignore]
    fn fake_speaker() {
        let ip: std::net::IpAddr = std::env::var("KACHIRI_SPEAKER_IP").unwrap_or("127.0.0.1".into()).parse().unwrap();
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        mdns::search(move |s| drop(tx.send(s)), stop.clone());
        let speaker = loop {
            let s: Speaker = rx.recv_timeout(Duration::from_secs(8)).expect("no se encuentra el altavoz en la red");
            println!("encontrado: {s:?}");
            if s.addr.ip() == ip {
                break s;
            }
        };
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(speaker.name, "Salón de prueba");

        let c = Cast::connect(speaker.clone(), Waker::default());
        assert!(matches!(event(&c), CastEvent::Ready));
        until("volumen del altavoz", || (c.volume().level - 0.4).abs() < 0.01);

        let dir = std::env::var("KACHIRI_SONGS").unwrap();
        let mut songs: Vec<PathBuf> = std::fs::read_dir(Path::new(&dir)).unwrap().map(|e| e.unwrap().path()).collect();
        songs.sort();
        for (i, path) in songs.iter().enumerate() {
            let token = i as u64 + 1;
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let media = Media { path: path.clone(), title: name.clone(), artist: "Artista ñ".into(), album: String::new(), dur: Some(20.0) };
            let t = Instant::now();
            c.load(media, 0.0, true, token);
            assert_eq!((c.status().token, c.status().state), (token, PlayState::Playing), "se ve al momento");
            until("sonando", || c.status().running());
            println!("{name}: sonando en {:?}", t.elapsed());
            match event(&c) {
                CastEvent::Play(Event::Ended { token: n, .. }) => assert_eq!(n, token),
                CastEvent::Play(Event::Failed { msg, .. }) => panic!("{name}: {msg}"),
                _ => panic!("{name}: se ha cortado"),
            }
            assert_eq!(c.status().state, PlayState::Stopped);
        }

        // Órdenes dadas antes de que termine de cargar, y saltos.
        let media = |dur: f64| Media { path: songs[0].clone(), title: "Larga".into(), artist: String::new(), album: "Disco".into(), dur: Some(dur) };
        c.load(media(4000.0), 100.0, true, 50);
        c.pause();
        c.seek(300.0);
        until("en pausa por donde se pidió", || {
            let s = remote("status");
            s["state"] == "PAUSED" && s["pos"].as_f64().is_some_and(|p| (299.0..310.0).contains(&p))
        });
        until("en pausa también aquí", || c.status().state == PlayState::Paused && (c.status().pos - 300.0).abs() < 10.0);
        c.play();
        until("sigue", || remote("status")["state"] == "PLAYING" && c.status().running());
        // Desde fuera: pausa, volumen y silencio.
        remote("pause");
        until("pausa hecha en el altavoz", || c.status().state == PlayState::Paused);
        remote("play");
        until("sigue desde el altavoz", || c.status().state == PlayState::Playing);
        thread::sleep(Duration::from_millis(900));
        remote("volume 0.7");
        until("volumen cambiado en el altavoz", || (c.volume().level - 0.7).abs() < 0.01);
        for i in 0..50 {
            c.set_volume(0.2 + i as f32 * 0.01);
            thread::sleep(Duration::from_millis(5));
        }
        until("volumen puesto desde aquí", || (remote("status")["volume"].as_f64().unwrap() - 0.69).abs() < 0.001);
        assert!((c.volume().level - 0.69).abs() < 0.001, "el deslizador no da saltos");
        c.set_muted(true);
        until("silencio", || remote("status")["muted"] == true);
        // Un archivo que no está: falla solo esa canción.
        c.load(Media { path: "no/existe.mp3".into(), title: String::new(), artist: String::new(), album: String::new(), dur: None }, 0.0, true, 60);
        assert!(matches!(event(&c), CastEvent::Play(Event::Failed { token: 60, .. })));
        c.load(media(4000.0), 0.0, true, 61);
        until("sigue funcionando", || c.status().running());
        // Al irse, el altavoz queda libre.
        c.finish();
        until("altavoz libre", || remote("status")["app"] == false);

        // Lo paran desde otro sitio, otro móvil se lo queda, y se apaga de golpe.
        for cmd in ["close", "takeover", "die"] {
            let c = Cast::connect(speaker.clone(), Waker::default());
            assert!(matches!(event(&c), CastEvent::Ready));
            c.load(media(4000.0), 0.0, true, 1);
            until("sonando", || c.status().running());
            let t = Instant::now();
            if cmd == "die" {
                let mut s = TcpStream::connect("127.0.0.1:8010").unwrap();
                let _ = writeln!(s, "die");
            } else {
                remote(cmd);
            }
            match event(&c) {
                CastEvent::Gone(why) => println!("{cmd}: «{why}» en {:?}", t.elapsed()),
                _ => panic!("{cmd}: debería haber acabado"),
            }
        }
        // Y con el altavoz apagado, lo dice.
        let c = Cast::connect(speaker, Waker::default());
        assert!(matches!(event(&c), CastEvent::Gone(_)));
    }

    /// Con `tools/fake_speaker.py --deaf`: el altavoz no llega a pedir la canción.
    #[test]
    #[ignore]
    fn fake_speaker_behind_a_firewall() {
        let ip = std::env::var("KACHIRI_SPEAKER_IP").unwrap();
        let speaker = Speaker { id: "x".into(), name: "x".into(), model: String::new(), addr: format!("{ip}:8009").parse().unwrap() };
        let c = Cast::connect(speaker, Waker::default());
        assert!(matches!(event(&c), CastEvent::Ready));
        let song = std::fs::read_dir(std::env::var("KACHIRI_SONGS").unwrap()).unwrap().next().unwrap().unwrap().path();
        c.load(Media { path: song, title: "x".into(), artist: String::new(), album: String::new(), dur: Some(10.0) }, 0.0, true, 1);
        match event(&c) {
            CastEvent::Play(Event::Failed { msg, .. }) => assert!(msg.starts_with("El altavoz no llega"), "{msg}"),
            _ => panic!("debería fallar"),
        }
    }
}
