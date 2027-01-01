//! El AAC que decodifica Windows (Media Foundation).
//!
//! Hace falta en dos casos: los .m4a y .aac con los que no puede el decodificador que va dentro de
//! Kachiri (HE-AAC, el de muchas radios y descargas a 64 kb/s o menos), y todo el AAC en la versión
//! de la Microsoft Store, que no lleva decodificador propio (ver la opción "aac" de Cargo.toml).
//!
//! Lo de Windows vive en un hilo aparte, que va leyendo un poco por delante de lo que suena: así los
//! demás hilos no tienen que ponerse en ningún modo de COM. Para el resto de Kachiri, el resultado
//! es una fuente más de rodio, como la de Opus.

use std::ffi::c_void;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::thread;
use std::time::Duration;

use rodio::source::SeekError;
use rodio::{ChannelCount, Sample, SampleRate, Source};
use windows::Win32::Media::MediaFoundation::{
    IMFMediaType, IMFSourceReader, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_PD_DURATION, MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_FIRST_AUDIO_STREAM, MF_SOURCE_READER_FLAG,
    MF_SOURCE_READER_MEDIASOURCE, MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED, MF_SOURCE_READERF_ENDOFSTREAM,
    MF_SOURCE_READERF_ERROR, MFAudioFormat_Float, MFMediaType_Audio,
};
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::System::Variant::{VT_I8, VT_UI8};
use windows::core::{GUID, HRESULT, HSTRING, Interface, PCWSTR, s, w};

const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
/// Windows cuenta el tiempo en unidades de 100 nanosegundos.
const TICKS: i64 = 10_000_000;
/// Cuántos trozos se leen por adelantado. Cada uno dura entre 20 y 40 ms.
const AHEAD: usize = 16;

type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type NewMediaType = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
type NewReader = unsafe extern "system" fn(PCWSTR, *mut c_void, *mut *mut c_void) -> HRESULT;

struct Mf {
    media_type: NewMediaType,
    reader: NewReader,
}

/// Las funciones de Media Foundation, o `None` si este Windows no las trae (las ediciones "N", sin
/// el paquete de características multimedia). Por eso se buscan al usarlas y no al arrancar.
fn mf() -> Option<&'static Mf> {
    static MF: OnceLock<Option<Mf>> = OnceLock::new();
    MF.get_or_init(|| unsafe {
        let plat = LoadLibraryExW(w!("mfplat.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let read = LoadLibraryExW(w!("mfreadwrite.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        // SAFETY: son las firmas de mfapi.h y mfreadwrite.h.
        let startup: Startup = std::mem::transmute(GetProcAddress(plat, s!("MFStartup"))?);
        let media_type: NewMediaType = std::mem::transmute(GetProcAddress(plat, s!("MFCreateMediaType"))?);
        let reader: NewReader = std::mem::transmute(GetProcAddress(read, s!("MFCreateSourceReaderFromURL"))?);
        // MF_VERSION y MFSTARTUP_LITE (sin la parte de red).
        startup(0x0002_0070, 1).ok().ok()?;
        Some(Mf { media_type, reader })
    })
    .as_ref()
}

/// COM en modo multihilo mientras viva, en el hilo que lo crea.
struct Com(std::marker::PhantomData<*const ()>);

impl Com {
    fn new() -> Com {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        Com(std::marker::PhantomData)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

/// Un archivo abierto con Media Foundation. No sale del hilo que lo abre.
struct Reader {
    reader: IMFSourceReader,
    info: Info,
    /// El primer trozo, que se lee al abrir: hasta entonces no se sabe cómo es de verdad el sonido.
    first: Option<Piece>,
    // Después de `reader`: los campos se sueltan en este orden.
    _com: Com,
}

/// En qué momento de la canción empieza, y sus muestras intercaladas.
type Piece = (i64, Vec<f32>);

#[derive(Clone, Copy)]
struct Info {
    channels: u16,
    rate: u32,
    dur: Option<Duration>,
}

impl Reader {
    fn open(path: &Path) -> Option<Reader> {
        let mf = mf()?;
        let com = Com::new();
        let url = HSTRING::from(path.as_os_str());
        // SAFETY: cada función recibe un sitio válido donde dejar su objeto, y solo se usa si acaba bien.
        unsafe {
            let mut p = null_mut();
            (mf.reader)(PCWSTR(url.as_ptr()), null_mut(), &mut p).ok().ok()?;
            let reader = IMFSourceReader::from_raw(p);
            // Solo el sonido: un .m4a puede llevar la carátula como si fuera un vídeo.
            let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
            reader.SetStreamSelection(AUDIO, true).ok()?;
            let mut p = null_mut();
            (mf.media_type)(&mut p).ok().ok()?;
            let want = IMFMediaType::from_raw(p);
            want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).ok()?;
            want.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float).ok()?;
            reader.SetCurrentMediaType(AUDIO, None, &want).ok()?;
            // Un AAC de 22 o 24 kHz puede llevar dentro el doble de agudos (HE-AAC) sin decirlo. Windows
            // supone que sí, y solo al decodificar el primer trozo dice la frecuencia y los canales que son.
            let first = read(&reader, |_| true)?;
            let (channels, rate) = format(&reader)?;
            let dur = reader
                .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
                .ok()
                .filter(|v| v.Anonymous.Anonymous.vt == VT_UI8)
                .map(|v| v.Anonymous.Anonymous.Anonymous.uhVal)
                .filter(|ticks| *ticks > 0)
                .map(|ticks| Duration::from_nanos(ticks.saturating_mul(100)));
            Some(Reader { reader, info: Info { channels, rate, dur }, first: Some(first), _com: com })
        }
    }

    /// El siguiente trozo. `None` al acabar.
    fn next(&mut self) -> Option<Piece> {
        let (channels, rate) = (self.info.channels, self.info.rate);
        // Un archivo que cambia de frecuencia a mitad se corta ahí: sonaría acelerado o lento.
        self.first.take().or_else(|| read(&self.reader, |r| format(r) == Some((channels, rate))))
    }

    fn seek(&mut self, ticks: i64) {
        self.first = None;
        let pos = PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_I8,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: PROPVARIANT_0_0_0 { hVal: ticks },
                }),
            },
        };
        let _ = unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &pos) };
    }
}

/// Canales y frecuencia de lo que está dando ahora mismo.
fn format(reader: &IMFSourceReader) -> Option<(u16, u32)> {
    unsafe {
        let now = reader.GetCurrentMediaType(AUDIO).ok()?;
        let channels = u16::try_from(now.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).ok()?).ok()?;
        let rate = now.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).ok()?;
        (channels > 0 && rate > 0).then_some((channels, rate))
    }
}

/// Lee el siguiente trozo. `same`: qué hacer si Windows avisa de que el sonido ha cambiado (`false`, acabar).
fn read(reader: &IMFSourceReader, same: impl Fn(&IMFSourceReader) -> bool) -> Option<Piece> {
    // Windows puede contestar sin nada (avisos); si no hace más que avisar, se da por acabado.
    for _ in 0..1000 {
        let (mut flags, mut at, mut sample) = (0u32, 0i64, None);
        unsafe {
            reader.ReadSample(AUDIO, 0, None, Some(&mut flags), Some(&mut at), Some(&mut sample)).ok()?;
            let flag = |f: MF_SOURCE_READER_FLAG| flags & f.0 as u32 != 0;
            if flag(MF_SOURCE_READERF_ENDOFSTREAM) || flag(MF_SOURCE_READERF_ERROR) {
                return None;
            }
            if flag(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED) && !same(reader) {
                return None;
            }
            let Some(sample) = sample else { continue };
            let buffer = sample.ConvertToContiguousBuffer().ok()?;
            let (mut p, mut len) = (null_mut(), 0u32);
            buffer.Lock(&mut p, None, Some(&mut len)).ok()?;
            // SAFETY: entre Lock y Unlock, `p` apunta a `len` bytes.
            let samples = std::slice::from_raw_parts(p, len as usize)
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect();
            let _ = buffer.Unlock();
            return Some((at, samples));
        }
    }
    None
}

/// Un trozo de canción, con el número del salto al que pertenece. `None`: se ha acabado.
type Chunk = (u64, Option<Vec<f32>>);

/// El hilo que lee: va por delante hasta donde le dejan y atiende los saltos.
fn run(path: PathBuf, ready: Sender<Option<Info>>, out: SyncSender<Chunk>, seeks: Receiver<(u64, Duration)>) {
    let Some(mut reader) = Reader::open(&path) else {
        let _ = ready.send(None);
        return;
    };
    let _ = ready.send(Some(reader.info));
    let Info { channels, rate, .. } = reader.info;
    let (mut turn, mut from) = (0u64, None);
    let mut ended = false;
    loop {
        // Acabada la canción, solo queda esperar a que alguien salte atrás o la suelte.
        let seek = if ended {
            match seeks.recv() {
                Ok(s) => Some(s),
                Err(_) => return,
            }
        } else {
            seeks.try_iter().last()
        };
        if let Some((n, pos)) = seek {
            let ticks = i64::try_from(pos.as_nanos() / 100).unwrap_or(i64::MAX);
            reader.seek(ticks);
            (turn, from) = (n, Some(ticks));
        }
        let chunk = reader.next().map(|(at, mut samples)| {
            // Windows vuelve al paquete anterior al punto pedido: lo que sobra por delante se tira.
            if let Some(ticks) = from {
                let skip = ((ticks - at).max(0) as i128 * rate as i128 / TICKS as i128) as usize * channels as usize;
                if skip >= samples.len() {
                    samples.clear();
                } else {
                    samples.drain(..skip);
                    from = None;
                }
            }
            samples
        });
        ended = chunk.is_none();
        if chunk.as_ref().is_some_and(|c| c.is_empty()) {
            continue;
        }
        if out.send((turn, chunk)).is_err() {
            return;
        }
    }
}

pub struct WindowsSource {
    info: Info,
    chunks: Receiver<Chunk>,
    seeks: Sender<(u64, Duration)>,
    /// El último salto pedido: lo que llegue de antes ya no vale.
    turn: u64,
    buf: Vec<f32>,
    pos: usize,
    done: bool,
}

impl WindowsSource {
    /// Abre el archivo si Windows sabe decodificar su sonido; si no, `None`.
    pub fn open(path: &Path) -> Option<Self> {
        let (ready_tx, ready) = channel();
        let (out, chunks) = sync_channel(AHEAD);
        let (seeks, seeks_rx) = channel();
        let path = path.to_path_buf();
        thread::Builder::new().name("audio-windows".into()).spawn(move || run(path, ready_tx, out, seeks_rx)).ok()?;
        let info = ready.recv().ok()??;
        Some(Self { info, chunks, seeks, turn: 0, buf: Vec::new(), pos: 0, done: false })
    }

    /// Cuánto dura, para los .aac sueltos en la versión sin decodificador propio.
    #[cfg(not(feature = "aac"))]
    pub fn duration(path: &Path) -> Option<f64> {
        Self::open(path)?.info.dur.map(|d| d.as_secs_f64())
    }
}

impl Iterator for WindowsSource {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        while self.pos >= self.buf.len() {
            if self.done {
                return None;
            }
            match self.chunks.recv() {
                Ok((turn, _)) if turn != self.turn => {}
                Ok((_, Some(samples))) => (self.buf, self.pos) = (samples, 0),
                _ => self.done = true,
            }
        }
        let s = self.buf[self.pos];
        self.pos += 1;
        Some(s as Sample)
    }
}

impl Source for WindowsSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        NonZero::new(self.info.channels).unwrap_or(NonZero::<u16>::MIN)
    }
    fn sample_rate(&self) -> SampleRate {
        NonZero::new(self.info.rate).unwrap_or(NonZero::<u32>::MIN)
    }
    fn total_duration(&self) -> Option<Duration> {
        self.info.dur
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        self.turn += 1;
        // Si el hilo ya no está, la canción se da por acabada en cuanto se pida lo siguiente.
        let _ = self.seeks.send((self.turn, pos));
        self.buf.clear();
        self.pos = 0;
        self.done = false;
        Ok(())
    }
}
