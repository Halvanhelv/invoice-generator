//! Invoice Generator core: everything except the user interface.

pub mod backup;
pub mod dates;
pub mod email;
pub mod export;
pub mod import;
pub mod model;
pub mod money;
pub mod pdf;
pub mod secrets;
pub mod service;
pub mod smtp;
pub mod store;
pub mod templates;
pub mod validation;

pub fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}
