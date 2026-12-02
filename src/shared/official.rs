//! Official servers.
//!
//! The game's owner has a **master key** (Ed25519). Its public half is built
//! into the game (`OFFICIAL_KEYS`, or `STRAFE_OFFICIAL_KEYS` at build time).
//! For each official server the owner signs a **certificate**: "the server
//! holding this server key may call itself NAME until DATE".
//!
//! When a client asks for server info it sends a random nonce; an official
//! server answers with its certificate and a signature over that nonce made
//! with its server key. The client shows the OFFICIAL badge only if the
//! certificate is signed by a trusted master key, hasn't expired, names the
//! server, and the nonce signature checks out, so certificates can't be
//! copied to other servers.

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};

/// Public master keys (hex) trusted by this build. Put yours here, or build
/// with `STRAFE_OFFICIAL_KEYS=<hex>[,<hex>...] cargo build --release`.
pub const OFFICIAL_KEYS: &[&str] = &["c0c3ba6cf51b89f72e7089e747bde9a57370b2238d44b0ff543c4e41b2496605"];

/// Every trusted master public key.
pub fn trusted_keys() -> Vec<[u8; 32]> {
    let mut list: Vec<&str> = OFFICIAL_KEYS.to_vec();
    if let Some(extra) = option_env!("STRAFE_OFFICIAL_KEYS") {
        list.extend(extra.split(',').filter(|k| !k.trim().is_empty()));
    }
    list.iter().filter_map(|k| from_hex::<32>(k.trim())).collect()
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn from_hex<const N: usize>(s: &str) -> Option<[u8; N]> {
    let s = s.trim();
    if s.len() != N * 2 || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; N];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// A new random signing key.
pub fn generate_key() -> anyhow::Result<SigningKey> {
    let mut seed = [0u8; 32];
    getrandom::getrandom(&mut seed).map_err(|e| anyhow::anyhow!("no randomness available: {e}"))?;
    Ok(SigningKey::from_bytes(&seed))
}

/// Read a secret key file (hex, as written by `strafe keygen`).
pub fn load_key(path: &str) -> anyhow::Result<SigningKey> {
    let text = std::fs::read_to_string(path).map_err(|e| anyhow::anyhow!("can't read key {path}: {e}"))?;
    let hex = text.lines().find(|l| !l.trim().is_empty() && !l.starts_with('#')).unwrap_or("");
    let bytes = from_hex::<32>(hex).ok_or_else(|| anyhow::anyhow!("{path} is not a STRAFE key file"))?;
    Ok(SigningKey::from_bytes(&bytes))
}

/// Write a secret key file readable only by its owner.
pub fn save_key(path: &str, key: &SigningKey) -> anyhow::Result<()> {
    anyhow::ensure!(!std::path::Path::new(path).exists(), "{path} already exists; not overwriting a key");
    let text = format!("# STRAFE secret key. Keep it private.\n# public: {}\n{}\n", to_hex(key.verifying_key().as_bytes()), to_hex(&key.to_bytes()));
    std::fs::write(path, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// "The holder of `server_key` is the official server `name` until `expires`."
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Certificate {
    pub server_key: [u8; 32],
    pub name: String,
    /// Unix time.
    pub expires: u64,
    pub master_key: [u8; 32],
    pub signature: Vec<u8>,
}

impl Certificate {
    fn signed_bytes(server_key: &[u8; 32], name: &str, expires: u64) -> Vec<u8> {
        let mut b = b"STRAFE-CERT-1\0".to_vec();
        b.extend_from_slice(server_key);
        b.extend_from_slice(&expires.to_le_bytes());
        b.extend_from_slice(name.as_bytes());
        b
    }

    /// Sign a certificate with the master key.
    pub fn issue(master: &SigningKey, server_key: [u8; 32], name: &str, expires: u64) -> Self {
        let sig = master.sign(&Self::signed_bytes(&server_key, name, expires));
        Self { server_key, name: name.to_string(), expires, master_key: master.verifying_key().to_bytes(), signature: sig.to_bytes().to_vec() }
    }

    /// Signed by a trusted master key and not expired at `now`.
    pub fn verify(&self, trusted: &[[u8; 32]], now: u64) -> anyhow::Result<()> {
        anyhow::ensure!(trusted.contains(&self.master_key), "not signed by a trusted master key");
        anyhow::ensure!(self.expires > now, "certificate expired");
        self.check_signature()
    }

    /// The master key's signature is valid (whoever the master is).
    pub fn check_signature(&self) -> anyhow::Result<()> {
        let key = VerifyingKey::from_bytes(&self.master_key)?;
        let sig = Signature::from_slice(&self.signature)?;
        key.verify(&Self::signed_bytes(&self.server_key, &self.name, self.expires), &sig)?;
        Ok(())
    }

    pub fn to_text(&self) -> String {
        format!(
            "# STRAFE official server certificate\nname={}\nexpires={}\nserver_key={}\nmaster_key={}\nsignature={}\n",
            self.name,
            self.expires,
            to_hex(&self.server_key),
            to_hex(&self.master_key),
            to_hex(&self.signature)
        )
    }

    pub fn from_text(text: &str) -> anyhow::Result<Self> {
        let get = |k: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('=')))
                .map(str::trim)
                .ok_or_else(|| anyhow::anyhow!("certificate is missing `{k}`"))
        };
        Ok(Self {
            name: get("name")?.to_string(),
            expires: get("expires")?.parse()?,
            server_key: from_hex(get("server_key")?).ok_or_else(|| anyhow::anyhow!("bad server_key"))?,
            master_key: from_hex(get("master_key")?).ok_or_else(|| anyhow::anyhow!("bad master_key"))?,
            signature: from_hex::<64>(get("signature")?).ok_or_else(|| anyhow::anyhow!("bad signature"))?.to_vec(),
        })
    }
}

/// An official server's answer to a nonce: its certificate plus a
/// signature over the nonce with the certified server key.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfficialProof {
    pub cert: Certificate,
    pub signature: Vec<u8>,
}

fn proof_bytes(nonce: u32, name: &str) -> Vec<u8> {
    let mut b = b"STRAFE-PROOF-1\0".to_vec();
    b.extend_from_slice(&nonce.to_le_bytes());
    b.extend_from_slice(name.as_bytes());
    b
}

impl OfficialProof {
    pub fn new(cert: &Certificate, server_key: &SigningKey, nonce: u32) -> Self {
        Self { cert: cert.clone(), signature: server_key.sign(&proof_bytes(nonce, &cert.name)).to_bytes().to_vec() }
    }

    /// Is this a genuine official server named `name`, answering `nonce`?
    pub fn verify(&self, trusted: &[[u8; 32]], nonce: u32, name: &str, now: u64) -> bool {
        let check = || -> anyhow::Result<()> {
            anyhow::ensure!(self.cert.name == name, "name doesn't match the certificate");
            self.cert.verify(trusted, now)?;
            let key = VerifyingKey::from_bytes(&self.cert.server_key)?;
            key.verify(&proof_bytes(nonce, name), &Signature::from_slice(&self.signature)?)?;
            Ok(())
        };
        check().is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genuine_proofs_verify_and_fakes_dont() {
        let master = generate_key().unwrap();
        let server = generate_key().unwrap();
        let trusted = [master.verifying_key().to_bytes()];
        let cert = Certificate::issue(&master, server.verifying_key().to_bytes(), "STRAFE Official #1", 2_000_000_000);
        let cert = Certificate::from_text(&cert.to_text()).unwrap();
        let proof = OfficialProof::new(&cert, &server, 42);
        let now = 1_800_000_000;
        assert!(proof.verify(&trusted, 42, "STRAFE Official #1", now));
        // Replaying an old answer to a new nonce fails.
        assert!(!proof.verify(&trusted, 43, "STRAFE Official #1", now));
        // A copied certificate on another server (different key) fails.
        let thief = generate_key().unwrap();
        assert!(!OfficialProof::new(&cert, &thief, 42).verify(&trusted, 42, "STRAFE Official #1", now));
        // Renaming the server, an untrusted master, or an expired cert fail.
        assert!(!proof.verify(&trusted, 42, "Totally Official", now));
        assert!(!proof.verify(&[[7u8; 32]], 42, "STRAFE Official #1", now));
        assert!(!proof.verify(&trusted, 42, "STRAFE Official #1", 2_100_000_000));
        // Tampering with the certificate breaks the master signature.
        let mut forged = cert.clone();
        forged.expires += 1;
        assert!(forged.check_signature().is_err());
    }

    #[test]
    fn keys_round_trip_through_files() {
        let dir = std::env::temp_dir().join(format!("strafe-key-{}", std::process::id()));
        let path = dir.to_string_lossy().to_string();
        let _ = std::fs::remove_file(&path);
        let key = generate_key().unwrap();
        save_key(&path, &key).unwrap();
        assert!(save_key(&path, &key).is_err(), "never overwrite a key");
        assert_eq!(load_key(&path).unwrap().to_bytes(), key.to_bytes());
        let _ = std::fs::remove_file(&path);
        assert_eq!(from_hex::<2>("0aff"), Some([10, 255]));
        assert!(from_hex::<2>("zz00").is_none());
    }
}
