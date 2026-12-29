//! Encrypts what would let someone else in: saved login cookies and the webhook
//! URL. The key is made and kept by the app (`Vault.kt`): Android's key store
//! holds it for this phone, and a master password can hold it, too. Here it is
//! only in memory. Without a key (desktop, or a phone whose key store does not
//! work) things are saved as they are.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;

/// How everything encrypted begins.
const MARK: &str = "sealed:1:";

pub type Key = [u8; 32];

static KEY: Mutex<Option<Key>> = Mutex::new(None);
/// Set while an older Monke is being installed: that one can't read anything encrypted.
static PLAIN: AtomicBool = AtomicBool::new(false);
/// Goes up with every new key, so whoever read something without it reads again.
static ROUND: AtomicU32 = AtomicU32::new(0);

pub fn round() -> u32 {
    ROUND.load(Ordering::SeqCst)
}

pub fn set_key(key: Option<Key>) {
    // Counted before anyone can read with the new key.
    let mut now = KEY.lock().unwrap_or_else(|e| e.into_inner());
    ROUND.fetch_add(1, Ordering::SeqCst);
    *now = key;
}

fn key() -> Option<Key> {
    *KEY.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn set_plain(on: bool) {
    PLAIN.store(on, Ordering::SeqCst);
}

pub fn is_sealed(text: &str) -> bool {
    text.starts_with(MARK)
}

/// `what` is part of the check: one thing can't be put in the place of another.
fn seal_with(key: &Key, what: &str, text: &str) -> Option<String> {
    let mut nonce = [0u8; NONCE_LEN];
    aws_lc_rs::rand::fill(&mut nonce).ok()?;
    let cipher = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).ok()?);
    let mut data = text.as_bytes().to_vec();
    cipher.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(what), &mut data).ok()?;
    let mut all = nonce.to_vec();
    all.append(&mut data);
    Some(format!("{MARK}{}", B64.encode(all)))
}

fn open_with(key: &Key, what: &str, sealed: &str) -> Option<String> {
    let mut all = B64.decode(sealed.strip_prefix(MARK)?.trim()).ok()?;
    if all.len() < NONCE_LEN {
        return None;
    }
    let mut data = all.split_off(NONCE_LEN);
    let nonce = Nonce::try_assume_unique_for_key(&all).ok()?;
    let cipher = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).ok()?);
    let plain = cipher.open_in_place(nonce, Aad::from(what), &mut data).ok()?;
    String::from_utf8(plain.to_vec()).ok()
}

/// Encrypted if there is a key. An error rather than readable text if that fails.
pub fn seal(what: &str, text: &str) -> Result<String, String> {
    match key().filter(|_| !PLAIN.load(Ordering::SeqCst)) {
        Some(k) => seal_with(&k, what, text).ok_or_else(|| "could not encrypt".into()),
        None => Ok(text.to_string()),
    }
}

/// The text, also one that was never encrypted. `None`: the key is missing or another.
pub fn open(what: &str, text: &str) -> Option<String> {
    if !is_sealed(text) {
        return Some(text.to_string());
    }
    open_with(&key()?, what, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_key_and_purpose_open_it() {
        let (a, b) = ([7u8; 32], [8u8; 32]);
        let sealed = seal_with(&a, "webhook", "https://example.invalid/ü").unwrap();
        assert!(is_sealed(&sealed) && !sealed.contains("example"));
        assert_eq!(open_with(&a, "webhook", &sealed).as_deref(), Some("https://example.invalid/ü"));
        assert_eq!(open_with(&b, "webhook", &sealed), None);
        assert_eq!(open_with(&a, "accounts", &sealed), None);
        let mut bad = sealed.clone().into_bytes();
        let at = bad.len() - 6;
        bad[at] = if bad[at] == b'A' { b'B' } else { b'A' };
        assert_eq!(open_with(&a, "webhook", &String::from_utf8(bad).unwrap()), None);
        for cut in [MARK, "sealed:1:AAAA", "sealed:1:!!"] {
            assert_eq!(open_with(&a, "webhook", cut), None);
        }
        assert_ne!(sealed, seal_with(&a, "webhook", "https://example.invalid/ü").unwrap(), "never the same twice");
    }
}
