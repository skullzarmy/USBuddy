//! Passphrase-encrypted on-drive vault for sensitive user state.
//!
//! Security design:
//! - KDF: Argon2id (v0x13) with OWASP-recommended parameters (64 MiB memory,
//!   3 iterations, 1 lane, 32-byte key, 16-byte OS CSPRNG salt).
//! - AEAD: XChaCha20-Poly1305 with a fresh 24-byte OS CSPRNG nonce per write.
//! - Domain separation: every encryption binds an authenticated associated data
//!   (AAD) tag (e.g. `"chat:<uuid>"`, `"secret:bridge-token"`, `"vault:canary"`)
//!   so ciphertexts cannot be swapped across files or purposes.
//! - Memory hygiene: key material is held in `Zeroizing<[u8; 32]>` and wiped
//!   on drop, lock, idle-unload, or shutdown.
//! - Resilience: all metadata and sealed files are written atomically via
//!   `crate::atomic` so a mid-write USB yank never corrupts the vault.
//!
//! Plaintext auditability invariant: `license-prefs.toml`,
//! `runtime-prefs.toml`, `bridge-token`, and `hf-token` stay plaintext at
//! `.usbuddy/` (per `docs/EDITOR-INTEGRATION.md` and `docs/ARCHITECTURE.md`)
//! so configured editors keep working across sessions. The vault protects
//! saved conversation history under `.usbuddy/chats/`.

use std::{fmt, fs, path::Path};

use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    atomic::atomic_write_json,
    error::{Result, UsbBuddyError},
};

pub const VAULT_SCHEMA_V1: &str = "usbuddy.vault/v1";
pub const SEALED_SCHEMA_V1: &str = "usbuddy.sealed/v1";

const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;
const KEY_LEN: usize = 32;

const CANARY_AAD: &[u8] = b"usbuddy:vault:canary:v1";
const CANARY_PLAINTEXT: &[u8] = b"usbuddy-vault-ok-v1";

/// OWASP-aligned Argon2id defaults (64 MiB, 3 passes, 1 lane).
pub const DEFAULT_ARGON2_MEM_KIB: u32 = 65_536;
pub const DEFAULT_ARGON2_TIME: u32 = 3;
pub const DEFAULT_ARGON2_PARALLELISM: u32 = 1;

/// Minimum passphrase length enforced on vault creation.
pub const MIN_PASSPHRASE_LEN: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KdfParams {
    pub algorithm: String,
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl Default for KdfParams {
    fn default() -> Self {
        Self {
            algorithm: "argon2id".into(),
            m_cost_kib: DEFAULT_ARGON2_MEM_KIB,
            t_cost: DEFAULT_ARGON2_TIME,
            p_cost: DEFAULT_ARGON2_PARALLELISM,
        }
    }
}

/// On-drive vault descriptor stored at `.usbuddy/vault.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultMetadata {
    pub schema: String,
    pub kdf: KdfParams,
    pub salt_b64: String,
    pub canary: SealedEnvelope,
}

/// Self-describing authenticated ciphertext envelope stored on the drive.
/// Preserves existing `.json` filenames (e.g., `.usbuddy/chats/{uuid}.json`)
/// so plaintext and sealed files are unambiguously distinguishable.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SealedEnvelope {
    pub schema: String,
    pub nonce_b64: String,
    pub ciphertext_b64: String,
}

/// In-RAM derived vault key. Automatically zeroed when dropped.
#[derive(Clone)]
pub struct VaultKey {
    bytes: Zeroizing<[u8; KEY_LEN]>,
}

impl fmt::Debug for VaultKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("VaultKey([REDACTED])")
    }
}

impl VaultKey {
    /// Derives a 256-bit key from `passphrase` and `salt` using Argon2id.
    pub fn derive(passphrase: &str, salt: &[u8], kdf: &KdfParams) -> Result<Self> {
        if kdf.algorithm != "argon2id" {
            return Err(UsbBuddyError::InvalidState(format!(
                "unsupported vault KDF '{}'",
                kdf.algorithm
            )));
        }
        let params = Params::new(kdf.m_cost_kib, kdf.t_cost, kdf.p_cost, Some(KEY_LEN))
            .map_err(|e| UsbBuddyError::InvalidState(format!("invalid Argon2id params: {e}")))?;
        let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
        let mut key = Zeroizing::new([0u8; KEY_LEN]);
        argon2
            .hash_password_into(passphrase.as_bytes(), salt, &mut *key)
            .map_err(|e| UsbBuddyError::InvalidState(format!("Argon2id derivation failed: {e}")))?;
        Ok(Self { bytes: key })
    }

    /// Encrypts `plaintext` with a fresh 24-byte OS CSPRNG nonce and binds `aad`.
    pub fn seal(&self, plaintext: &[u8], aad: &[u8]) -> Result<SealedEnvelope> {
        let mut nonce_bytes = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce_bytes).map_err(|e| {
            UsbBuddyError::InvalidState(format!("OS random source unavailable: {e}"))
        })?;
        let cipher = XChaCha20Poly1305::new(self.bytes.as_slice().into());
        let ciphertext = cipher
            .encrypt(
                XNonce::from_slice(&nonce_bytes),
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|e| UsbBuddyError::InvalidState(format!("vault encryption failed: {e}")))?;

        Ok(SealedEnvelope {
            schema: SEALED_SCHEMA_V1.into(),
            nonce_b64: B64.encode(nonce_bytes),
            ciphertext_b64: B64.encode(ciphertext),
        })
    }

    /// Decrypts and authenticates `envelope` against `aad`.
    pub fn open(&self, envelope: &SealedEnvelope, aad: &[u8]) -> Result<Vec<u8>> {
        if envelope.schema != SEALED_SCHEMA_V1 {
            return Err(UsbBuddyError::UnsupportedSchema {
                kind: "sealed envelope",
                expected: SEALED_SCHEMA_V1,
                found: envelope.schema.clone(),
            });
        }
        let nonce_bytes = B64
            .decode(&envelope.nonce_b64)
            .map_err(|e| UsbBuddyError::InvalidState(format!("invalid vault nonce: {e}")))?;
        if nonce_bytes.len() != NONCE_LEN {
            return Err(UsbBuddyError::InvalidState(format!(
                "invalid vault nonce length: expected {NONCE_LEN}, got {}",
                nonce_bytes.len()
            )));
        }
        let ciphertext = B64
            .decode(&envelope.ciphertext_b64)
            .map_err(|e| UsbBuddyError::InvalidState(format!("invalid vault ciphertext: {e}")))?;
        let cipher = XChaCha20Poly1305::new(self.bytes.as_slice().into());
        cipher
            .decrypt(
                XNonce::from_slice(&nonce_bytes),
                Payload {
                    msg: &ciphertext,
                    aad,
                },
            )
            .map_err(|_| {
                UsbBuddyError::InvalidState(
                    "vault decryption failed (wrong passphrase or tampered data)".into(),
                )
            })
    }
}

/// Creates a new vault metadata file at `vault_path` and returns the unlocked key.
pub fn init_vault(vault_path: &Path, passphrase: &str) -> Result<VaultKey> {
    init_vault_with_params(vault_path, passphrase, KdfParams::default())
}

/// Creates a new vault with explicit KDF parameters (useful for fast unit tests).
pub fn init_vault_with_params(
    vault_path: &Path,
    passphrase: &str,
    kdf: KdfParams,
) -> Result<VaultKey> {
    if passphrase.len() < MIN_PASSPHRASE_LEN {
        return Err(UsbBuddyError::InvalidState(format!(
            "vault passphrase must be at least {MIN_PASSPHRASE_LEN} characters"
        )));
    }
    let mut salt = [0u8; SALT_LEN];
    getrandom::fill(&mut salt)
        .map_err(|e| UsbBuddyError::InvalidState(format!("OS random source unavailable: {e}")))?;
    let key = VaultKey::derive(passphrase, &salt, &kdf)?;
    let canary = key.seal(CANARY_PLAINTEXT, CANARY_AAD)?;
    let meta = VaultMetadata {
        schema: VAULT_SCHEMA_V1.into(),
        kdf,
        salt_b64: B64.encode(salt),
        canary,
    };
    atomic_write_json(vault_path, &meta)?;
    Ok(key)
}

/// Unlocks an existing vault at `vault_path`, verifying the passphrase against
/// the authenticated canary before returning the derived key.
pub fn unlock_vault(vault_path: &Path, passphrase: &str) -> Result<VaultKey> {
    if !vault_path.exists() {
        return Err(UsbBuddyError::MissingPath(vault_path.to_path_buf()));
    }
    let raw = fs::read_to_string(vault_path)?;
    let meta: VaultMetadata = serde_json::from_str(&raw)?;
    if meta.schema != VAULT_SCHEMA_V1 {
        return Err(UsbBuddyError::UnsupportedSchema {
            kind: "vault",
            expected: VAULT_SCHEMA_V1,
            found: meta.schema,
        });
    }
    let salt = B64
        .decode(&meta.salt_b64)
        .map_err(|e| UsbBuddyError::InvalidState(format!("invalid vault salt: {e}")))?;
    let key = VaultKey::derive(passphrase, &salt, &meta.kdf)?;
    let check = key.open(&meta.canary, CANARY_AAD)?;
    if check.as_slice() != CANARY_PLAINTEXT {
        return Err(UsbBuddyError::InvalidState(
            "vault canary mismatch (wrong passphrase)".into(),
        ));
    }
    Ok(key)
}

/// Attempts to parse `raw` as a [`SealedEnvelope`]. Returns `None` if the bytes
/// represent a legacy plaintext document rather than a sealed envelope.
pub fn try_parse_sealed(raw: &str) -> Option<SealedEnvelope> {
    let env: SealedEnvelope = serde_json::from_str(raw).ok()?;
    if env.schema == SEALED_SCHEMA_V1 {
        Some(env)
    } else {
        None
    }
}

/// Reads a UTF-8 secret file (such as `bridge-token` or `hf-token`) that may be
/// either plaintext (when vault is off) or sealed (when vault is enabled).
pub fn read_secret_file(path: &Path, aad: &[u8], key: Option<&VaultKey>) -> Result<Option<String>> {
    if !path.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(path)?;
    if let Some(envelope) = try_parse_sealed(&raw) {
        let key = key.ok_or_else(|| {
            UsbBuddyError::InvalidState("vault is locked; unlock the vault to read secrets".into())
        })?;
        let plain = key.open(&envelope, aad)?;
        let text = String::from_utf8(plain).map_err(|e| {
            UsbBuddyError::InvalidState(format!("decrypted secret is not valid UTF-8: {e}"))
        })?;
        Ok(Some(text.trim().to_string()))
    } else {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            Ok(None)
        } else {
            Ok(Some(trimmed.to_string()))
        }
    }
}

/// Atomically writes a secret file, sealing it if `key` is `Some` or writing
/// plaintext if `key` is `None`.
pub fn write_secret_file(
    path: &Path,
    value: &str,
    aad: &[u8],
    key: Option<&VaultKey>,
) -> Result<()> {
    if let Some(key) = key {
        let env = key.seal(value.as_bytes(), aad)?;
        atomic_write_json(path, &env)
    } else {
        crate::atomic::atomic_write_string(path, &format!("{value}\n"))
    }
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    fn fast_kdf() -> KdfParams {
        KdfParams {
            algorithm: "argon2id".into(),
            m_cost_kib: 8_192,
            t_cost: 1,
            p_cost: 1,
        }
    }

    #[test]
    fn init_unlock_seal_open_roundtrip() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("vault.json");
        let key = init_vault_with_params(&path, "correct horse battery", fast_kdf()).unwrap();
        assert_eq!(format!("{key:?}"), "VaultKey([REDACTED])");

        let env = key.seal(b"super secret chat", b"chat:abc").unwrap();
        assert_eq!(key.open(&env, b"chat:abc").unwrap(), b"super secret chat");

        // Unlocking with the same passphrase succeeds and opens the same envelope.
        let unlocked = unlock_vault(&path, "correct horse battery").unwrap();
        assert_eq!(
            unlocked.open(&env, b"chat:abc").unwrap(),
            b"super secret chat"
        );
    }

    #[test]
    fn wrong_passphrase_and_aad_tampering_are_rejected() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("vault.json");
        let key = init_vault_with_params(&path, "my-strong-passphrase", fast_kdf()).unwrap();

        assert!(unlock_vault(&path, "wrong-passphrase").is_err());

        let env = key.seal(b"payload", b"chat:1").unwrap();
        // Swapping ciphertext to a different AAD must fail authentication.
        assert!(key.open(&env, b"chat:2").is_err());

        // Flipping a bit in the ciphertext must fail authentication.
        let mut tampered = env.clone();
        let mut raw = B64.decode(&tampered.ciphertext_b64).unwrap();
        raw[0] ^= 0x01;
        tampered.ciphertext_b64 = B64.encode(raw);
        assert!(key.open(&tampered, b"chat:1").is_err());
    }

    #[test]
    fn short_passphrase_rejected() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("vault.json");
        assert!(init_vault_with_params(&path, "short", fast_kdf()).is_err());
    }

    #[test]
    fn secret_file_migrates_between_plaintext_and_sealed() {
        let dir = tempdir().unwrap();
        let vault_path = dir.path().join("vault.json");
        let token_path = dir.path().join("bridge-token");
        let aad = b"secret:bridge-token";

        write_secret_file(&token_path, "usb-deadbeef", aad, None).unwrap();
        assert_eq!(
            read_secret_file(&token_path, aad, None).unwrap().as_deref(),
            Some("usb-deadbeef")
        );

        let key = init_vault_with_params(&vault_path, "vault-pass-1234", fast_kdf()).unwrap();
        write_secret_file(&token_path, "usb-deadbeef", aad, Some(&key)).unwrap();

        // Reading while locked must fail cleanly.
        assert!(read_secret_file(&token_path, aad, None).is_err());
        // Reading while unlocked returns the exact token.
        assert_eq!(
            read_secret_file(&token_path, aad, Some(&key))
                .unwrap()
                .as_deref(),
            Some("usb-deadbeef")
        );
    }
}
