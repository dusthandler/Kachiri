//! Despertar la interfaz desde otros hilos.
//!
//! El audio y el aviso de "otro Kachiri te pasa un archivo" arrancan antes de que exista la
//! ventana (para que un audio abierto con doble clic empiece a sonar cuanto antes). Hasta que la
//! ventana se conecta, despertar no hace nada: al crearse, la interfaz ya mira lo que haya pendiente.

use std::sync::{Arc, OnceLock};

use eframe::egui;

#[derive(Clone, Default)]
pub struct Waker(Arc<OnceLock<egui::Context>>);

impl Waker {
    /// La ventana ya existe: a partir de ahora `wake` la hace repintar.
    pub fn connect(&self, ctx: egui::Context) {
        let _ = self.0.set(ctx);
    }

    pub fn wake(&self) {
        if let Some(ctx) = self.0.get() {
            ctx.request_repaint();
        }
    }
}
