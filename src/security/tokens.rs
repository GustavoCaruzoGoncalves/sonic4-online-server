//! Random tokens. The database keeps only their SHA-256, so a leaked dump opens no session.

use base64::prelude::{Engine, BASE64_URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub fn sha256(bytes: &[u8]) -> Vec<u8> {
    Sha256::digest(bytes).to_vec()
}

/// 256 random bits and their hash.
pub fn new_token() -> (String, Vec<u8>) {
    let token = BASE64_URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
    let hash = sha256(token.as_bytes());
    (token, hash)
}

/// A code to type by hand: 8 characters without look-alikes (40 bits, five attempts).
pub fn new_code(user: Uuid) -> (String, Vec<u8>) {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let code: String = rand::random::<[u8; 8]>()
        .iter()
        .map(|b| ALPHABET[(b & 31) as usize] as char)
        .collect();
    let hash = code_hash(user, &code);
    (code, hash)
}

pub fn code_hash(user: Uuid, code: &str) -> Vec<u8> {
    let normalized: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    sha256(format!("{user}:{normalized}").as_bytes())
}
