//! El móvil por cable en Windows, con la API de dispositivos portátiles del sistema (WPD).
//!
//! Es la misma vía que usa el Explorador: el móvil en "Transferencia de archivos" habla MTP y
//! Windows ya trae el controlador. No hace falta instalar nada, ni la depuración USB.
//!
//! Todo lo de COM va en el hilo que abre el móvil (`open`) y no sale de él: `WpdDevice` no se puede
//! mandar a otro hilo.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::marker::PhantomData;
use std::path::Path;
use std::sync::OnceLock;

use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_NOTIFY_ACTION, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL, CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL, CM_NOTIFY_EVENT_DATA,
    CM_NOTIFY_FILTER, CM_NOTIFY_FILTER_0, CM_NOTIFY_FILTER_0_0, CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, CM_Register_Notification,
    CR_SUCCESS, HCMNOTIFICATION,
};
use windows::Win32::Devices::PortableDevices::*;
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, PROPERTYKEY};
use windows::Win32::Storage::FileSystem::SECURITY_IMPERSONATION;
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemAlloc, CoTaskMemFree, CoUninitialize,
    IStream, STGC_DEFAULT, STGM_READ,
};
use windows::Win32::System::Variant::{VT_DATE, VT_LPWSTR};
use windows::core::{GUID, HSTRING, Interface, PWSTR};

use crate::i18n::tr;
use crate::localtime::{local_to_unix, unix_to_local};
use crate::phone::{Found, OpenError};
use crate::sync::{DevFile, Device, cancelled};

// ------------------------------------------------------------------------- utilidades de COM

/// COM en modo multihilo mientras viva (cada hilo que lo usa lo abre y lo cierra).
struct Com(PhantomData<*const ()>);

impl Com {
    fn new() -> Com {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        Com(PhantomData)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

/// Texto que Windows ha reservado para nosotros: se copia y se libera.
unsafe fn take_string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let s = String::from_utf16_lossy(p.as_wide());
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

fn prop(vt: windows::Win32::System::Variant::VARENUM, v: PROPVARIANT_0_0_0) -> PROPVARIANT {
    PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 { vt, wReserved1: 0, wReserved2: 0, wReserved3: 0, Anonymous: v }),
        },
    }
}

/// Un identificador de objeto como lo quiere WPD en sus listas (VT_LPWSTR).
fn prop_str(s: &str) -> PROPVARIANT {
    let wide: Vec<u16> = s.encode_utf16().chain([0]).collect();
    unsafe {
        let mem = CoTaskMemAlloc(wide.len() * 2) as *mut u16;
        if !mem.is_null() {
            std::ptr::copy_nonoverlapping(wide.as_ptr(), mem, wide.len());
        }
        prop(VT_LPWSTR, PROPVARIANT_0_0_0 { pwszVal: PWSTR(mem) })
    }
}

fn io_err(e: windows::core::Error) -> io::Error {
    // Desconectado, sin responder o cerrado: que se sepa que el problema es el cable y no el archivo.
    let gone = [0x8007_001Fu32, 0x8007_0015, 0x8007_048F, 0x8007_0037, 0x802A_0002, 0x8007_01B1, 0x8007_0016];
    let kind = if gone.contains(&(e.code().0 as u32)) { io::ErrorKind::NotConnected } else { io::ErrorKind::Other };
    let text = e.message();
    let text = if text.trim().is_empty() { format!("0x{:08X}", e.code().0) } else { text.trim().to_string() };
    io::Error::new(kind, text)
}

// ------------------------------------------------------------------------- fechas

const DAY_1970: f64 = 25569.0; // 1-1-1970 en días desde el 30-12-1899

/// Fecha de MTP (hora local, en días desde 1899) → segundos desde 1970.
fn unix_of_date(date: f64) -> u64 {
    let local = ((date - DAY_1970) * 86400.0).round() as i64;
    if local <= 0 { 0 } else { local_to_unix(local) }
}

fn date_of_unix(secs: u64) -> f64 {
    unix_to_local(secs) as f64 / 86400.0 + DAY_1970
}

// ------------------------------------------------------------------------- qué móviles hay

/// Identificadores de los móviles conectados por USB. WPD también enseña los pinchos y discos USB
/// (por otra vía, "wpdbusenum"): esos no.
unsafe fn usb_ids(manager: &IPortableDeviceManager) -> Vec<String> {
    unsafe {
        let _ = manager.RefreshDeviceList();
        let mut n = 0u32;
        if manager.GetDevices(std::ptr::null_mut(), &mut n).is_err() || n == 0 {
            return Vec::new();
        }
        let mut ids = vec![PWSTR::null(); n as usize];
        if manager.GetDevices(ids.as_mut_ptr(), &mut n).is_err() {
            return Vec::new();
        }
        ids.truncate(n as usize);
        ids.into_iter()
            .map(|p| take_string(p))
            // 05ac es Apple: el iPhone solo enseña sus fotos y no hay Kachiri para él.
            .filter(|id| {
                let id = id.to_ascii_lowercase();
                id.starts_with(r"\\?\usb#") && !id.contains("vid_05ac")
            })
            .collect()
    }
}

unsafe fn friendly_name(manager: &IPortableDeviceManager, id: &str) -> String {
    unsafe {
        let hid = HSTRING::from(id);
        let mut n = 0u32;
        let _ = manager.GetDeviceFriendlyName(&hid, PWSTR::null(), &mut n);
        if n == 0 {
            return String::new();
        }
        let mut buf = vec![0u16; n as usize + 1];
        if manager.GetDeviceFriendlyName(&hid, PWSTR(buf.as_mut_ptr()), &mut n).is_err() {
            return String::new();
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }
}

/// Móviles conectados ahora mismo en modo "Transferencia de archivos".
pub fn list() -> Vec<Found> {
    let _com = Com::new();
    unsafe {
        let Ok(manager) = CoCreateInstance::<_, IPortableDeviceManager>(&PortableDeviceManager, None, CLSCTX_INPROC_SERVER) else {
            return Vec::new();
        };
        usb_ids(&manager)
            .into_iter()
            .map(|id| {
                let name = friendly_name(&manager, &id);
                Found { name: if name.trim().is_empty() { "Android".into() } else { name.trim().to_string() }, id }
            })
            .collect()
    }
}

static WATCHER: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Windows llama aquí (desde un hilo suyo) cuando se conecta o desconecta un dispositivo portátil.
unsafe extern "system" fn on_change(
    _h: HCMNOTIFICATION,
    _ctx: *const core::ffi::c_void,
    action: CM_NOTIFY_ACTION,
    _data: *const CM_NOTIFY_EVENT_DATA,
    _size: u32,
) -> u32 {
    if action == CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL || action == CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL {
        if let Some(f) = WATCHER.get() {
            f();
        }
    }
    0
}

/// Pide a Windows que avise al conectar o desconectar un móvil. No se pregunta cada cierto tiempo.
pub fn watch(f: impl Fn() + Send + Sync + 'static) {
    if WATCHER.set(Box::new(f)).is_err() {
        return;
    }
    let filter = CM_NOTIFY_FILTER {
        cbSize: std::mem::size_of::<CM_NOTIFY_FILTER>() as u32,
        FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
        u: CM_NOTIFY_FILTER_0 { DeviceInterface: CM_NOTIFY_FILTER_0_0 { ClassGuid: GUID_DEVINTERFACE_WPD } },
        ..Default::default()
    };
    let mut h = HCMNOTIFICATION::default();
    // El registro dura lo que dure Kachiri: no se anula.
    let r = unsafe { CM_Register_Notification(&filter, None, Some(on_change), &mut h) };
    debug_assert!(r == CR_SUCCESS);
}

// ------------------------------------------------------------------------- el móvil

#[derive(Clone, Debug)]
struct Child {
    id: String,
    name: String,
    folder: bool,
    size: u64,
    mtime: u64,
}

pub struct WpdDevice {
    name: String,
    storage: String,
    content: IPortableDeviceContent,
    props: IPortableDeviceProperties,
    resources: IPortableDeviceResources,
    keys: IPortableDeviceKeyCollection,
    /// Lo que ya se ha leído de cada carpeta en esta sesión, por ruta.
    dirs: HashMap<String, Vec<Child>>,
    device: IPortableDevice,
    // El último: COM se cierra cuando ya se ha soltado todo lo demás.
    _com: Com,
}

fn parent_of(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

fn format_of(name: &str) -> (GUID, GUID) {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "mp3" => (WPD_CONTENT_TYPE_AUDIO, WPD_OBJECT_FORMAT_MP3),
        "m4a" | "mp4" | "alac" => (WPD_CONTENT_TYPE_AUDIO, WPD_OBJECT_FORMAT_M4A),
        "flac" => (WPD_CONTENT_TYPE_AUDIO, WPD_OBJECT_FORMAT_FLAC),
        "wav" | "wave" => (WPD_CONTENT_TYPE_AUDIO, WPD_OBJECT_FORMAT_WAVE),
        "ogg" | "oga" | "opus" => (WPD_CONTENT_TYPE_AUDIO, WPD_OBJECT_FORMAT_OGG),
        "aac" => (WPD_CONTENT_TYPE_AUDIO, WPD_OBJECT_FORMAT_AAC),
        "aif" | "aiff" => (WPD_CONTENT_TYPE_AUDIO, WPD_OBJECT_FORMAT_AIFF),
        _ => (WPD_CONTENT_TYPE_GENERIC_FILE, WPD_OBJECT_FORMAT_UNSPECIFIED),
    }
}

/// Abre un móvil de los que da `list`.
pub fn open(id: &str) -> Result<WpdDevice, OpenError> {
    let com = Com::new();
    let fail = |e: windows::core::Error| {
        let e = io_err(e);
        if e.kind() == io::ErrorKind::NotConnected { OpenError::Gone } else { OpenError::Other(e.to_string()) }
    };
    unsafe {
        let info: IPortableDeviceValues = CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER).map_err(fail)?;
        let _ = info.SetStringValue(&WPD_CLIENT_NAME, &HSTRING::from(crate::app::NAME));
        let _ = info.SetUnsignedIntegerValue(&WPD_CLIENT_MAJOR_VERSION, 1);
        let _ = info.SetUnsignedIntegerValue(&WPD_CLIENT_MINOR_VERSION, 1);
        let _ = info.SetUnsignedIntegerValue(&WPD_CLIENT_REVISION, 0);
        let _ = info.SetUnsignedIntegerValue(&WPD_CLIENT_SECURITY_QUALITY_OF_SERVICE, SECURITY_IMPERSONATION.0);
        let _ = info.SetUnsignedIntegerValue(&WPD_CLIENT_DESIRED_ACCESS, GENERIC_READ.0 | GENERIC_WRITE.0);
        let device: IPortableDevice = CoCreateInstance(&PortableDeviceFTM, None, CLSCTX_INPROC_SERVER).map_err(fail)?;
        device.Open(&HSTRING::from(id), &info).map_err(fail)?;
        let content = device.Content().map_err(fail)?;
        let props = content.Properties().map_err(fail)?;
        let resources = content.Transfer().map_err(fail)?;
        let keys: IPortableDeviceKeyCollection =
            CoCreateInstance(&PortableDeviceKeyCollection, None, CLSCTX_INPROC_SERVER).map_err(fail)?;
        for k in [
            &WPD_OBJECT_ORIGINAL_FILE_NAME,
            &WPD_OBJECT_NAME,
            &WPD_OBJECT_CONTENT_TYPE,
            &WPD_OBJECT_SIZE,
            &WPD_OBJECT_DATE_MODIFIED,
        ] {
            keys.Add(k).map_err(fail)?;
        }
        let name = take_name(&props);
        let mut dev = WpdDevice {
            name,
            storage: String::new(),
            content,
            props,
            resources,
            keys,
            dirs: HashMap::new(),
            device,
            _com: com,
        };
        // Los almacenamientos: el interno es el que tiene la carpeta "Android" con los datos de las
        // apps. Bloqueado, el móvil no enseña ninguno; en modo fotos (PTP) faltan las carpetas.
        let storages = dev.ids_in("DEVICE").map_err(|e| {
            if e.kind() == io::ErrorKind::NotConnected { OpenError::Gone } else { OpenError::Other(e.to_string()) }
        })?;
        if storages.is_empty() {
            return Err(OpenError::Locked);
        }
        for s in storages {
            dev.storage = s;
            dev.dirs.clear();
            if dev.find("Android").is_ok_and(|c| c.is_some_and(|c| c.folder)) {
                return Ok(dev);
            }
        }
        Err(OpenError::NotFileTransfer)
    }
}

unsafe fn take_name(props: &IPortableDeviceProperties) -> String {
    unsafe {
        props
            .GetValues(WPD_DEVICE_OBJECT_ID, None)
            .ok()
            .and_then(|v| {
                [&WPD_DEVICE_FRIENDLY_NAME, &WPD_DEVICE_MODEL]
                    .into_iter()
                    .filter_map(|k| v.GetStringValue(k).ok().map(|s| take_string(s)))
                    .find(|s| !s.trim().is_empty())
            })
            .unwrap_or_else(|| "Android".into())
    }
}

impl WpdDevice {
    fn ids_in(&self, parent: &str) -> io::Result<Vec<String>> {
        let mut out = Vec::new();
        unsafe {
            let e = self.content.EnumObjects(0, &HSTRING::from(parent), None).map_err(io_err)?;
            loop {
                let mut batch = [PWSTR::null(); 64];
                let mut n = 0u32;
                let hr = e.Next(&mut batch, &mut n);
                hr.ok().map_err(io_err)?;
                out.extend(batch[..n as usize].iter().map(|p| take_string(*p)));
                // S_FALSE: no quedan más.
                if n == 0 || hr.0 != 0 {
                    break;
                }
            }
        }
        Ok(out)
    }

    fn info(&self, id: &str) -> io::Result<Child> {
        unsafe {
            let v = self.props.GetValues(&HSTRING::from(id), &self.keys).map_err(io_err)?;
            let text = |k: &PROPERTYKEY| v.GetStringValue(k).ok().map(|p| take_string(p)).filter(|s| !s.is_empty());
            let name = text(&WPD_OBJECT_ORIGINAL_FILE_NAME).or_else(|| text(&WPD_OBJECT_NAME)).unwrap_or_default();
            let kind = v.GetGuidValue(&WPD_OBJECT_CONTENT_TYPE).unwrap_or_default();
            let mtime = match v.GetValue(&WPD_OBJECT_DATE_MODIFIED) {
                Ok(p) if p.vt() == VT_DATE => unix_of_date(p.Anonymous.Anonymous.Anonymous.date),
                _ => 0,
            };
            Ok(Child {
                id: id.to_string(),
                name,
                folder: kind == WPD_CONTENT_TYPE_FOLDER || kind == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT,
                size: v.GetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE).unwrap_or(0),
                mtime,
            })
        }
    }

    /// Lo que hay en una carpeta ("" = la raíz del almacenamiento). `None` si no existe.
    fn children(&mut self, dir: &str) -> io::Result<Option<&Vec<Child>>> {
        if !self.dirs.contains_key(dir) {
            let id = if dir.is_empty() {
                self.storage.clone()
            } else {
                match self.find(dir)? {
                    Some(c) if c.folder => c.id,
                    _ => return Ok(None),
                }
            };
            let mut list = Vec::new();
            for id in self.ids_in(&id)? {
                match self.info(&id) {
                    Ok(c) => list.push(c),
                    // Borrado entre medias (una descarga que termina, p. ej.): no cuenta.
                    Err(e) if e.kind() != io::ErrorKind::NotConnected => {}
                    Err(e) => return Err(e),
                }
            }
            self.dirs.insert(dir.to_string(), list);
        }
        Ok(self.dirs.get(dir))
    }

    /// El almacenamiento de Android no distingue mayúsculas: si no hay uno igual, vale el que solo
    /// se diferencia en eso (si no, al crearlo diría que ya existe).
    fn find(&mut self, path: &str) -> io::Result<Option<Child>> {
        let (dir, name) = parent_of(path);
        let Some(list) = self.children(dir)? else { return Ok(None) };
        let exact = list.iter().find(|c| c.name == name);
        Ok(exact.or_else(|| list.iter().find(|c| c.name.to_lowercase() == name.to_lowercase())).cloned())
    }

    fn new_values(&self, parent: &str, name: &str, kind: &GUID, format: Option<&GUID>) -> windows::core::Result<IPortableDeviceValues> {
        unsafe {
            let v: IPortableDeviceValues = CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER)?;
            let hname = HSTRING::from(name);
            v.SetStringValue(&WPD_OBJECT_PARENT_ID, &HSTRING::from(parent))?;
            v.SetStringValue(&WPD_OBJECT_NAME, &hname)?;
            v.SetStringValue(&WPD_OBJECT_ORIGINAL_FILE_NAME, &hname)?;
            v.SetGuidValue(&WPD_OBJECT_CONTENT_TYPE, kind)?;
            if let Some(f) = format {
                v.SetGuidValue(&WPD_OBJECT_FORMAT, f)?;
            }
            Ok(v)
        }
    }

    /// Identificador de una carpeta, creando las que falten por el camino.
    fn ensure_dir(&mut self, dir: &str) -> io::Result<String> {
        if dir.is_empty() {
            return Ok(self.storage.clone());
        }
        if let Some(c) = self.find(dir)? {
            if c.folder {
                return Ok(c.id);
            }
            return Err(io::Error::other(tf!("«{}» ya existe y no es una carpeta", dir)));
        }
        let (parent, name) = parent_of(dir);
        let pid = self.ensure_dir(parent)?;
        let id = unsafe {
            let v = self.new_values(&pid, name, &WPD_CONTENT_TYPE_FOLDER, None).map_err(io_err)?;
            let mut id = PWSTR::null();
            self.content.CreateObjectWithPropertiesOnly(&v, &mut id).map_err(io_err)?;
            take_string(id)
        };
        let child = Child { id: id.clone(), name: name.to_string(), folder: true, size: 0, mtime: 0 };
        if let Some(list) = self.dirs.get_mut(parent) {
            list.push(child);
        }
        self.dirs.insert(dir.to_string(), Vec::new());
        Ok(id)
    }

    fn put(&mut self, path: &str, data: &mut dyn Read, size: u64, mtime: u64, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
        let (dir, name) = parent_of(path);
        let pid = self.ensure_dir(dir)?;
        // MTP no sustituye archivos: el que hubiera se borra antes.
        if self.find(path)?.is_some() {
            self.delete(path)?;
        }
        let (kind, format) = format_of(name);
        let id = unsafe {
            let v = self.new_values(&pid, name, &kind, Some(&format)).map_err(io_err)?;
            v.SetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE, size).map_err(io_err)?;
            if mtime > 0 {
                // Que el archivo conserve su fecha también en el móvil.
                let _ = v.SetValue(&WPD_OBJECT_DATE_MODIFIED, &prop(VT_DATE, PROPVARIANT_0_0_0 { date: date_of_unix(mtime) }));
            }
            let mut stream: Option<IStream> = None;
            let mut chunk = 0u32;
            self.content
                .CreateObjectWithPropertiesAndData(&v, &mut stream, &mut chunk, std::ptr::null_mut())
                .map_err(io_err)?;
            let stream = stream.ok_or_else(|| io::Error::other(tr("WPD no ha dado dónde escribir")))?;
            let sent = send(&stream, data, size, chunk, progress);
            if let Err(e) = sent {
                let _ = stream.Revert();
                drop(stream);
                self.dirs.remove(dir);
                // Que no quede medio archivo en el móvil.
                if e.kind() != io::ErrorKind::NotConnected && self.find(path).is_ok_and(|c| c.is_some()) {
                    let _ = self.delete(path);
                }
                return Err(e);
            }
            stream.Commit(STGC_DEFAULT).map_err(io_err)?;
            match stream.cast::<IPortableDeviceDataStream>().and_then(|s| s.GetObjectID()) {
                Ok(p) => take_string(p),
                Err(_) => String::new(),
            }
        };
        if id.is_empty() {
            self.dirs.remove(dir);
        } else if let Some(list) = self.dirs.get_mut(dir) {
            list.push(Child { id, name: name.to_string(), folder: false, size, mtime });
        }
        Ok(())
    }

    fn get(&mut self, path: &str, out: &mut dyn Write, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<bool> {
        let Some(c) = self.find(path)? else { return Ok(false) };
        unsafe {
            let mut stream: Option<IStream> = None;
            let mut chunk = 0u32;
            self.resources
                .GetStream(&HSTRING::from(c.id.as_str()), &WPD_RESOURCE_DEFAULT, STGM_READ.0, &mut chunk, &mut stream)
                .map_err(io_err)?;
            let Some(stream) = stream else { return Ok(false) };
            let mut buf = vec![0u8; (chunk as usize).clamp(64 * 1024, 1024 * 1024)];
            let mut done = 0u64;
            loop {
                let mut n = 0u32;
                stream.Read(buf.as_mut_ptr() as *mut _, buf.len() as u32, Some(&mut n)).ok().map_err(io_err)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n as usize])?;
                done += n as u64;
                if !progress(done) {
                    return Err(cancelled());
                }
            }
        }
        Ok(true)
    }

    fn delete_id(&mut self, path: &str, id: &str) -> io::Result<()> {
        unsafe {
            let list: IPortableDevicePropVariantCollection =
                CoCreateInstance(&PortableDevicePropVariantCollection, None, CLSCTX_INPROC_SERVER).map_err(io_err)?;
            list.Add(&prop_str(id)).map_err(io_err)?;
            self.content
                .Delete(PORTABLE_DEVICE_DELETE_NO_RECURSION.0 as u32, &list, std::ptr::null_mut())
                .map_err(io_err)?;
        }
        let (dir, _) = parent_of(path);
        if let Some(l) = self.dirs.get_mut(dir) {
            l.retain(|c| c.id != id);
        }
        self.dirs.remove(path);
        Ok(())
    }
}

unsafe fn send(stream: &IStream, data: &mut dyn Read, size: u64, chunk: u32, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
    let mut buf = vec![0u8; (chunk as usize).clamp(64 * 1024, 1024 * 1024)];
    let mut done = 0u64;
    loop {
        let n = data.read(&mut buf)?;
        if n == 0 {
            break;
        }
        let mut at = 0;
        while at < n {
            let mut w = 0u32;
            unsafe { stream.Write(buf[at..n].as_ptr() as *const _, (n - at) as u32, Some(&mut w)) }.ok().map_err(io_err)?;
            if w == 0 {
                return Err(io::Error::new(io::ErrorKind::WriteZero, tr("el móvil no acepta más datos")));
            }
            at += w as usize;
        }
        done += n as u64;
        if !progress(done) {
            return Err(cancelled());
        }
    }
    if done != size {
        return Err(io::Error::other(tr("el archivo ha cambiado mientras se copiaba")));
    }
    Ok(())
}

impl Device for WpdDevice {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn list(&mut self, dir: &str) -> io::Result<Option<Vec<DevFile>>> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_string()];
        let mut first = true;
        while let Some(d) = stack.pop() {
            // Siempre del móvil, no de lo recordado: al terminar se vuelve a mirar cómo ha quedado.
            self.dirs.remove(&d);
            let Some(list) = self.children(&d)? else {
                if first {
                    return Ok(None);
                }
                continue;
            };
            first = false;
            for c in list {
                let path = format!("{d}/{}", c.name);
                if c.folder {
                    stack.push(path);
                } else {
                    out.push(DevFile { path, size: c.size, mtime: c.mtime });
                }
            }
        }
        Ok(Some(out))
    }

    fn read(&mut self, path: &str) -> io::Result<Option<Vec<u8>>> {
        let mut out = Vec::new();
        Ok(self.get(path, &mut out, &mut |_| true)?.then_some(out))
    }

    fn write(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        let mut r = data;
        self.put(path, &mut r, data.len() as u64, crate::library::now_ms() / 1000, &mut |_| true)
    }

    fn upload(&mut self, local: &Path, path: &str, size: u64, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
        let mut f = File::open(local)?;
        self.put(path, &mut f, size, crate::library::file_mtime(local), progress)
    }

    fn download(&mut self, path: &str, local: &Path, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
        let mut f = File::create(local)?;
        if !self.get(path, &mut f, progress)? {
            return Err(io::Error::new(io::ErrorKind::NotFound, tr("ya no está en el móvil")));
        }
        f.sync_all()
    }

    fn delete(&mut self, path: &str) -> io::Result<()> {
        match self.find(path)? {
            Some(c) => self.delete_id(path, &c.id),
            None => Ok(()),
        }
    }

    fn remove_if_empty(&mut self, dir: &str) -> io::Result<bool> {
        self.dirs.remove(dir);
        match self.children(dir)? {
            Some(l) if l.is_empty() => {}
            _ => return Ok(false),
        }
        let Some(c) = self.find(dir)? else { return Ok(false) };
        self.delete_id(dir, &c.id)?;
        Ok(true)
    }

    fn free_space(&mut self) -> Option<u64> {
        unsafe {
            let v = self.props.GetValues(&HSTRING::from(self.storage.as_str()), None).ok()?;
            v.GetUnsignedLargeIntegerValue(&WPD_STORAGE_FREE_SPACE_IN_BYTES).ok()
        }
    }

    fn alive(&mut self) -> bool {
        self.info(&self.storage.clone()).is_ok()
    }
}

impl Drop for WpdDevice {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.Close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_round_trip() {
        for t in [1_000_000_000u64, 1_720_000_000, 1_797_811_200] {
            assert_eq!(unix_of_date(date_of_unix(t)), t);
        }
    }

    /// Con un móvil de verdad conectado: `cargo test real_phone -- --ignored --nocapture --test-threads 1`.
    /// Solo escribe en `Music/Kachiri-prueba`, y lo borra al terminar.
    #[test]
    #[ignore]
    fn real_phone() {
        let mut d = open(&list()[0].id).unwrap_or_else(|e| panic!("{e:?}"));
        crate::phone::testing::exercise(&mut d);
    }

    /// Lo mismo, pero con el protocolo que usa Kachiri en Linux (`mtp`): Windows solo hace de cable.
    #[test]
    #[ignore]
    fn real_phone_own_protocol() {
        let d = open(&list()[0].id).unwrap_or_else(|e| panic!("{e:?}"));
        let mut d = crate::mtp::MtpDevice::new(Raw(d.device.clone(), d), "crudo".into()).unwrap_or_else(|e| panic!("{e:?}"));
        crate::phone::testing::exercise(&mut d);
    }

    /// Órdenes MTP tal cual, a través de Windows.
    struct Raw(IPortableDevice, #[allow(dead_code)] WpdDevice);

    impl Raw {
        unsafe fn send(&self, cmd: &PROPERTYKEY, fill: impl FnOnce(&IPortableDeviceValues) -> windows::core::Result<()>) -> io::Result<IPortableDeviceValues> {
            unsafe {
                let v: IPortableDeviceValues = CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER).map_err(io_err)?;
                v.SetGuidValue(&WPD_PROPERTY_COMMON_COMMAND_CATEGORY, &cmd.fmtid).map_err(io_err)?;
                v.SetUnsignedIntegerValue(&WPD_PROPERTY_COMMON_COMMAND_ID, cmd.pid).map_err(io_err)?;
                fill(&v).map_err(io_err)?;
                let r = self.0.SendCommand(0, &v).map_err(io_err)?;
                r.GetErrorValue(&WPD_PROPERTY_COMMON_HRESULT).map_err(io_err)?.ok().map_err(io_err)?;
                Ok(r)
            }
        }
    }

    impl crate::mtp::Link for Raw {
        fn transact(&mut self, op: u16, params: &[u32], data: crate::mtp::Data) -> io::Result<crate::mtp::Reply> {
            use crate::mtp::{Data, Reply};
            use windows::Win32::System::Variant::VT_UI4;
            unsafe {
                let list: IPortableDevicePropVariantCollection =
                    CoCreateInstance(&PortableDevicePropVariantCollection, None, CLSCTX_INPROC_SERVER).map_err(io_err)?;
                for p in params {
                    list.Add(&prop(VT_UI4, PROPVARIANT_0_0_0 { ulVal: *p })).map_err(io_err)?;
                }
                let start = |v: &IPortableDeviceValues| {
                    v.SetUnsignedIntegerValue(&WPD_PROPERTY_MTP_EXT_OPERATION_CODE, op as u32)?;
                    v.SetIPortableDevicePropVariantCollectionValue(&WPD_PROPERTY_MTP_EXT_OPERATION_PARAMS, &list)
                };
                let done = match data {
                    Data::None => self.send(&WPD_COMMAND_MTP_EXT_EXECUTE_COMMAND_WITHOUT_DATA_PHASE, start)?,
                    Data::Out { size, from, progress } => {
                        let r = self.send(&WPD_COMMAND_MTP_EXT_EXECUTE_COMMAND_WITH_DATA_TO_WRITE, |v| {
                            start(v)?;
                            v.SetUnsignedLargeIntegerValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_TOTAL_DATA_SIZE, size)
                        })?;
                        let ctx = r.GetStringValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT).map(|s| take_string(s)).map_err(io_err)?;
                        let mut sent = 0;
                        let mut buf = vec![0u8; 256 * 1024];
                        while sent < size {
                            let n = from.read(&mut buf)?;
                            assert!(n > 0, "faltan datos");
                            self.send(&WPD_COMMAND_MTP_EXT_WRITE_DATA, |v| {
                                v.SetStringValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT, &HSTRING::from(&ctx))?;
                                v.SetUnsignedIntegerValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_NUM_BYTES_TO_WRITE, n as u32)?;
                                v.SetBufferValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_DATA, &buf[..n])
                            })?;
                            sent += n as u64;
                            progress(sent);
                        }
                        self.send(&WPD_COMMAND_MTP_EXT_END_DATA_TRANSFER, |v| v.SetStringValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT, &HSTRING::from(&ctx)))?
                    }
                    Data::In { to, progress } => {
                        let r = self.send(&WPD_COMMAND_MTP_EXT_EXECUTE_COMMAND_WITH_DATA_TO_READ, start)?;
                        let ctx = r.GetStringValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT).map(|s| take_string(s)).map_err(io_err)?;
                        let size = r.GetUnsignedLargeIntegerValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_TOTAL_DATA_SIZE).unwrap_or(0);
                        let mut got = 0;
                        while got < size {
                            let n = (size - got).min(256 * 1024) as u32;
                            let r = self.send(&WPD_COMMAND_MTP_EXT_READ_DATA, |v| {
                                v.SetStringValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT, &HSTRING::from(&ctx))?;
                                v.SetBufferValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_DATA, &vec![0u8; n as usize])?;
                                v.SetUnsignedIntegerValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_NUM_BYTES_TO_READ, n)
                            })?;
                            let (mut p, mut len) = (std::ptr::null_mut(), 0);
                            r.GetBufferValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_DATA, &mut p, &mut len).map_err(io_err)?;
                            assert!(len > 0, "faltan datos");
                            to.write_all(std::slice::from_raw_parts(p, len as usize))?;
                            CoTaskMemFree(Some(p as *const _));
                            got += len as u64;
                            progress(got);
                        }
                        self.send(&WPD_COMMAND_MTP_EXT_END_DATA_TRANSFER, |v| v.SetStringValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT, &HSTRING::from(&ctx)))?
                    }
                };
                let code = done.GetUnsignedIntegerValue(&WPD_PROPERTY_MTP_EXT_RESPONSE_CODE).map_err(io_err)? as u16;
                let mut params = Vec::new();
                if let Ok(l) = done.GetIPortableDevicePropVariantCollectionValue(&WPD_PROPERTY_MTP_EXT_RESPONSE_PARAMS) {
                    let mut n = 0;
                    l.GetCount(&mut n).map_err(io_err)?;
                    for i in 0..n {
                        let mut v = PROPVARIANT::default();
                        l.GetAt(i, &mut v).map_err(io_err)?;
                        params.push(v.Anonymous.Anonymous.Anonymous.ulVal);
                    }
                }
                Ok(Reply { code, params })
            }
        }
    }
}
