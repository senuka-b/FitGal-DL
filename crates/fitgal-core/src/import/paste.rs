//! Decrypting a FitGirl paste and picking the links out of it.
//!
//! The paste site is PrivateBin, format version 2: the browser holds the key
//! (the part of the URL after `#`), so the server only ever stores ciphertext.
//! Everything here is pure: JSON in, text out, no network.

use aes_gcm::aead::consts::U16;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::aes::Aes256;
use aes_gcm::{AesGcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use miniz_oxide::inflate::DecompressError;
use miniz_oxide::inflate::TINFLStatus;
use serde_json::Value;
use url::Url;

use super::ImportError;
use crate::links::strip_bullet;
use crate::trust::LINK_HOSTS;

/// Largest decrypted paste text we accept, in bytes.
const MAX_PLAINTEXT_BYTES: usize = 4 * 1024 * 1024;

/// Highest PBKDF2 iteration count we accept. The real pastes use 100,000; a
/// hostile page could ask for billions and make the app spin.
const MAX_ITERATIONS: u64 = 1_000_000;

/// AES-256-GCM with the 16-byte IV PrivateBin uses (the usual one is 12).
type PasteCipher = AesGcm<Aes256, U16>;

/// What the paste's `adata` header says about how it was encrypted.
struct PasteParams {
    iv: Vec<u8>,
    salt: Vec<u8>,
    iterations: u32,
    compressed: bool,
}

/// PBKDF2-HMAC-SHA256: the paste key and salt give the 32-byte AES key.
fn derive_key(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut key: [u8; 32] = [0; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password, salt, iterations, &mut key);
    key
}

/// Checks every field of the paste's header, so nothing expensive runs for a
/// format we do not read. The error names the first field that is not accepted.
fn read_params(json: &Value) -> Result<PasteParams, ImportError> {
    if json["v"].as_u64() != Some(2) {
        return Err(ImportError::UnsupportedPaste("v"));
    }
    let header: &Vec<Value> = match json["adata"][0].as_array() {
        Some(items) if items.len() >= 8 => items,
        _ => return Err(ImportError::UnsupportedPaste("adata")),
    };

    let iterations: u64 = header[2].as_u64().unwrap_or(0);
    if !(1..=MAX_ITERATIONS).contains(&iterations) {
        return Err(ImportError::UnsupportedPaste("iterations"));
    }
    if header[3].as_u64() != Some(256) {
        return Err(ImportError::UnsupportedPaste("key size"));
    }
    if header[4].as_u64() != Some(128) {
        return Err(ImportError::UnsupportedPaste("tag size"));
    }
    if header[5].as_str() != Some("aes") {
        return Err(ImportError::UnsupportedPaste("cipher"));
    }
    if header[6].as_str() != Some("gcm") {
        return Err(ImportError::UnsupportedPaste("mode"));
    }
    let compressed: bool = match header[7].as_str() {
        Some("zlib") => true,
        Some("none") => false,
        _ => return Err(ImportError::UnsupportedPaste("compression")),
    };

    let iv: Vec<u8> = decode_base64(&header[0])?;
    if iv.len() != 16 {
        return Err(ImportError::UnsupportedPaste("iv"));
    }
    Ok(PasteParams {
        iv,
        salt: decode_base64(&header[1])?,
        iterations: iterations as u32,
        compressed,
    })
}

/// Decodes a base64 JSON string; anything else is damaged data.
fn decode_base64(value: &Value) -> Result<Vec<u8>, ImportError> {
    let text: &str = value.as_str().ok_or(ImportError::DecryptFailed)?;
    STANDARD
        .decode(text)
        .map_err(|_| ImportError::DecryptFailed)
}

/// Decrypts a paste's JSON (as the paste site sent it) with the base58 key
/// from the URL fragment, and returns the paste's markdown text.
///
/// The key is the password for PBKDF2; the cipher is AES-256-GCM with the
/// compact JSON of `adata` as additional data; the plaintext is raw deflate
/// (or plain) JSON of the form `{"paste": "<markdown>"}`.
pub fn decrypt_paste(json: &Value, key_b58: &str) -> Result<String, ImportError> {
    let params: PasteParams = read_params(json)?;
    let key: Vec<u8> = bs58::decode(key_b58)
        .into_vec()
        .map_err(|_| ImportError::DecryptFailed)?;
    let ciphertext: Vec<u8> = decode_base64(&json["ct"])?;

    let derived: [u8; 32] = derive_key(&key, &params.salt, params.iterations);
    let cipher: PasteCipher = PasteCipher::new(&derived.into());
    let nonce: Nonce<U16> =
        Nonce::<U16>::try_from(params.iv.as_slice()).map_err(|_| ImportError::DecryptFailed)?;
    let aad: String =
        serde_json::to_string(&json["adata"]).map_err(|_| ImportError::DecryptFailed)?;
    let body: Vec<u8> = cipher
        .decrypt(
            &nonce,
            Payload {
                msg: &ciphertext,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| ImportError::DecryptFailed)?;

    let plain: Vec<u8> = if params.compressed {
        inflate(&body)?
    } else if body.len() > MAX_PLAINTEXT_BYTES {
        return Err(ImportError::TooLarge);
    } else {
        body
    };
    paste_text(&plain)
}

/// Raw-deflate decompression, stopping at the plaintext size cap.
fn inflate(data: &[u8]) -> Result<Vec<u8>, ImportError> {
    miniz_oxide::inflate::decompress_to_vec_with_limit(data, MAX_PLAINTEXT_BYTES).map_err(
        |error: DecompressError| match error.status {
            TINFLStatus::HasMoreOutput => ImportError::TooLarge,
            _ => ImportError::DecryptFailed,
        },
    )
}

/// Reads the `paste` string out of the decrypted JSON.
fn paste_text(plain: &[u8]) -> Result<String, ImportError> {
    let value: Value = serde_json::from_slice(plain).map_err(|_| ImportError::DecryptFailed)?;
    match value["paste"].as_str() {
        Some(text) => Ok(text.to_string()),
        None => Err(ImportError::DecryptFailed),
    }
}

/// Every `fuckingfast.co` link in the paste text, in order.
///
/// A line is a link when, after one leading `- ` bullet is removed, it is an
/// `https` URL whose host is in [`crate::trust::LINK_HOSTS`]. Headings and
/// links to other hosts are skipped.
pub fn paste_links(markdown: &str) -> Vec<String> {
    markdown
        .lines()
        .map(|line: &str| strip_bullet(line.trim()))
        .filter(|text: &&str| is_link_host_url(text))
        .map(str::to_string)
        .collect()
}

/// True for an `https` URL whose host is one of the link hosts.
fn is_link_host_url(text: &str) -> bool {
    match Url::parse(text) {
        Ok(url) => url.scheme() == "https" && LINK_HOSTS.contains(&url.host_str().unwrap_or("")),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use aes_gcm::aead::consts::U16;
    use aes_gcm::aead::{Aead, KeyInit, Payload};
    use aes_gcm::aes::Aes256;
    use aes_gcm::{AesGcm, Nonce};
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde_json::{Value, json};

    use super::*;

    const FIXTURE_JSON: &str = include_str!("../../tests/fixtures/paste-tlou.json");
    const FIXTURE_KEY: &str = include_str!("../../tests/fixtures/paste-tlou.key");

    fn fixture() -> Value {
        serde_json::from_str(FIXTURE_JSON).expect("fixture is JSON")
    }

    /// Builds a paste the way the paste site does, with low iterations to stay fast.
    fn build_paste(plain: &[u8], compression: &str, iterations: u32) -> (Value, String) {
        let key_bytes: [u8; 32] = [7; 32];
        let key_b58: String = bs58::encode(key_bytes).into_string();
        let iv: [u8; 16] = [3; 16];
        let salt: [u8; 8] = [5; 8];
        let adata: Value = json!([
            [
                STANDARD.encode(iv),
                STANDARD.encode(salt),
                iterations,
                256,
                128,
                "aes",
                "gcm",
                compression
            ],
            "markdown",
            0,
            0
        ]);

        let body: Vec<u8> = if compression == "zlib" {
            miniz_oxide::deflate::compress_to_vec(plain, 6)
        } else {
            plain.to_vec()
        };
        let derived = derive_key(&key_bytes, &salt, iterations);
        let cipher: AesGcm<Aes256, U16> = AesGcm::new(&derived.into());
        let nonce: Nonce<U16> = Nonce::<U16>::try_from(&iv[..]).expect("16 bytes");
        let aad: String = serde_json::to_string(&adata).expect("adata serializes");
        let ct: Vec<u8> = cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: &body,
                    aad: aad.as_bytes(),
                },
            )
            .expect("encrypts");
        let paste: Value = json!({ "v": 2, "adata": adata, "ct": STANDARD.encode(ct) });
        (paste, key_b58)
    }

    #[test]
    fn decrypts_the_real_paste() {
        let text: String = decrypt_paste(&fixture(), FIXTURE_KEY.trim()).expect("decrypts");
        assert!(text.starts_with("##Download links"), "got: {}", &text[..40]);
        let links: Vec<String> = paste_links(&text);
        assert_eq!(links.len(), 112);
        assert_eq!(
            links[0],
            "https://fuckingfast.co/rqcl3yvdcq3j#setup-FIXED.exe"
        );
    }

    #[test]
    fn wrong_key_fails_to_decrypt() {
        let wrong: String = bs58::encode([9u8; 32]).into_string();
        assert_eq!(
            decrypt_paste(&fixture(), &wrong),
            Err(ImportError::DecryptFailed)
        );
        assert_eq!(
            decrypt_paste(&fixture(), "not*base58"),
            Err(ImportError::DecryptFailed)
        );
    }

    #[test]
    fn unsupported_fields_are_named() {
        let mut cases: Vec<(&str, Value)> = Vec::new();
        let mut v = fixture();
        v["v"] = json!(1);
        cases.push(("v", v));
        for (index, bad, name) in [
            (5, json!("des"), "cipher"),
            (6, json!("ccm"), "mode"),
            (3, json!(128), "key size"),
            (4, json!(64), "tag size"),
            (7, json!("gzip"), "compression"),
        ] {
            let mut paste = fixture();
            paste["adata"][0][index] = bad;
            cases.push((name, paste));
        }

        let mut seen: Vec<&str> = Vec::new();
        for (name, paste) in cases {
            let result = decrypt_paste(&paste, FIXTURE_KEY.trim());
            assert_eq!(result, Err(ImportError::UnsupportedPaste(name)));
            assert!(!seen.contains(&name), "field names must be distinct");
            seen.push(name);
        }
    }

    #[test]
    fn absurd_iteration_count_is_refused_before_deriving() {
        let mut paste = fixture();
        paste["adata"][0][2] = json!(10_000_000);
        let started = Instant::now();
        let result = decrypt_paste(&paste, FIXTURE_KEY.trim());
        assert_eq!(result, Err(ImportError::UnsupportedPaste("iterations")));
        assert!(started.elapsed() < Duration::from_millis(100));

        paste["adata"][0][2] = json!(0);
        assert_eq!(
            decrypt_paste(&paste, FIXTURE_KEY.trim()),
            Err(ImportError::UnsupportedPaste("iterations"))
        );
    }

    #[test]
    fn oversized_plaintext_is_refused() {
        let big: String = format!("{{\"paste\":\"{}\"}}", "a".repeat(MAX_PLAINTEXT_BYTES + 1));
        let (paste, key) = build_paste(big.as_bytes(), "zlib", 1);
        assert_eq!(decrypt_paste(&paste, &key), Err(ImportError::TooLarge));
    }

    #[test]
    fn a_paste_built_here_round_trips_with_and_without_compression() {
        let plain: &[u8] = br#"{"paste":"- https://fuckingfast.co/abc#a.rar"}"#;
        for compression in ["zlib", "none"] {
            let (paste, key) = build_paste(plain, compression, 1);
            assert_eq!(
                decrypt_paste(&paste, &key).as_deref(),
                Ok("- https://fuckingfast.co/abc#a.rar")
            );
        }
    }

    #[test]
    fn paste_links_reads_bullets_and_sections() {
        let text = "##Only updated files\n\
            - https://fuckingfast.co/aaa#one.rar\n\
            \n\
            ##Download links\n\
            - https://fuckingfast.co/bbb#two.rar\n\
            - https://datanodes.to/ccc/three.rar\n\
            https://fuckingfast.co/ddd#four.rar\n\
            plain words\n";
        assert_eq!(
            paste_links(text),
            vec![
                "https://fuckingfast.co/aaa#one.rar",
                "https://fuckingfast.co/bbb#two.rar",
                "https://fuckingfast.co/ddd#four.rar",
            ]
        );
    }
}
