#![allow(dead_code)]
#[path = "../src/app.rs"]
mod app;
#[path = "../src/library.rs"]
mod library;
use std::io::BufRead;
use std::path::Path;

fn esc(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o
}
fn opt(s: &Option<String>) -> String {
    match s { Some(v) => format!("\"{}\"", esc(v)), None => "null".into() }
}

fn raw(p: &Path) {
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;
    let f = std::fs::File::open(p).unwrap();
    let mss = MediaSourceStream::new(Box::new(f), Default::default());
    let mut h = Hint::new();
    if let Some(e) = p.extension().and_then(|e| e.to_str()) { h.with_extension(e); }
    match symphonia::default::get_probe().format(&h, mss, &FormatOptions::default(), &MetadataOptions::default()) {
        Err(e) => println!("probe error: {e}"),
        Ok(mut pr) => {
            if let Some(m) = pr.metadata.get() {
                println!("probe-meta current: {}", m.current().is_some());
                if let Some(r) = m.current() { for t in r.tags() { println!("  P {:?} {} = {}", t.std_key, t.key, t.value); } }
            } else { println!("probe-meta: none"); }
            if let Some(r) = pr.format.metadata().current() { for t in r.tags() { println!("  F {:?} {} = {}", t.std_key, t.key, t.value); } } else { println!("format-meta: none"); }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 2 && args[1] == "--raw" { for a in &args[2..] { println!("== {a}"); raw(Path::new(a)); } return; }
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let line = line.unwrap();
        let p = Path::new(line.trim_end_matches('\r'));
        match library::read_meta(p) {
            None => println!("{{\"p\":\"{}\",\"ok\":false}}", esc(&line)),
            Some(m) => println!(
                "{{\"p\":\"{}\",\"ok\":true,\"t\":{},\"a\":{},\"al\":{},\"d\":{}}}",
                esc(&line), opt(&m.title), opt(&m.artist), opt(&m.album),
                m.dur.map(|d| format!("{d:.2}")).unwrap_or("null".into())
            ),
        }
    }
}
