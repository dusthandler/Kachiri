//! Que el equipo no se duerma solo mientras el altavoz toca: es quien le va dando la música.
//! (La pantalla sí se puede apagar.)

#[cfg(windows)]
pub struct Awake;

#[cfg(windows)]
impl Awake {
    pub fn new() -> Awake {
        use windows::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
        // SAFETY: solo cambia una marca del hilo que llama, que es siempre el de la emisión.
        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
        Awake
    }
}

#[cfg(windows)]
impl Drop for Awake {
    fn drop(&mut self) {
        use windows::Win32::System::Power::{ES_CONTINUOUS, SetThreadExecutionState};
        // SAFETY: igual que arriba.
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    }
}

/// En Linux se le pide al escritorio (portal "Inhibit"); dura mientras viva la conexión.
#[cfg(not(windows))]
pub struct Awake {
    _bus: Option<zbus::blocking::Connection>,
}

#[cfg(not(windows))]
impl Awake {
    pub fn new() -> Awake {
        use std::collections::HashMap;
        use zbus::zvariant::Value;
        const IDLE: u32 = 8;
        let ask = || -> zbus::Result<zbus::blocking::Connection> {
            let bus = zbus::blocking::Connection::session()?;
            let why = HashMap::from([("reason", Value::from(crate::i18n::tr("Emitiendo música")))]);
            let portal = "org.freedesktop.portal.Desktop";
            bus.call_method(Some(portal), "/org/freedesktop/portal/desktop", Some("org.freedesktop.portal.Inhibit"), "Inhibit", &("", IDLE, why))?;
            Ok(bus)
        };
        Awake { _bus: ask().ok() }
    }
}
