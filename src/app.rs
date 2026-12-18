//! Nombre e identificadores de la aplicación, en un solo sitio.
//!
//! Los instaladores y paquetes (carpeta `packaging/`) usan estos mismos valores.

/// Nombre que ve el usuario.
pub const NAME: &str = "Kachiri";

/// Identificador en minúsculas: carpeta de datos en Linux, servicio MPRIS, entrada de escritorio,
/// identificador de la ventana en Wayland…
pub const ID: &str = "kachiri";

/// Prefijo de las líneas propias dentro de las playlists (.m3u8). Los demás reproductores las
/// toman por comentarios y las ignoran.
pub const M3U_TAG: &str = "#KACHIRI";
