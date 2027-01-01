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
    ("  Cerrar  ", "  Close  "),
    ("  Eliminar  ", "  Delete  "),
    ("  Listo  ", "  Done  "),
    ("  Parar  ", "  Stop  "),
    (" · buscando…", " · scanning…"),
    (" · temporal: se quita al cerrar Kachiri", " · temporary: gone when you quit Kachiri"),
    ("1 canción añadida a «{}»", "1 song added to «{}»"),
    ("1 canción en la Papelera", "1 song in the trash"),
    ("1 canción nueva", "1 new song"),
    ("1 canción ya no está", "1 song is gone"),
    ("1 canción", "1 song"),
    ("1 estrella", "1 star"),
    ("1 lista", "1 list"),
    ("1 playlist", "1 playlist"),
    ("1 problema", "1 problem"),
    ("1 ya no está", "1 is gone"),
    ("A TENER EN CUENTA", "WORTH KNOWING"),
    ("ABIERTO AHORA", "OPEN NOW"),
    ("ARTISTA", "ARTIST"),
    ("Abriendo…", "Opening…"),
    ("Abrir carpeta de playlists", "Open playlists folder"),
    ("Activar sonido", "Unmute"),
    ("Al día: {}", "Up to date: {}"),
    ("Aleatorio", "Shuffle"),
    ("Anterior (Ctrl+←)", "Previous (Ctrl+←)"),
    ("Apagar todos los LEDs", "Turn off all LEDs"),
    ("Apagar", "Turn off"),
    ("Archivos", "Files"),
    ("Arrastra canciones o carpetas aquí, o usa los botones de arriba.", "Drag songs or folders here, or use the buttons above."),
    ("Artista: ", "Artist: "),
    ("Añadir a la mezcla: las listas con el LED encendido se reproducen juntas", "Add to the mix: lists with their LED on play together"),
    ("Añadir a", "Add to"),
    ("Añadir canciones", "Add songs"),
    ("Añadir carpeta", "Add folder"),
    ("Añadir una carpeta entera", "Add a whole folder"),
    ("Aún no hay playlists.\nPulsa + para crear una.", "No playlists yet.\nPress + to create one."),
    ("BIBLIOTECA", "LIBRARY"),
    ("Baja las notificaciones del móvil, toca la que habla de USB y elige «Transferencia de archivos».", "Pull down the phone's notifications, tap the one about USB and choose “File transfer”."),
    ("Borradas: {}", "Deleted: {}"),
    ("Borrar {} que no hay en el PC", "Delete {} not on the PC"),
    ("Borrar {} que quitaste del PC", "Delete {} you removed from the PC"),
    ("Borrar {}", "Delete {}"),
    ("Busca también en las subcarpetas, y no mueve ni cambia ningún archivo.", "It looks in subfolders too, and never moves or changes any file."),
    ("Buscando altavoces…", "Looking for speakers…"),
    ("Buscando canciones…", "Looking for songs…"),
    ("Buscando…", "Scanning…"),
    ("Buscar canciones nuevas", "Look for new songs"),
    ("Buscar otra vez", "Search again"),
    ("Buscar título, artista, álbum o archivo · Enter para fijarla y sumar otra   (Ctrl+F)", "Search title, artist, album or file · Enter to pin it and add another   (Ctrl+F)"),
    ("Cada cambio pasa al otro lado. Si algo cambió en los dos, gana lo último.", "Each change goes to the other side. If something changed on both, the latest wins."),
    ("Canciones que has quitado", "Songs you've removed"),
    ("Canción {} de {}", "Song {} of {}"),
    ("Cargando tu música…", "Loading your music…"),
    ("Carpeta con música", "Folder with music"),
    ("Carpeta", "Folder"),
    ("Carpetas", "Folders"),
    ("Cerrar", "Close"),
    ("Cerrarlo (no borra nada del disco)", "Close it (nothing is deleted from disk)"),
    ("Clic para quitar las estrellas", "Click to remove the stars"),
    ("Comparando los dos lados…", "Comparing both sides…"),
    ("Comprueba el cable y vuelve a intentarlo.", "Check the cable and try again."),
    ("Conecta el móvil a este equipo con un cable USB y desbloquéalo.", "Connect the phone to this computer with a USB cable and unlock it."),
    ("Conectando con {}…", "Connecting to {}…"),
    ("Copiadas: {}", "Copied: {}"),
    ("Copiar {} ({})", "Copy {} ({})"),
    ("Crea una o arrastra canciones a la ventana.", "Create one or drag songs onto the window."),
    ("DURACIÓN", "LENGTH"),
    ("De dónde sale Toda la música", "Where All music comes from"),
    ("Del PC al móvil", "From PC to phone"),
    ("Del móvil al PC", "From phone to PC"),
    ("Desbloquéalo: hasta entonces no deja ver sus archivos.", "Unlock it: until then it won't show its files."),
    ("Desenchufa el móvil y vuelve a enchufarlo. Si sigue igual, instala el paquete «libmtp» de tu distribución, que trae el permiso.", "Unplug the phone and plug it in again. If nothing changes, install your distribution's “libmtp” package, which includes the permission."),
    ("Dile a Kachiri dónde guardas tu música y la tendrás toda aquí para escucharla, buscarla y puntuarla.", "Tell Kachiri where you keep your music and you'll have it all here to play, search and rate."),
    ("DÓNDE SUENA", "PLAYING ON"),
    ("EN EL MÓVIL", "ON THE PHONE"),
    ("EN ESTE EQUIPO", "ON THIS COMPUTER"),
    ("El altavoz no contesta", "The speaker isn't answering"),
    ("El altavoz no deja emitir ahora mismo", "The speaker won't accept casting right now"),
    ("El altavoz no ha podido con esta canción", "The speaker couldn't play this song"),
    ("El altavoz no llega a este equipo: permite Kachiri en el cortafuegos", "The speaker can't reach this computer: allow Kachiri in the firewall"),
    ("El archivo se queda en su carpeta y en tus playlists. Si te arrepientes, la vuelves a poner desde «Carpetas».", "The file stays in its folder and in your playlists. Changed your mind? Put it back from “Folders”."),
    ("El móvil está bloqueado", "The phone is locked"),
    ("El móvil no está en modo «Transferencia de archivos»", "The phone isn't in “File transfer” mode"),
    ("El móvil queda igual que este equipo.", "The phone ends up the same as this computer."),
    ("El sistema no deja a Kachiri hablar con el móvil", "The system won't let Kachiri talk to the phone"),
    ("Elegir carpeta de música", "Choose music folder"),
    ("Elegir qué carpetas forman tu biblioteca", "Choose which folders make up your library"),
    ("Elige tu carpeta de música", "Choose your music folder"),
    ("Eliminar…", "Delete…"),
    ("Emitiendo en {}", "Casting to {}"),
    ("Emitiendo música", "Casting music"),
    ("Emitir en un altavoz o una tele", "Cast to a speaker or TV"),
    ("Empezando…", "Starting…"),
    ("En el móvil, baja las notificaciones, toca la que habla de USB y elige «Transferencia de archivos».", "On the phone, pull down the notifications, tap the one about USB and choose “File transfer”."),
    ("En la Papelera: {}", "In the trash: {}"),
    ("Eso ya estaba en tu biblioteca", "That was already in your library"),
    ("Esperando a la salida de audio…", "Waiting for the audio output…"),
    ("Esperando al móvil…", "Waiting for the phone…"),
    ("Este equipo", "This computer"),
    ("Estrellas de 1 canción", "Stars of 1 song"),
    ("Estrellas de {} canciones", "Stars of {} songs"),
    ("Estrellas", "Stars"),
    ("Falta abrir Kachiri en el móvil", "Open Kachiri on the phone first"),
    ("Filtrar por artista «{}»", "Filter by artist «{}»"),
    ("Filtrar por álbum «{}»", "Filter by album «{}»"),
    ("Formato no soportado o archivo dañado", "Unsupported format or damaged file"),
    ("Guardada como playlist: ponle el nombre que quieras", "Saved as a playlist: give it any name you like"),
    ("Guardar como playlist", "Save as playlist"),
    ("Guardar como playlist…", "Save as playlist…"),
    ("Guardarlo como una playlist normal, con el nombre que quieras, para que no se pierda al cerrar", "Save it as a regular playlist, with any name you like, so it isn't lost when you quit"),
    ("Hay varios dispositivos conectados. ¿Con cuál?", "There are several devices connected. Which one?"),
    ("Hecho. Ya puedes desconectar el móvil.", "Done. You can unplug the phone now."),
    ("Importada", "Imported"),
    ("Importar playlist", "Import playlist"),
    ("Importar playlist…", "Import playlist…"),
    ("Instala Kachiri para Android y ábrelo una vez: así prepara el sitio donde se guardan las playlists y las estrellas.", "Install Kachiri for Android and open it once: that sets up the place where playlists and stars are kept."),
    ("Ir a la canción", "Go to the song"),
    ("Kachiri busca canciones en estas carpetas y en todas sus subcarpetas. Las canciones sueltas que arrastres a Toda la música también aparecen aquí.", "Kachiri looks for songs in these folders and all their subfolders. Single songs you drag onto All music are listed here too."),
    ("Kachiri no reconoce ese archivo como audio", "Kachiri doesn't recognise that file as audio"),
    ("Kachiri no reproduce archivos «.{}»", "Kachiri can't play «.{}» files"),
    ("La música, las playlists y las estrellas, iguales aquí y en Kachiri para Android. Por cable, sin internet ni cuentas.", "Your music, playlists and stars, the same here and in Kachiri for Android. Over a cable, with no internet or accounts."),
    ("Leyendo lo que hay en el móvil…", "Reading what's on the phone…"),
    ("Leyendo tu biblioteca…", "Reading your library…"),
    ("Lo más reciente de cada lado", "Latest from each side"),
    ("Lo tiene abierto el explorador de archivos", "Your file manager has it open"),
    ("Los archivos se quedan en su carpeta y en tus playlists. Si te arrepientes, las vuelves a poner desde «Carpetas».", "The files stay in their folder and in your playlists. Changed your mind? Put them back from “Folders”."),
    ("MEZCLA · {}", "MIX · {}"),
    ("Mandar a la Papelera", "Move to the trash"),
    ("Mandar a la Papelera {} que borraste en el móvil", "Move {} you deleted on the phone to the trash"),
    ("Mandar a la Papelera {}", "Move {} to the trash"),
    ("Mi playlist", "My playlist"),
    ("Mostrar archivo", "Show file"),
    ("Mostrar en la carpeta", "Show in folder"),
    ("NO HA PODIDO SER", "COULDN'T BE DONE"),
    ("Nada coincide con «{}»", "Nothing matches «{}»"),
    ("Nada sonando", "Nothing playing"),
    ("Ninguna canción cumple los filtros", "No song matches the filters"),
    ("No cabe en el móvil: faltan {}. Haz sitio en el móvil o quita música de tu biblioteca.", "It doesn't fit on the phone: {} short. Free up space on the phone or remove music from your library."),
    ("No desconectes el móvil hasta que termine.", "Don't unplug the phone until it's finished."),
    ("No había canciones nuevas que añadir", "There were no new songs to add"),
    ("No hay cambios en tus carpetas", "No changes in your folders"),
    ("No hay canciones en esas carpetas", "No songs in those folders"),
    ("No se encontraron archivos de audio", "No audio files found"),
    ("No se encuentra el archivo", "File not found"),
    ("No se encuentra «{}»", "Can't find «{}»"),
    ("No se encuentra «{}», una de las carpetas de tu biblioteca. Conecta ese disco (o quita la carpeta) antes de sincronizar: si no, parecería que sus canciones se han borrado.", "Can't find “{}”, one of your library folders. Connect that drive (or remove the folder) before syncing: otherwise it would look like its songs were deleted."),
    ("No se encuentra «{}». Sus canciones se conservan por si es un disco sin conectar.", "Can't find «{}». Its songs are kept in case it is a drive that isn't connected."),
    ("No se ha podido conectar con el altavoz", "Couldn't connect to the speaker"),
    ("No se ha podido mandar a la Papelera «{}»: {}", "Couldn't move “{}” to the trash: {}"),
    ("No se pudieron guardar las estrellas: {}", "Couldn't save the ratings: {}"),
    ("No se pudo guardar la biblioteca: {}", "Couldn't save the library: {}"),
    ("No se pudo guardar «{}»: {}", "Couldn't save «{}»: {}"),
    ("No se pudo renombrar: {}", "Couldn't rename: {}"),
    ("No se puede leer el móvil", "Can't read the phone"),
    ("No se ve ninguno. El altavoz tiene que estar encendido y en la misma red que este equipo.", "None found. The speaker has to be on and on the same network as this computer."),
    ("Nueva playlist", "New playlist"),
    ("Nueva playlist…", "New playlist…"),
    ("Ordenar por artista", "Sort by artist"),
    ("Ordenar por carpetas", "Sort by folder"),
    ("Ordenar por duración", "Sort by length"),
    ("Ordenar por estrellas", "Sort by rating"),
    ("Ordenar por título", "Sort by title"),
    ("Ordenar por álbum", "Sort by album"),
    ("Otro dispositivo está usando el altavoz", "Another device is using the speaker"),
    ("Otro programa está usando el móvil", "Another program is using the phone"),
    ("Para oír un audio suelto sin añadirlo a tu música, ábrelo con Kachiri desde tu explorador de archivos.", "To play a single audio file without adding it to your music, open it with Kachiri from your file manager."),
    ("Parado. Lo que ya se había copiado se queda; al seguir, continúa por donde iba.", "Stopped. What was already copied stays; when you continue, it picks up where it left off."),
    ("Parando…", "Stopping…"),
    ("Pasa aquí lo nuevo, cambiado o borrado en el móvil. Lo que el móvil nunca ha tenido no se toca.", "Brings over what's new, changed or deleted on the phone. What the phone never had isn't touched."),
    ("Pausa (Espacio)", "Pause (Space)"),
    ("Playlist importada", "Playlist imported"),
    ("Playlist vacía", "Empty playlist"),
    ("Poner al día {}", "Update {}"),
    ("Primero elige tu carpeta de música en Toda la música: es la que se sincroniza.", "First choose your music folder in All music: that's what gets synced."),
    ("Quitada de Toda la música. El archivo sigue en su carpeta.", "Removed from All music. The file is still in its folder."),
    ("Quitar de Kachiri lo abierto ahora (no borra nada del disco)", "Remove what's open now from Kachiri (nothing is deleted from disk)"),
    ("Quitar de Toda la música", "Remove from All music"),
    ("Quitar de la lista", "Remove from the list"),
    ("Quitar de la mezcla", "Remove from the mix"),
    ("Quitar de la playlist", "Remove from playlist"),
    ("Quitar el filtro de estrellas", "Remove the star filter"),
    ("Quitar este filtro", "Remove this filter"),
    ("Quitar estrellas", "Remove stars"),
    ("Quitar filtros", "Clear filters"),
    ("Quitar {} canciones", "Remove {} songs"),
    ("Quitar", "Remove"),
    ("Quitar {} canciones…", "Remove {} songs…"),
    ("Quitar…", "Remove…"),
    ("Renombrar", "Rename"),
    ("Repetir: esta canción", "Repeat: this song"),
    ("Repetir: no", "Repeat: off"),
    ("Repetir: playlist", "Repeat: playlist"),
    ("Reproducir (Espacio)", "Play (Space)"),
    ("Reproducir en aleatorio (lo que se ve en la lista)", "Shuffle play (what the list shows)"),
    ("Reproducir la mezcla en aleatorio", "Shuffle the mix"),
    ("Reproducir", "Play"),
    ("Salida de audio recuperada", "Audio output is back"),
    ("Se borra el archivo de la playlist. Las canciones no se tocan.", "The playlist file is deleted. The songs are not touched."),
    ("Se ha dejado de emitir desde el altavoz", "Casting was stopped from the speaker"),
    ("Se ha perdido la conexión con el altavoz", "The connection to the speaker was lost"),
    ("Se ha perdido la conexión con el móvil a mitad. Lo que ya se había copiado está bien; al seguir, continúa por donde iba.", "Lost the connection to the phone halfway. What was already copied is fine; when you continue, it picks up where it left off."),
    ("Se ha perdido la conexión con el móvil", "Lost the connection to the phone"),
    ("Se va de tu disco, y también de tus playlists. Se puede recuperar desde la Papelera.", "It leaves your disk, and your playlists too. You can restore it from the trash."),
    ("Se van de tu disco, y también de tus playlists. Se pueden recuperar desde la Papelera.", "They leave your disk, and your playlists too. You can restore them from the trash."),
    ("Seguir", "Continue"),
    ("Si es la primera vez, abre Kachiri en el móvil para que prepare su sitio.", "If it's the first time, open Kachiri on the phone so it can set up its place."),
    ("Siguiente (Ctrl+→)", "Next (Ctrl+→)"),
    ("Silenciar", "Mute"),
    ("Sin copiar {} de playlists del móvil, por estar fuera de Música/Kachiri", "Not copying {} from the phone's playlists, as they're outside Music/Kachiri"),
    ("Sin copiar {}: ya va otra con la misma carpeta y nombre", "Not copying {}: another one with the same folder and name already goes"),
    ("Sin estrellas", "Unrated"),
    ("Sin playlists", "No playlists"),
    ("Sin tocar {} de este equipo que no hay en el móvil", "Leaving alone {} on this computer that the phone doesn't have"),
    ("Sincronizar con el móvil", "Sync with your phone"),
    ("Sincronizar con el móvil…", "Sync with your phone…"),
    ("Sincronizar con {}", "Sync with {}"),
    ("Sincronizar", "Sync"),
    ("Solo un programa a la vez puede hablar con el móvil. Cierra el que lo esté usando y vuelve a intentarlo.", "Only one program at a time can talk to the phone. Close the one that's using it and try again."),
    ("Solo un programa a la vez puede hablar con el móvil. Cierra «{}» y vuelve a intentarlo.", "Only one program at a time can talk to the phone. Close “{}” and try again."),
    ("Solo un programa a la vez puede hablar con el móvil. Kachiri puede pedirle que lo suelte; si estabas copiando algo con él, espera a que termine.", "Only one program at a time can talk to the phone. Kachiri can ask it to let go; if you were copying something with it, wait until it finishes."),
    ("Solo {}", "Only {}"),
    ("Soltarlo y seguir", "Release it and continue"),
    ("Suelta carpetas o canciones para añadirlas", "Drop folders or songs to add them"),
    ("Suelta para añadir", "Drop to add"),
    ("Sumar otra búsqueda…", "Add another search…"),
    ("Sustituir {} (lo de antes va a la Papelera)", "Replace {} (the old version goes to the trash)"),
    ("También puedes arrastrar la carpeta a esta ventana. Después podrás añadir más.", "You can also drag the folder onto this window. You can add more later."),
    ("Temporal: se quita al cerrar", "Temporary: gone when you quit"),
    ("Terminado, pero algunas cosas no han podido ser. Lo que falta se volverá a intentar la próxima vez.", "Finished, but some things couldn't be done. What's missing will be tried again next time."),
    ("Terminando: estrellas y playlists…", "Finishing: stars and playlists…"),
    ("Toda la música", "All music"),
    ("Todas las canciones", "All songs"),
    ("Todavía no hay nada.", "Nothing here yet."),
    ("Todo está al día: no hay nada que hacer.", "Everything is up to date: nothing to do."),
    ("TÍTULO", "TITLE"),
    ("Ver solo canciones con ciertas estrellas", "Show only songs with certain ratings"),
    ("Volumen {} %", "Volume {} %"),
    ("Volver a intentar", "Try again"),
    ("Volver a poner", "Put back"),
    ("WPD no ha dado dónde escribir", "Windows didn't say where to write"),
    ("Ya estaban en «{}»", "Already in «{}»"),
    ("Ya existe una playlist llamada «{}»", "There is already a playlist called «{}»"),
    ("Ya hay un archivo con ese nombre", "There is already a file with that name"),
    ("a Toda la música", "to All music"),
    ("a «{}»", "to «{}»"),
    ("con {} ★", "rated {} ★"),
    ("el almacenamiento del móvil no está disponible", "the phone's storage isn't available"),
    ("el archivo ha cambiado mientras se copiaba", "the file changed while it was being copied"),
    ("el móvil está ocupado", "the phone is busy"),
    ("el móvil ha contestado algo que no se entiende", "the phone answered something that can't be understood"),
    ("el móvil ha enviado menos de lo que dijo", "the phone sent less than it said"),
    ("el móvil ha respondido con el error {}", "the phone answered with error {}"),
    ("el móvil no acepta más datos", "the phone doesn't accept any more data"),
    ("el móvil no contesta", "the phone isn't answering"),
    ("el móvil no deja escribir ahí", "the phone won't allow writing there"),
    ("el móvil no ha dicho dónde dejarlo", "the phone didn't say where to put it"),
    ("el nombre es demasiado largo", "the name is too long"),
    ("exactamente", "exactly"),
    ("menos de 1 min", "less than 1 min"),
    ("no queda sitio en el móvil", "the phone is full"),
    ("o más", "or more"),
    ("quedan {} min", "{} min left"),
    ("respuesta incompleta", "incomplete answer"),
    ("se ha desconectado el móvil", "the phone was unplugged"),
    ("sin puntuar", "unrated"),
    ("una playlist nueva", "a new playlist"),
    ("ya no está en el móvil", "it's no longer on the phone"),
    ("{}  (no encontrado)", "{}  (not found)"),
    ("{} canciones añadidas a «{}»", "{} songs added to «{}»"),
    ("{} canciones en la Papelera", "{} songs in the trash"),
    ("{} canciones nuevas", "{} new songs"),
    ("{} canciones quitadas de Toda la música. Los archivos siguen en su carpeta.", "{} songs removed from All music. The files are still in their folders."),
    ("{} canciones ya no están", "{} songs are gone"),
    ("{} canciones {}", "{} songs {}"),
    ("{} canciones", "{} songs"),
    ("{} de {}", "{} of {}"),
    ("{} estrellas", "{} stars"),
    ("{} listas", "{} lists"),
    ("{} o más", "{} or more"),
    ("{} playlists", "{} playlists"),
    ("{} problemas", "{} problems"),
    ("{} y {} más", "{} and {} more"),
    ("{} ya no están", "{} are gone"),
    ("{}\nNo está en tu biblioteca ni en una playlist: se quita al cerrar Kachiri.\nClic derecho para guardarlo como playlist.", "{}\nIt isn't in your library or in a playlist: it goes away when you quit Kachiri.\nRight-click to save it as a playlist."),
    ("«{}» ya existe y no es una carpeta", "“{}” already exists and isn't a folder"),
    ("¿Eliminar «{}»?", "Delete «{}»?"),
    ("¿Quitar {} canciones?", "Remove {} songs?"),
    ("¿Quitar «{}»?", "Remove «{}»?"),
    ("ÁLBUM", "ALBUM"),
    ("Álbum: ", "Album: "),
];
