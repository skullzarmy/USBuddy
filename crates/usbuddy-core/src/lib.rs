pub mod atomic;
pub mod bridge;
pub mod catalog;
pub mod diag;
pub mod download;
pub mod eject;
pub mod engine;
pub mod error;
pub mod gguf;
pub mod hash;
pub mod layout;
pub mod license;
pub mod platform;
pub mod prompts;
pub mod ram;
pub mod release;
pub mod session_docs;
pub mod vault;
pub mod voice;
pub mod zim;

pub use error::{Result, UsbBuddyError};

pub fn compiled_version() -> &'static str {
    option_env!("USBUDDY_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
}
