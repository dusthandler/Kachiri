//! Prueba del AAC que decodifica Windows (src/mf.rs), en un Windows de verdad.
//!
//! Uso: aac_windows archivos…   Cada uno lleva un tono que sube 50 Hz cada segundo (300 Hz, 350 Hz…): así se
//! ve si suena lo que toca y si los saltos caen en su sitio.
#![allow(dead_code)]

#[cfg(windows)]
#[path = "../src/mf.rs"]
mod mf;

#[cfg(not(windows))]
fn main() {}

/// Frecuencia de un trozo de un canal, por los cruces por cero.
#[cfg(windows)]
fn tone(x: &[f32], rate: u32) -> f64 {
    let ups: Vec<usize> = (1..x.len()).filter(|&i| x[i - 1] < 0.0 && x[i] >= 0.0).collect();
    match (ups.first(), ups.last()) {
        (Some(a), Some(b)) if b > a => (ups.len() - 1) as f64 * rate as f64 / (b - a) as f64,
        _ => 0.0,
    }
}

/// En qué segundo del original está el principio de `x`, por el sitio donde cambia el tono.
#[cfg(windows)]
fn place(x: &[f32], rate: u32) -> Option<f64> {
    let win = rate as usize / 20;
    let first = ((tone(x.get(..win)?, rate) - 300.0) / 50.0).round();
    let next = 300.0 + 50.0 * (first + 1.0);
    let mut i = 0;
    while i + win < x.len() {
        if (tone(&x[i..i + win], rate) - next).abs() < 8.0 {
            return Some(first + 1.0 - i as f64 / rate as f64);
        }
        i += rate as usize / 500;
    }
    None
}

#[cfg(windows)]
fn main() {
    use rodio::Source;
    use std::time::{Duration, Instant};
    for path in std::env::args_os().skip(1).map(std::path::PathBuf::from) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let inside = std::fs::File::open(&path).ok().and_then(|f| rodio::Decoder::try_from(f).ok()).is_some();
        let t = Instant::now();
        let Some(mut s) = mf::WindowsSource::open(&path) else {
            println!("{name}: Windows no lo abre ({:.0} ms); el de dentro: {inside}", t.elapsed().as_secs_f64() * 1e3);
            continue;
        };
        let opened = t.elapsed().as_secs_f64() * 1e3;
        let (ch, rate, dur) = (s.channels().get() as usize, s.sample_rate().get(), s.total_duration());
        let t = Instant::now();
        let all: Vec<f32> = s.by_ref().collect();
        let took = t.elapsed().as_secs_f64() * 1e3;
        let left: Vec<f32> = all.iter().step_by(ch).copied().collect();
        let peak = all.iter().fold(0f32, |a, b| a.max(b.abs()));
        print!(
            "{name}: abre en {opened:.0} ms, {ch} canales, {rate} Hz, dice {:.3} s, salen {:.3} s en {took:.0} ms, pico {peak:.2}, de dentro: {inside}",
            dur.map_or(0.0, |d| d.as_secs_f64()),
            left.len() as f64 / rate as f64
        );
        let second = |k: usize| left.get(k * rate as usize + rate as usize / 4..(k + 1) * rate as usize - rate as usize / 4);
        let bad: Vec<usize> = (0..left.len() / rate as usize)
            .filter(|&k| second(k).is_some_and(|x| (tone(x, rate) - (300 + 50 * k) as f64).abs() > 4.0))
            .collect();
        print!(", segundos mal: {bad:?}, saltos:");
        for want in [12.4, 3.0, 0.0, 28.9, 7.77] {
            let t = Instant::now();
            s.try_seek(Duration::from_secs_f64(want)).unwrap();
            let x: Vec<f32> = s.by_ref().take(rate as usize * ch * 2).collect::<Vec<_>>().iter().step_by(ch).copied().collect();
            let ms = t.elapsed().as_secs_f64() * 1e3;
            match place(&x, rate) {
                Some(at) => print!(" {want}→{at:.3} ({ms:.0} ms)"),
                None => print!(" {want}→? ({} muestras)", x.len()),
            }
        }
        println!();
    }
}
