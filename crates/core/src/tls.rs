//! Trusted HTTPS with a certificate the user supplies. Nothing is generated or installed.

use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use serde::Serialize;
use std::net::{IpAddr, Ipv4Addr, ToSocketAddrs};
use std::path::Path;
use std::sync::Arc;
use x509_parser::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TlsError {
    CertMissing,
    CertUnreadable,
    KeyUnreadable,
    KeyMismatch,
    CertExpired,
    CertWrongName,
}
use TlsError::*;

pub struct Tls {
    pub config: Arc<ServerConfig>,
    /// The name the QR code uses: the address itself, or a DNS name that resolves to it.
    pub host: String,
}

pub fn load(
    cert: Option<&Path>,
    key: Option<&Path>,
    ip: Ipv4Addr,
    now: i64,
) -> Result<Tls, TlsError> {
    let (cert, key) = cert.zip(key).ok_or(CertMissing)?;
    let chain: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(cert)
        .map_err(|_| CertUnreadable)?
        .collect::<Result<_, _>>()
        .map_err(|_| CertUnreadable)?;
    let key = PrivateKeyDer::from_pem_file(key).map_err(|_| KeyUnreadable)?;
    let leaf = chain.first().ok_or(CertUnreadable)?;
    let host = check_leaf(leaf, ip, now)?;
    for c in &chain[1..] {
        check_dates(
            &X509Certificate::from_der(c).map_err(|_| CertUnreadable)?.1,
            now,
        )?;
    }
    #[allow(deprecated)]
    // only marked for lacking post-quantum key exchange; aws-lc needs a C toolchain
    let mut config =
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|_| CertUnreadable)?
            .with_no_client_auth()
            .with_single_cert(chain, key) // also proves the key belongs to the certificate
            .map_err(|_| KeyMismatch)?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Tls {
        config: Arc::new(config),
        host,
    })
}

fn check_dates(c: &X509Certificate, now: i64) -> Result<(), TlsError> {
    let v = c.validity();
    if v.not_before.timestamp() <= now && now < v.not_after.timestamp() {
        Ok(())
    } else {
        Err(CertExpired)
    }
}

fn check_leaf(der: &[u8], ip: Ipv4Addr, now: i64) -> Result<String, TlsError> {
    let (_, c) = X509Certificate::from_der(der).map_err(|_| CertUnreadable)?;
    check_dates(&c, now)?;
    let san = c
        .subject_alternative_name()
        .ok()
        .flatten()
        .ok_or(CertWrongName)?;
    let names = &san.value.general_names;
    if names
        .iter()
        .any(|n| matches!(n, GeneralName::IPAddress(b) if *b == ip.octets()))
    {
        return Ok(ip.to_string());
    }
    names
        .iter()
        .filter_map(|n| match n {
            GeneralName::DNSName(d)
                if d.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.') =>
            {
                Some(d.to_lowercase())
            }
            _ => None, // wildcards name no concrete host
        })
        .find(|d| {
            (d.as_str(), 0)
                .to_socket_addrs()
                .is_ok_and(|mut a| a.any(|x| x.ip() == IpAddr::V4(ip)))
        })
        .ok_or(CertWrongName)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::{CertificateParams, KeyPair, date_time_ymd};

    #[test]
    fn certificate_must_fit() {
        let dir =
            std::env::temp_dir().join(format!("packetlink-tls-{}", crate::crypto::random_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ip: Ipv4Addr = "192.168.1.10".parse().unwrap();
        let key = KeyPair::generate().unwrap();
        let mut p = CertificateParams::new(vec!["192.168.1.10".to_string()]).unwrap();
        p.not_before = date_time_ymd(2026, 1, 1);
        p.not_after = date_time_ymd(2027, 1, 1);
        let (c, k, other) = (dir.join("c.pem"), dir.join("k.pem"), dir.join("o.pem"));
        std::fs::write(&c, p.self_signed(&key).unwrap().pem()).unwrap();
        std::fs::write(&k, key.serialize_pem()).unwrap();
        std::fs::write(&other, KeyPair::generate().unwrap().serialize_pem()).unwrap();
        let t = 1_780_000_000; // mid 2026
        let go = |c: &Path, k: &Path, ip, t| load(Some(c), Some(k), ip, t).map(|x| x.host);
        assert_eq!(go(&c, &k, ip, t).as_deref(), Ok("192.168.1.10"));
        assert_eq!(go(&c, &other, ip, t), Err(KeyMismatch));
        assert_eq!(
            go(&c, &k, "192.168.1.11".parse().unwrap(), t),
            Err(CertWrongName)
        );
        assert_eq!(go(&c, &k, ip, t + 2 * 365 * 86400), Err(CertExpired));
        assert_eq!(go(&k, &k, ip, t), Err(CertUnreadable));
        assert_eq!(load(None, None, ip, t).err(), Some(CertMissing));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
