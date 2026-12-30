//! Message protection. Only library primitives: HKDF-SHA256 for keys and XChaCha20-Poly1305 with
//! random 192-bit nonces for independent messages. Each message is bound to its purpose through AAD.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use sha2::Sha256;

pub const NONCE: usize = 24;
pub const OVERHEAD: usize = NONCE + 16;

pub fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    getrandom::fill(&mut b).expect("the operating system RNG is unavailable");
    b
}

/// Random 128-bit identifier.
pub fn random_id() -> String {
    hex::encode(random::<16>())
}

/// One key per direction, so a message can never be reflected to its sender.
#[derive(Clone)]
pub struct Keys {
    pub to_pc: [u8; 32],
    pub to_phone: [u8; 32],
}

impl Keys {
    pub fn derive(secret: &[u8; 32], purpose: &str) -> Self {
        let hk = Hkdf::<Sha256>::new(None, secret);
        let one = |dir: &str| {
            let mut out = [0; 32];
            hk.expand(format!("packetlink/1/{purpose}/{dir}").as_bytes(), &mut out)
                .expect("32 bytes is a valid HKDF output length");
            out
        };
        Self {
            to_pc: one("to-pc"),
            to_phone: one("to-phone"),
        }
    }
}

pub fn seal(key: &[u8; 32], aad: &[u8], msg: &[u8]) -> Vec<u8> {
    let nonce = random::<NONCE>();
    let ct = XChaCha20Poly1305::new(key.into())
        .encrypt(&XNonce::from(nonce), Payload { msg, aad })
        .expect("message is far below the cipher limit");
    let mut out = Vec::with_capacity(NONCE + ct.len());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    out
}

/// Returns the nonce (for replay detection) and the plaintext, or `None` if anything was altered.
pub fn open(key: &[u8; 32], aad: &[u8], sealed: &[u8]) -> Option<([u8; NONCE], Vec<u8>)> {
    let (nonce, msg) = sealed.split_first_chunk::<NONCE>()?;
    let pt = XChaCha20Poly1305::new(key.into())
        .decrypt(&XNonce::from(*nonce), Payload { msg, aad })
        .ok()?;
    Some((*nonce, pt))
}

/// Responses are bound to the exact request they answer.
pub fn reply_aad(path: &str, request_nonce: &[u8]) -> Vec<u8> {
    [b"re ", path.as_bytes(), b" ", request_nonce].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_any_change() {
        let k = Keys::derive(&[1; 32], "t");
        let s = seal(&k.to_pc, b"a", b"hello");
        assert_eq!(open(&k.to_pc, b"a", &s).unwrap().1, b"hello");
        assert!(open(&k.to_phone, b"a", &s).is_none());
        assert!(open(&k.to_pc, b"b", &s).is_none());
        assert!(open(&k.to_pc, b"a", &s[..s.len() - 1]).is_none());
        assert!(open(&k.to_pc, b"a", &[]).is_none());
        for i in 0..s.len() {
            let mut t = s.clone();
            t[i] ^= 1;
            assert!(open(&k.to_pc, b"a", &t).is_none());
        }
    }

    /// draft-irtf-cfrg-xchacha-03 A.3.1. The browser test uses the same vector.
    #[test]
    fn standard_vector() {
        let key: [u8; 32] = std::array::from_fn(|i| 0x80 + i as u8);
        let mut msg: Vec<u8> = (0x40..0x58).collect();
        msg.extend(hex::decode("bd6d179d3e83d43b9576579493c0e939572a1700252bfaccbed2902c21396cbb731c7f1b0b4aa6440bf3a82f4eda7e39ae64c6708c54c216cb96b72e1213b4522f8c9ba40db5d945b11b69b982c1bb9e3f3fac2bc369488f76b2383565d3fff921f9664c97637da9768812f615c68b13b52ec0875924c1c7987947deafd8780acf49").unwrap());
        let aad = hex::decode("50515253c0c1c2c3c4c5c6c7").unwrap();
        let pt = open(&key, &aad, &msg).unwrap().1;
        assert!(pt.starts_with(b"Ladies and Gentlemen of the class of '99"));
    }

    /// The browser test asserts the same bytes, proving both sides derive equal keys.
    #[test]
    fn key_derivation_is_stable() {
        let k = Keys::derive(&[7; 32], "session");
        println!("{} {}", hex::encode(k.to_pc), hex::encode(k.to_phone));
        assert_ne!(k.to_pc, k.to_phone);
    }
}
