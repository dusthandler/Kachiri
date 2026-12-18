//! Prueba del decodificador de Opus: vuelca el audio decodificado (f32 intercalado) a un archivo
//! para compararlo con el de referencia de ffmpeg.  uso: opusdump ENTRADA SALIDA [segundos_de_salto]
#[path = "../src/opus.rs"]
mod opus;
use rodio::Source;
use std::io::Write;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut src = opus::OpusSource::open(std::path::Path::new(&a[1])).expect("no es un Opus que se pueda abrir");
    eprintln!("canales {}, duración {:?}", src.channels(), src.total_duration());
    if let Some(s) = a.get(3) {
        src.try_seek(std::time::Duration::from_secs_f64(s.parse().unwrap())).expect("salto");
    }
    let t0 = std::time::Instant::now();
    let pcm: Vec<f32> = src.collect();
    eprintln!("{} muestras en {:?}", pcm.len(), t0.elapsed());
    let mut out = std::io::BufWriter::new(std::fs::File::create(&a[2]).unwrap());
    for s in pcm {
        out.write_all(&s.to_le_bytes()).unwrap();
    }
}
