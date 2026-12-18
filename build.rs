fn main() {
    // Icono y datos del .exe en Windows (Explorador, barra de tareas, OBS).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/kachiri.ico");
        res.set("ProductName", "Kachiri");
        res.set("FileDescription", "Kachiri");
        res.set("CompanyName", "DustHandler");
        res.set("LegalCopyright", "© 2026 DustHandler. MIT License.");
        res.set("OriginalFilename", "kachiri.exe");
        res.set("InternalName", "kachiri");
        if let Err(e) = res.compile() {
            println!("cargo:warning=No se pudo incrustar el icono: {e}");
        }
    }
    // Linux: el programa se enlaza contra las bibliotecas de sonido de la máquina donde se compila
    // pero se ejecuta con las de cada sistema. Al compilar para un glibc más antiguo (para que
    // valga en más distribuciones) hay que decirle al enlazador que no compruebe esas bibliotecas
    // contra el glibc antiguo: cada sistema traerá las suyas, hechas para su propio glibc.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-arg=-Wl,--allow-shlib-undefined");
    }
}
