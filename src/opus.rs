//! Audio Opus: notas de voz de WhatsApp y Telegram, descargas de YouTube, archivos .opus y
//! muchos .ogg modernos.
//!
//! symphonia (lo que usa rodio para todo lo demás) sabe abrir el contenedor Ogg con Opus dentro
//! —duración, etiquetas, saltar a un punto—, pero no trae decodificador de Opus. Aquí se junta
//! ese lector con libopus (el decodificador de referencia de Opus, que va compilado dentro del
//! propio programa), y el resultado se le da a rodio como una fuente más: para el resto de
//! Kachiri, un Opus es una canción como cualquier otra.

use std::fs::File;
use std::num::NonZero;
use std::path::Path;
use std::time::Duration;

use rodio::source::SeekError;
use rodio::{ChannelCount, Sample, SampleRate, Source};
use symphonia::core::codecs::CODEC_TYPE_OPUS;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// Opus siempre se decodifica a 48 kHz, se grabase como se grabase.
const RATE: u32 = 48_000;
/// Un paquete de Opus dura como mucho 120 ms.
const MAX_FRAME: usize = 5_760;
/// Tras saltar a otro punto, el decodificador necesita unos 80 ms para asentarse: se decodifican
/// y se tiran.
const PREROLL: u64 = 3_840;

/// Decodificador de libopus.
struct Dec(std::ptr::NonNull<opusic_sys::OpusDecoder>);

// SAFETY: el decodificador es un bloque de memoria propio, sin nada compartido; quien tiene el
// `Dec` es su único dueño, así que puede pasar de un hilo a otro.
unsafe impl Send for Dec {}

impl Dec {
    fn new(channels: usize) -> Option<Self> {
        let mut err = 0;
        // SAFETY: parámetros válidos (48 kHz, 1 o 2 canales); devuelve nulo si falla.
        let p = unsafe { opusic_sys::opus_decoder_create(RATE as i32, channels as i32, &mut err) };
        if err != opusic_sys::OPUS_OK {
            return None;
        }
        std::ptr::NonNull::new(p).map(Self)
    }

    /// Decodifica un paquete en `out` (muestras intercaladas). Devuelve las muestras por canal.
    fn decode(&mut self, packet: &[u8], out: &mut [f32], channels: usize) -> Option<usize> {
        let frame_size = (out.len() / channels) as i32;
        // SAFETY: `packet` y `out` son válidos con las longitudes que se pasan, y `out` tiene
        // sitio para `frame_size` muestras por canal.
        let n = unsafe {
            opusic_sys::opus_decode_float(self.0.as_ptr(), packet.as_ptr(), packet.len() as i32, out.as_mut_ptr(), frame_size, 0)
        };
        (n >= 0).then_some(n as usize)
    }

    /// Olvida lo anterior (tras saltar a otro punto).
    fn reset(&mut self) {
        // SAFETY: el decodificador es válido; OPUS_RESET_STATE no lleva más argumentos.
        unsafe { opusic_sys::opus_decoder_ctl(self.0.as_ptr(), opusic_sys::OPUS_RESET_STATE) };
    }
}

impl Drop for Dec {
    fn drop(&mut self) {
        // SAFETY: se creó con opus_decoder_create y no se usa más.
        unsafe { opusic_sys::opus_decoder_destroy(self.0.as_ptr()) }
    }
}

pub struct OpusSource {
    format: Box<dyn FormatReader>,
    track_id: u32,
    dec: Dec,
    channels: u16,
    /// Muestras de relleno que el codificador pone al principio y no hay que reproducir.
    pre_skip: u64,
    /// Duración real en muestras por canal (sin rellenos), si el archivo la dice.
    frames: Option<u64>,
    /// Muestras por canal ya entregadas (contadas desde el principio real del audio).
    played: u64,
    /// Muestras por canal que hay que tirar antes de seguir entregando.
    discard: u64,
    scratch: Vec<f32>,
    buf: Vec<f32>,
    pos: usize,
    done: bool,
}

impl OpusSource {
    /// Abre el archivo si es un Ogg con una pista Opus de 1 o 2 canales; si no, None.
    pub fn open(path: &Path) -> Option<Self> {
        let file = File::open(path).ok()?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        hint.with_extension("ogg");
        let probed = symphonia::default::get_probe()
            .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
            .ok()?;
        let format = probed.format;
        let track = format.tracks().iter().find(|t| t.codec_params.codec == CODEC_TYPE_OPUS)?;
        let channels = track.codec_params.channels.map(|c| c.count()).unwrap_or(0);
        if !(1..=2).contains(&channels) {
            return None;
        }
        let pre_skip = u64::from(track.codec_params.delay.unwrap_or(0));
        let frames = track.codec_params.n_frames.map(|n| n.saturating_sub(pre_skip));
        let track_id = track.id;
        let dec = Dec::new(channels)?;
        Some(Self {
            format,
            track_id,
            dec,
            channels: channels as u16,
            pre_skip,
            frames,
            played: 0,
            discard: pre_skip,
            scratch: vec![0.0; MAX_FRAME * channels],
            buf: Vec::new(),
            pos: 0,
            done: false,
        })
    }

    /// Decodifica el siguiente paquete y deja en `buf` lo que haya que reproducir de él.
    fn refill(&mut self) {
        self.buf.clear();
        self.pos = 0;
        let ch = self.channels as usize;
        while self.buf.is_empty() && !self.done {
            let packet = match self.format.next_packet() {
                Ok(p) => p,
                Err(_) => {
                    self.done = true;
                    return;
                }
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            // Un paquete dañado se salta; el resto del archivo sigue sonando.
            let Some(n) = self.dec.decode(&packet.data, &mut self.scratch, ch) else { continue };
            let mut from = 0u64;
            let mut n = n as u64;
            if self.discard > 0 {
                let d = self.discard.min(n);
                self.discard -= d;
                from = d;
                n -= d;
            }
            // El último paquete suele traer relleno al final: no pasar de la duración real.
            if let Some(total) = self.frames {
                let left = total.saturating_sub(self.played);
                if n >= left {
                    n = left;
                    self.done = true;
                }
            }
            self.played += n;
            let (a, b) = (from as usize * ch, (from + n) as usize * ch);
            self.buf.extend_from_slice(&self.scratch[a..b]);
        }
    }
}

impl Iterator for OpusSource {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        if self.pos >= self.buf.len() {
            if self.done {
                return None;
            }
            self.refill();
            if self.buf.is_empty() {
                return None;
            }
        }
        let s = self.buf[self.pos];
        self.pos += 1;
        Some(s as Sample)
    }
}

impl Source for OpusSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        NonZero::new(self.channels).unwrap_or(NonZero::<u16>::MIN)
    }
    fn sample_rate(&self) -> SampleRate {
        NonZero::new(RATE).unwrap_or(NonZero::<u32>::MIN)
    }
    fn total_duration(&self) -> Option<Duration> {
        self.frames.map(|f| Duration::from_secs_f64(f as f64 / RATE as f64))
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let mut target = (pos.as_secs_f64() * RATE as f64) as u64;
        if let Some(total) = self.frames {
            target = target.min(total);
        }
        // En el archivo, el tiempo cuenta también el relleno inicial. Se pide un poco antes del
        // punto para que el decodificador llegue a él ya asentado.
        let want = target + self.pre_skip;
        let ask = want.saturating_sub(PREROLL);
        let seeked = self
            .format
            .seek(SeekMode::Accurate, SeekTo::TimeStamp { ts: ask, track_id: self.track_id })
            .map_err(|e| SeekError::Other(std::sync::Arc::new(e)))?;
        self.dec.reset();
        self.discard = want.saturating_sub(seeked.actual_ts);
        self.played = target;
        self.buf.clear();
        self.pos = 0;
        self.done = false;
        Ok(())
    }
}
