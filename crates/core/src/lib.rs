pub mod cipher;
pub mod config;
pub mod core;
pub mod data_structures;
pub mod encode;
pub mod error;
pub mod nickname;
pub mod png;
pub mod safe_note;
pub mod state;
pub mod sync;

pub use core::AppCore;
pub use data_structures::{ChatMessage, FileMode};
pub use error::Error;

#[cfg(test)]
mod chat_mode_tests;
