//! Test-only ABI 5 modules. Hosts load ordinary, import-free Wasm and exercise
//! the same JSON, validation and explicit state paths as an external guest.
#![forbid(unsafe_code)]

mod devices;
mod guest;

pub use devices::{keyboard, registers, text_io};
use slew_plugin_api::{
    Manifest, Response, catalog_meta::CatalogMeta, interaction::Interaction,
    presentation::Presentation, raster,
};

/// By default all tools are stateless with zero drives. A module can attach a
/// small state machine to its first tool and supply optional ABI extensions.
pub struct Fixture {
    pub manifest: Manifest,
    pub interaction: Interaction,
    pub presentation: Presentation,
    pub catalog: CatalogMeta,
    pub image: Option<raster::Image>,
    pub behavior: Behavior,
}

#[derive(Default)]
pub enum Behavior {
    #[default]
    Passive,
    Constant {
        value: u32,
        // Allows negative tests to deliberately return a malformed contract.
        contract: Option<Response>,
    },
    Keyboard,
    Registers,
    Text,
}

impl Fixture {
    pub fn new(manifest: Manifest) -> Self {
        Self {
            manifest,
            interaction: Interaction::default(),
            presentation: Presentation::default(),
            catalog: CatalogMeta::default(),
            image: None,
            behavior: Behavior::Passive,
        }
    }

    pub fn wasm(&self) -> Vec<u8> {
        guest::compile(self)
    }
}

/// Owned temporary directory for tests that exercise real file resolution.
/// Keep the guard alive until all clients have finished using the paths.
pub struct ModuleDir(std::path::PathBuf);

impl ModuleDir {
    pub fn create() -> Self {
        let root =
            std::env::temp_dir().join(format!("slew-modules-{:016x}", getrandom::u64().unwrap()));
        std::fs::create_dir(&root).unwrap();
        Self(root.canonicalize().unwrap())
    }

    pub fn path(&self, name: &str) -> std::path::PathBuf {
        self.0.join(name)
    }

    pub fn write(&self, name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let path = self.path(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for ModuleDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
