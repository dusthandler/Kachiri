//! Prueba del formato de listas: lo que se guarda tiene que leerse exactamente igual.
#![allow(dead_code)]
#[path = "../src/app.rs"]
mod app;
#[path = "../src/library.rs"]
mod library;
use library::{parse_m3u, save_tracks, Track};
use std::path::PathBuf;

fn track(id: u64, path: &str, title: &str, artist: &str, album: &str, dur: Option<f64>, known: bool) -> Track {
    let mut t = Track::new(id, PathBuf::from(path));
    if known {
        t.title = title.into();
        t.artist = artist.into();
        t.album = album.into();
    }
    t.dur = dur;
    t.known = known;
    t.mtime = 1700000000 + id;
    t
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 {
        // Leer un archivo real y resumirlo.
        let bytes = std::fs::read(&args[1]).unwrap();
        let mut id = 0;
        let (tracks, current) = parse_m3u(&bytes, std::path::Path::new("/"), &mut id);
        let known = tracks.iter().filter(|t| t.known).count();
        let no_artist = tracks.iter().filter(|t| t.artist.is_empty()).count();
        println!("{} canciones, formato actual: {current}, ya leídas: {known}, sin artista: {no_artist}", tracks.len());
        for t in tracks.iter().filter(|t| t.title.contains("Bring me to Life") || t.title.contains("Disconnected")) {
            println!("  título={:?} artista={:?} álbum={:?} leída={}", t.title, t.artist, t.album, t.known);
        }
        return;
    }
    let dir = std::env::temp_dir().join("kachiri-formato");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("prueba.m3u8");
    let orig = vec![
        track(1, "/m/Evanescence - Bring me to Life.mp3", "Bring me to Life", "Evanescence", "Fallen", Some(237.4), true),
        track(2, "/m/Foo - Bar.mp3", "Foo - Bar", "", "", Some(100.0), true),
        track(3, "/m/x.mp3", "Goodbye - Gate 21 (Rock Remix)", "Serj Tankian", "Imperfect Remixes", Some(200.0), true),
        track(4, "/m/Sin leer - Todavia.mp3", "", "", "", None, false),
        track(5, "/m/y.mp3", "Con\nsalto", "A - B", "Disco", None, true),
        track(6, "/m/AC-DC.mp3", "Hells Bells", "AC/DC", "Back in Black", Some(312.0), true),
        track(7, "/m/z.mp3", "POP/STARS × MEGALOVANIA", "K/DA", "", Some(1.0), true),
        track(8, "/m/Grupo - Tema.mp3", "Grupo - Tema", "Grupo", "", Some(5.0), true),
    ];
    save_tracks(&file, &orig).unwrap();
    let bytes = std::fs::read(&file).unwrap();
    let mut id = 0;
    let (back, current) = parse_m3u(&bytes, &dir, &mut id);
    assert!(current, "el archivo recién guardado tiene que reconocerse como formato actual");
    assert_eq!(back.len(), orig.len());
    let norm = |s: &str| s.replace('\n', " ").trim().to_string();
    for (a, b) in orig.iter().zip(&back) {
        assert_eq!(a.path, b.path);
        assert_eq!(a.known, b.known, "leída: {:?}", a.path);
        assert_eq!(norm(&a.title), b.title, "título: {:?}", a.path);
        assert_eq!(a.artist, b.artist, "artista: {:?}", a.path);
        assert_eq!(a.album, b.album, "álbum: {:?}", a.path);
        assert_eq!(a.dur.map(|d| d.round()), b.dur, "duración: {:?}", a.path);
        assert_eq!(a.mtime, b.mtime);
    }
    // Segunda vuelta: guardar lo leído da el mismo archivo, byte a byte.
    let file2 = dir.join("prueba2.m3u8");
    save_tracks(&file2, &back).unwrap();
    assert!(std::fs::read(&file2).unwrap() == bytes, "guardar lo leído debería dar el mismo archivo");
    println!("formato: ida y vuelta correcta ({} canciones)", back.len());
    print!("{}", String::from_utf8_lossy(&bytes).lines().take(9).collect::<Vec<_>>().join("\n"));
    println!();
}
