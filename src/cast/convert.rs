//! Lo que un altavoz no sabe tocar (ALAC, AIFF, WAV raros, más de 96 kHz) se le da convertido a WAV.
//!
//! La canción empieza a sonar en cuanto hay algo convertido: el archivo temporal se va llenando y,
//! si el altavoz pide un trozo que aún no está, se le hace esperar a que llegue.

use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

use rodio::Source;
use symphonia::core::codecs::{
    CODEC_TYPE_ALAC, CODEC_TYPE_FLAC, CODEC_TYPE_NULL, CODEC_TYPE_PCM_S16LE, CODEC_TYPE_PCM_S24LE,
};
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, StandardVisualKey, Visual};
use symphonia::core::probe::Hint;

/// Lo máximo que aceptan los altavoces.
const MAX_RATE: u32 = 96_000;
const HEADER: u64 = 44;
const PREFIX: &str = "kachiri-emitir-";

/// Qué hay dentro de una canción.
pub struct Info {
    /// Tipo con el que se anuncia, o `None` si hay que convertirla.
    pub mime: Option<&'static str>,
    pub cover: Option<(String, Vec<u8>)>,
    /// Muestras por canal y frecuencia, para saber cuánto ocupará convertida.
    frames: Option<(u64, u32)>,
}

impl Info {
    /// Duración en segundos, si el archivo la dice.
    pub fn dur(&self) -> Option<f64> {
        self.frames.filter(|f| f.0 > 0 && f.1 > 0).map(|(n, rate)| n as f64 / rate as f64)
    }
}

pub fn inspect(path: &Path) -> io::Result<Info> {
    let file = File::open(path)?;
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let direct = match ext.as_str() {
        "mp3" => Some("audio/mpeg"),
        "m4a" | "mp4" => Some("audio/mp4"),
        "aac" => Some("audio/aac"),
        "flac" => Some("audio/flac"),
        "ogg" | "oga" | "opus" => Some("audio/ogg"),
        "wav" | "wave" => Some("audio/wav"),
        _ => None,
    };
    let mut info = Info { mime: direct, cover: None, frames: None };
    let mut hint = Hint::new();
    hint.with_extension(&ext);
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let Ok(mut probed) = symphonia::default::get_probe().format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default()) else {
        return Ok(info);
    };
    if let Some(t) = probed.format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL) {
        let p = &t.codec_params;
        let rate = p.sample_rate.unwrap_or(44_100);
        info.frames = p.n_frames.map(|n| (n, rate));
        let heavy = rate > MAX_RATE || p.channels.is_some_and(|c| c.count() > 2);
        let convert = match p.codec {
            CODEC_TYPE_ALAC => true,
            CODEC_TYPE_FLAC => heavy || p.bits_per_sample.is_some_and(|b| b > 24),
            CODEC_TYPE_PCM_S16LE | CODEC_TYPE_PCM_S24LE => heavy,
            // Los demás sin comprimir: WAV en coma flotante, de 8 o 32 bits, y todo el AIFF.
            _ => matches!(direct, None | Some("audio/wav")),
        };
        if convert {
            info.mime = None;
        }
    }
    let cover = |v: &[Visual]| -> Option<(String, Vec<u8>)> {
        let v = v.iter().find(|v| v.usage == Some(StandardVisualKey::FrontCover)).or(v.first())?;
        (!v.data.is_empty()).then(|| (if v.media_type.contains('/') { v.media_type.clone() } else { "image/jpeg".into() }, v.data.to_vec()))
    };
    info.cover = probed
        .format
        .metadata()
        .current()
        .and_then(|r| cover(r.visuals()))
        .or_else(|| probed.metadata.get().and_then(|m| m.current().and_then(|r| cover(r.visuals()))));
    Ok(info)
}

/// Las muestras de una canción, en estéreo (o mono) y a no más de 96 kHz.
struct Mix<S> {
    source: S,
    channels: usize,
    out_channels: u16,
    out_rate: u32,
    /// Por canal de salida: cada paso deja la frecuencia en la mitad.
    halvers: Vec<Vec<Halver>>,
    ready: std::collections::VecDeque<f32>,
    frame: Vec<f32>,
}

impl<S: Source> Mix<S> {
    fn new(source: S) -> Mix<S> {
        let channels = source.channels().get();
        let out_channels = channels.min(2);
        let mut out_rate = source.sample_rate().get();
        let mut steps = 0;
        while out_rate > MAX_RATE {
            out_rate /= 2;
            steps += 1;
        }
        let halvers = (0..out_channels).map(|_| (0..steps).map(|_| Halver::new()).collect()).collect();
        Mix { source, channels: channels as usize, out_channels, out_rate, halvers, ready: Default::default(), frame: Vec::new() }
    }

    /// Mezcla de un sonido envolvente (delante izquierda y derecha, centro, graves, detrás…) a dos canales.
    fn stereo(f: &[f32]) -> [f32; 2] {
        const K: f32 = std::f32::consts::FRAC_1_SQRT_2;
        let back = |i: usize| f.get(i).copied().unwrap_or(0.0);
        let center = if f.len() == 4 { 0.0 } else { f[2] };
        let (l, r) = if f.len() == 4 { (f[2], f[3]) } else { (back(f.len().max(5) - 2), back(f.len().max(5) - 1)) };
        let g = 1.0 / (1.0 + 2.0 * K);
        [(f[0] + K * center + K * l) * g, (f[1] + K * center + K * r) * g]
    }
}

impl<S: Source> Iterator for Mix<S> {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if self.channels <= 2 && self.halvers[0].is_empty() {
            return self.source.next();
        }
        while self.ready.is_empty() {
            self.frame.clear();
            for _ in 0..self.channels {
                self.frame.push(self.source.next()?);
            }
            let st;
            let out: &[f32] = if self.channels > 2 {
                st = Self::stereo(&self.frame);
                &st
            } else {
                &self.frame
            };
            for (x, chain) in out.iter().zip(&mut self.halvers) {
                if let Some(y) = chain.iter_mut().try_fold(*x, |x, h| h.push(x)) {
                    self.ready.push_back(y);
                }
            }
        }
        self.ready.pop_front()
    }
}

/// Deja la frecuencia de muestreo en la mitad, quitando antes lo que ya no cabe (si no, volvería
/// como un ruido que no estaba en la canción).
struct Halver {
    taps: [f32; Halver::N],
    past: [f32; Halver::N],
    at: usize,
    skip: bool,
}

impl Halver {
    const N: usize = 95;

    fn new() -> Halver {
        use std::f64::consts::PI;
        let mid = (Self::N - 1) as f64 / 2.0;
        let mut taps = [0.0; Self::N];
        let mut sum = 0.0;
        for (i, t) in taps.iter_mut().enumerate() {
            let x = i as f64 - mid;
            // Corte algo por debajo de la mitad de la banda, con ventana de Blackman.
            const CUT: f64 = 0.22;
            let sinc = if x == 0.0 { 2.0 * CUT } else { (2.0 * PI * CUT * x).sin() / (PI * x) };
            let a = 2.0 * PI * i as f64 / (Self::N - 1) as f64;
            let v = sinc * (0.42 - 0.5 * a.cos() + 0.08 * (2.0 * a).cos());
            sum += v;
            *t = v as f32;
        }
        taps.iter_mut().for_each(|t| *t /= sum as f32);
        Halver { taps, past: [0.0; Self::N], at: 0, skip: false }
    }

    fn push(&mut self, x: f32) -> Option<f32> {
        self.past[self.at] = x;
        self.at = (self.at + 1) % Self::N;
        self.skip = !self.skip;
        if self.skip {
            return None;
        }
        let (new, old) = self.past.split_at(self.at);
        Some(old.iter().chain(new).zip(&self.taps).map(|(x, t)| x * t).sum())
    }
}

struct Fill {
    written: u64,
    /// Ya no se escribirá más: terminado, o cortado porque nadie lo quiere.
    done: bool,
    stop: bool,
}

/// Una canción convertida (o convirtiéndose) a WAV en un archivo temporal, que se borra al soltarla.
pub struct Wav {
    path: PathBuf,
    pub total: u64,
    fill: Arc<(Mutex<Fill>, Condvar)>,
}

impl Wav {
    pub fn start(path: &Path, info: &Info) -> io::Result<Wav> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "Formato no soportado o archivo dañado");
        let source = rodio::Decoder::try_from(File::open(path)?).map_err(|_| bad())?;
        let (frames, rate_in) = info.frames.ok_or_else(bad)?;
        let mut mix = Mix::new(source);
        let (channels, rate) = (mix.out_channels, mix.out_rate);
        let frame = channels as u64 * 2;
        let data = (frames as u128 * rate as u128 / rate_in.max(1) as u128) as u64 * frame;
        if data == 0 || data > u32::MAX as u64 - HEADER {
            return Err(bad());
        }
        let tmp = std::env::temp_dir().join(format!("{PREFIX}{}-{}.wav", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let mut out = BufWriter::with_capacity(64 * 1024, File::create(&tmp)?);
        let fill = Arc::new((Mutex::new(Fill { written: 0, done: false, stop: false }), Condvar::new()));
        let wav = Wav { path: tmp, total: HEADER + data, fill: fill.clone() };
        let n = |v: u32| v.to_le_bytes();
        for part in [
            b"RIFF",
            &n(data as u32 + 36),
            b"WAVE",
            b"fmt ",
            &n(16),
            &n(1 | (channels as u32) << 16),
            &n(rate),
            &n(rate * frame as u32),
            &n(frame as u32 | 16 << 16),
            b"data",
            &n(data as u32),
        ] {
            out.write_all(part)?;
        }
        thread::Builder::new().name("convertir".into()).spawn(move || {
            let mut left = data / 2;
            let mut written = HEADER;
            let mut buf = Vec::with_capacity(64 * 1024);
            while left > 0 {
                buf.clear();
                for _ in 0..left.min(32 * 1024) {
                    // Si dura algo menos de lo anunciado, el resto es silencio.
                    let s = mix.next().unwrap_or(0.0);
                    buf.extend(((s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16).to_le_bytes());
                }
                left -= buf.len() as u64 / 2;
                let ok = out.write_all(&buf).and_then(|()| out.flush()).is_ok();
                written += buf.len() as u64;
                let mut f = fill.0.lock().unwrap();
                if !ok || f.stop {
                    break;
                }
                f.written = written;
                fill.1.notify_all();
            }
            fill.0.lock().unwrap().done = true;
            fill.1.notify_all();
        })?;
        Ok(wav)
    }

    /// Un lector propio, colocado en `at`.
    pub fn reader(&self, at: u64) -> io::Result<WavReader> {
        let mut file = File::open(&self.path)?;
        file.seek(SeekFrom::Start(at))?;
        Ok(WavReader { file, at, total: self.total, fill: self.fill.clone() })
    }
}

impl Drop for Wav {
    fn drop(&mut self) {
        self.fill.0.lock().unwrap().stop = true;
        self.fill.1.notify_all();
        let _ = fs::remove_file(&self.path);
    }
}

pub struct WavReader {
    file: File,
    at: u64,
    total: u64,
    fill: Arc<(Mutex<Fill>, Condvar)>,
}

impl Read for WavReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.at >= self.total {
            return Ok(0);
        }
        let mut f = self.fill.0.lock().unwrap();
        while f.written <= self.at && !f.done && !f.stop {
            f = self.fill.1.wait(f).unwrap();
        }
        let ready = f.written.saturating_sub(self.at).min(buf.len() as u64) as usize;
        drop(f);
        if ready == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let n = self.file.read(&mut buf[..ready])?;
        self.at += n as u64;
        Ok(n)
    }
}

/// Restos de un cierre brusco: temporales de hace más de un día.
pub fn sweep() {
    for e in fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        let old = || {
            let t = e.metadata().and_then(|m| m.modified()).ok()?;
            Some(SystemTime::now().duration_since(t).ok()? > Duration::from_secs(24 * 3600))
        };
        if e.file_name().to_string_lossy().starts_with(PREFIX) && old() == Some(true) {
            let _ = fs::remove_file(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halving_keeps_the_music_and_removes_the_rest() {
        let rms = |hz: f64| {
            let mut h = Halver::new();
            let out: Vec<f32> = (0..192_000).filter_map(|i| h.push((2.0 * std::f64::consts::PI * hz * i as f64 / 192_000.0).sin() as f32)).collect();
            assert_eq!(out.len(), 96_000);
            let tail = &out[1000..];
            (tail.iter().map(|x| (x * x) as f64).sum::<f64>() / tail.len() as f64).sqrt() * std::f64::consts::SQRT_2
        };
        for hz in [50.0, 1000.0, 20_000.0, 30_000.0] {
            assert!((rms(hz) - 1.0).abs() < 0.01, "{hz} Hz: {}", rms(hz));
        }
        for hz in [55_000.0, 70_000.0, 90_000.0] {
            assert!(rms(hz) < 0.001, "{hz} Hz: {}", rms(hz));
        }
    }

    #[test]
    fn surround_to_stereo_never_clips() {
        for n in 3..=8 {
            let [l, r] = Mix::<rodio::source::Empty>::stereo(&vec![1.0; n]);
            assert!(l <= 1.0 && r <= 1.0 && l > 0.5 && r > 0.5, "{n}: {l} {r}");
        }
    }
}
