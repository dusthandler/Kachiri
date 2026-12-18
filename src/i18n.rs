//! Idioma de la interfaz: español (el original) o inglés.
//!
//! En el código los textos están en español; `tr("…")` devuelve el mismo texto o su traducción
//! según el idioma elegido, y `tf!("… {} …", valor)` hace lo mismo rellenando los huecos. Un
//! texto sin traducción sale en español en vez de fallar.
//!
//! El idioma se elige solo la primera vez (español si el sistema está en español, catalán,
//! gallego o euskera; inglés en el resto) y se puede cambiar abajo a la izquierda.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

/// `saved`: lo guardado en la configuración ("es", "en" o vacío = según el sistema).
pub fn init(saved: &str) {
    let english = match saved {
        "en" => true,
        "es" => false,
        _ => {
            let sys = sys_locale::get_locale().unwrap_or_default().to_lowercase();
            !["es", "ca", "gl", "eu"].iter().any(|l| sys == *l || sys.starts_with(&format!("{l}-")) || sys.starts_with(&format!("{l}_")))
        }
    };
    ENGLISH.store(english, Ordering::Relaxed);
}

pub fn is_english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

pub fn set_english(on: bool) {
    ENGLISH.store(on, Ordering::Relaxed);
}

fn table() -> &'static HashMap<&'static str, &'static str> {
    static T: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    T.get_or_init(|| EN.iter().copied().collect())
}

/// El texto en el idioma elegido.
pub fn tr(es: &'static str) -> &'static str {
    if is_english() { table().get(es).copied().unwrap_or(es) } else { es }
}

/// Igual, para textos que llegan ya montados (avisos del motor de audio).
pub fn dynamic(es: &str) -> String {
    if !is_english() {
        return es.to_string();
    }
    if let Some(en) = table().get(es) {
        return (*en).to_string();
    }
    match es.strip_prefix("No hay salida de audio") {
        Some(rest) => format!("No audio output{rest}"),
        None => es.to_string(),
    }
}

/// Rellena los huecos `{}` de una plantilla, en orden.
pub fn fill(template: &str, args: &[&dyn std::fmt::Display]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut parts = template.split("{}");
    if let Some(first) = parts.next() {
        out.push_str(first);
    }
    let mut args = args.iter();
    for part in parts {
        if let Some(a) = args.next() {
            out.push_str(&a.to_string());
        }
        out.push_str(part);
    }
    out
}

/// `format!` traducible: `tf!("{} canciones", n)`.
#[macro_export]
macro_rules! tf {
    ($tpl:literal $(, $arg:expr)* $(,)?) => {
        $crate::i18n::fill($crate::i18n::tr($tpl), &[$(&$arg as &dyn std::fmt::Display),*])
    };
}

/// Español -> inglés.
static EN: &[(&str, &str)] = &[
    ("  Cancelar  ", "  Cancel  "),
    ("  Eliminar  ", "  Delete  "),
    ("  Listo  ", "  Done  "),
    (" · buscando…", " · scanning…"),
    (" · temporal: se quita al cerrar Kachiri", " · temporary: gone when you quit Kachiri"),
    ("1 canción", "1 song"),
    ("1 canción añadida a «{}»", "1 song added to «{}»"),
    ("1 canción nueva", "1 new song"),
    ("1 canción ya no está", "1 song is gone"),
    ("1 estrella", "1 star"),
    ("1 lista", "1 list"),
    ("1 ya no está", "1 is gone"),
    ("ABIERTO AHORA", "OPEN NOW"),
    ("ARTISTA", "ARTIST"),
    ("Abriendo…", "Opening…"),
    ("Abrir carpeta de playlists", "Open playlists folder"),
    ("Activar sonido", "Unmute"),
    ("Aleatorio", "Shuffle"),
    ("Anterior (Ctrl+←)", "Previous (Ctrl+←)"),
    ("Apagar", "Turn off"),
    ("Apagar todos los LEDs", "Turn off all LEDs"),
    ("Archivos", "Files"),
    ("Arrastra canciones o carpetas aquí, o usa los botones de arriba.", "Drag songs or folders here, or use the buttons above."),
    ("Artista: ", "Artist: "),
    ("Añadir a", "Add to"),
    ("Añadir a la mezcla: las listas con el LED encendido se reproducen juntas", "Add to the mix: lists with their LED on play together"),
    ("Añadir canciones", "Add songs"),
    ("Añadir carpeta", "Add folder"),
    ("Añadir una carpeta entera", "Add a whole folder"),
    ("Aún no hay playlists.\nPulsa + para crear una.", "No playlists yet.\nPress + to create one."),
    ("BIBLIOTECA", "LIBRARY"),
    ("Busca también en las subcarpetas, y no mueve ni cambia ningún archivo.", "It looks in subfolders too, and never moves or changes any file."),
    ("Buscando canciones…", "Looking for songs…"),
    ("Buscando…", "Scanning…"),
    ("Buscar canciones nuevas", "Look for new songs"),
    ("Buscar título, artista, álbum o archivo · Enter para fijarla y sumar otra   (Ctrl+F)", "Search title, artist, album or file · Enter to pin it and add another   (Ctrl+F)"),
    ("Cargando tu música…", "Loading your music…"),
    ("Carpeta", "Folder"),
    ("Carpeta con música", "Folder with music"),
    ("Carpetas", "Folders"),
    ("Cerrar", "Close"),
    ("Cerrarlo (no borra nada del disco)", "Close it (nothing is deleted from disk)"),
    ("Clic para quitar las estrellas", "Click to remove the stars"),
    ("Crea una o arrastra canciones a la ventana.", "Create one or drag songs onto the window."),
    ("DURACIÓN", "LENGTH"),
    ("De dónde sale Toda la música", "Where All music comes from"),
    ("Dile a Kachiri dónde guardas tu música y la tendrás toda aquí para escucharla, buscarla y puntuarla.", "Tell Kachiri where you keep your music and you'll have it all here to play, search and rate."),
    ("Elegir carpeta de música", "Choose music folder"),
    ("Elegir qué carpetas forman tu biblioteca", "Choose which folders make up your library"),
    ("Elige tu carpeta de música", "Choose your music folder"),
    ("Eliminar…", "Delete…"),
    ("Eso ya estaba en tu biblioteca", "That was already in your library"),
    ("Esperando a la salida de audio…", "Waiting for the audio output…"),
    ("Estrellas", "Stars"),
    ("Filtrar por artista «{}»", "Filter by artist «{}»"),
    ("Filtrar por álbum «{}»", "Filter by album «{}»"),
    ("Formato no soportado o archivo dañado", "Unsupported format or damaged file"),
    ("Guardada como playlist: ponle el nombre que quieras", "Saved as a playlist: give it any name you like"),
    ("Guardar como playlist", "Save as playlist"),
    ("Guardar como playlist…", "Save as playlist…"),
    ("Guardarlo como una playlist normal, con el nombre que quieras, para que no se pierda al cerrar", "Save it as a regular playlist, with any name you like, so it isn't lost when you quit"),
    ("Importada", "Imported"),
    ("Importar playlist", "Import playlist"),
    ("Importar playlist…", "Import playlist…"),
    ("Ir a la canción", "Go to the song"),
    ("MEZCLA · {}", "MIX · {}"),
    ("Mi playlist", "My playlist"),
    ("Mostrar archivo", "Show file"),
    ("Mostrar en la carpeta", "Show in folder"),
    ("Nada coincide con «{}»", "Nothing matches «{}»"),
    ("Nada sonando", "Nothing playing"),
    ("Ninguna canción cumple los filtros", "No song matches the filters"),
    ("No había canciones nuevas que añadir", "There were no new songs to add"),
    ("No hay cambios en tus carpetas", "No changes in your folders"),
    ("No hay canciones en esas carpetas", "No songs in those folders"),
    ("No se encuentra «{}». Sus canciones se conservan por si es un disco sin conectar.", "Can't find «{}». Its songs are kept in case it is a drive that isn't connected."),
    ("No se encontraron archivos de audio", "No audio files found"),
    ("No se encuentra el archivo", "File not found"),
    ("No se encuentra «{}»", "Can't find «{}»"),
    ("No se pudieron guardar las estrellas: {}", "Couldn't save the ratings: {}"),
    ("No se pudo guardar la biblioteca: {}", "Couldn't save the library: {}"),
    ("No se pudo guardar «{}»: {}", "Couldn't save «{}»: {}"),
    ("No se pudo renombrar: {}", "Couldn't rename: {}"),
    ("Nueva playlist", "New playlist"),
    ("Nueva playlist…", "New playlist…"),
    ("Ordenar por artista", "Sort by artist"),
    ("Ordenar por carpetas", "Sort by folder"),
    ("Ordenar por duración", "Sort by length"),
    ("Ordenar por estrellas", "Sort by rating"),
    ("Ordenar por título", "Sort by title"),
    ("Ordenar por álbum", "Sort by album"),
    ("Para oír un audio suelto sin añadirlo a tu música, ábrelo con Kachiri desde tu explorador de archivos.", "To play a single audio file without adding it to your music, open it with Kachiri from your file manager."),
    ("Pausa (Espacio)", "Pause (Space)"),
    ("Kachiri busca canciones en estas carpetas y en todas sus subcarpetas. Las canciones sueltas que arrastres a Toda la música también aparecen aquí.", "Kachiri looks for songs in these folders and all their subfolders. Single songs you drag onto All music are listed here too."),
    ("Kachiri no reconoce ese archivo como audio", "Kachiri doesn't recognise that file as audio"),
    ("Kachiri no reproduce archivos «.{}»", "Kachiri can't play «.{}» files"),
    ("Playlist importada", "Playlist imported"),
    ("Playlist vacía", "Empty playlist"),
    ("Quitar", "Remove"),
    ("Quitar de Kachiri lo abierto ahora (no borra nada del disco)", "Remove what's open now from Kachiri (nothing is deleted from disk)"),
    ("Quitar de la lista", "Remove from the list"),
    ("Quitar de la mezcla", "Remove from the mix"),
    ("Quitar de la playlist", "Remove from playlist"),
    ("Quitar el filtro de estrellas", "Remove the star filter"),
    ("Quitar este filtro", "Remove this filter"),
    ("Quitar estrellas", "Remove stars"),
    ("Quitar filtros", "Clear filters"),
    ("Quitar {} canciones", "Remove {} songs"),
    ("Renombrar", "Rename"),
    ("Repetir: esta canción", "Repeat: this song"),
    ("Repetir: no", "Repeat: off"),
    ("Repetir: playlist", "Repeat: playlist"),
    ("Reproducir", "Play"),
    ("Reproducir (Espacio)", "Play (Space)"),
    ("Reproducir en aleatorio (lo que se ve en la lista)", "Shuffle play (what the list shows)"),
    ("Reproducir la mezcla en aleatorio", "Shuffle the mix"),
    ("Salida de audio recuperada", "Audio output is back"),
    ("Se borra el archivo de la playlist. Las canciones no se tocan.", "The playlist file is deleted. The songs are not touched."),
    ("Siguiente (Ctrl+→)", "Next (Ctrl+→)"),
    ("Silenciar", "Mute"),
    ("Sin estrellas", "Unrated"),
    ("Sin playlists", "No playlists"),
    ("Solo {}", "Only {}"),
    ("Suelta carpetas o canciones para añadirlas", "Drop folders or songs to add them"),
    ("Suelta para añadir", "Drop to add"),
    ("Sumar otra búsqueda…", "Add another search…"),
    ("También puedes arrastrar la carpeta a esta ventana. Después podrás añadir más.", "You can also drag the folder onto this window. You can add more later."),
    ("Temporal: se quita al cerrar", "Temporary: gone when you quit"),
    ("Toda la música", "All music"),
    ("Todas las canciones", "All songs"),
    ("Todavía no hay nada.", "Nothing here yet."),
    ("TÍTULO", "TITLE"),
    ("Ver solo canciones con ciertas estrellas", "Show only songs with certain ratings"),
    ("Volumen {} %", "Volume {} %"),
    ("Ya estaban en «{}»", "Already in «{}»"),
    ("Ya existe una playlist llamada «{}»", "There is already a playlist called «{}»"),
    ("Ya hay un archivo con ese nombre", "There is already a file with that name"),
    ("a Toda la música", "to All music"),
    ("a «{}»", "to «{}»"),
    ("con {} ★", "rated {} ★"),
    ("exactamente", "exactly"),
    ("o más", "or more"),
    ("sin puntuar", "unrated"),
    ("una playlist nueva", "a new playlist"),
    ("{}  (no encontrado)", "{}  (not found)"),
    ("{} canciones", "{} songs"),
    ("{} canciones añadidas a «{}»", "{} songs added to «{}»"),
    ("{} canciones nuevas", "{} new songs"),
    ("{} canciones ya no están", "{} songs are gone"),
    ("{} canciones {}", "{} songs {}"),
    ("{} estrellas", "{} stars"),
    ("{} listas", "{} lists"),
    ("{} o más", "{} or more"),
    ("{} y {} más", "{} and {} more"),
    ("{} ya no están", "{} are gone"),
    ("{}\nNo está en tu biblioteca ni en una playlist: se quita al cerrar Kachiri.\nClic derecho para guardarlo como playlist.", "{}\nIt isn't in your library or in a playlist: it goes away when you quit Kachiri.\nRight-click to save it as a playlist."),
    ("¿Eliminar «{}»?", "Delete «{}»?"),
    ("ÁLBUM", "ALBUM"),
    ("Álbum: ", "Album: "),
];
