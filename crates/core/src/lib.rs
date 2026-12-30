#[cfg(not(windows))]
compile_error!("Packet Link runs on Windows only");

pub mod app;
pub mod crypto;
pub mod lan;
pub mod names;
pub mod server;
pub mod settings;
pub mod store;
pub mod tls;
mod win;
pub use win::{WinNet, downloads_dir};
