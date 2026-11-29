#[path="../../../src/update_package.rs"]
mod update_package;
#[path="../../../src/update_install.rs"]
mod update_install;

#[path="../../../src/settings.rs"]
mod settings;
#[path="../../../src/streaming/input.rs"]
pub mod input;
mod streaming {
    pub use crate::input;
    pub mod policy {
        pub const UNIVERSAL_LATENCY_MODE: u8 = 0;
    }
}
