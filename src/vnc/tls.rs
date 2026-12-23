//! TLS du VNC et du RDP. Les certificats de ces serveurs sont faits maison : comme pour
//! une clé d'hôte SSH, on retient l'empreinte acceptée au premier contact.

use super::Problem;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, Error, SignatureScheme};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncRead, AsyncWrite};

/// Empreinte comme l'affiche `openssl x509 -fingerprint -sha256`.
pub(super) fn fingerprint(cert: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(cert).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

#[derive(Debug)]
struct Pinned {
    expected: Option<String>,
    seen: Mutex<Option<String>>,
    crypto: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(&self, cert: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, Error> {
        let f = fingerprint(cert);
        let known = self.expected.as_ref() == Some(&f);
        *self.seen.lock().unwrap() = Some(f);
        if known { Ok(ServerCertVerified::assertion()) } else { Err(Error::General("certificat à accepter".into())) }
    }
    // Le serveur doit prouver qu'il a la clé de ce certificat.
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(m, c, d, &self.crypto.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(m, c, d, &self.crypto.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.crypto.signature_verification_algorithms.supported_schemes()
    }
}

pub(crate) async fn connect<S: AsyncRead + AsyncWrite + Unpin>(io: S, host: &str, expected: Option<&str>) -> Result<tokio_rustls::client::TlsStream<S>, Problem> {
    // `ring` est déjà là pour SSH ; l'autre moteur demande un compilateur C et NASM.
    #[allow(deprecated)]
    let crypto = Arc::new(rustls::crypto::ring::default_provider());
    let pinned = Arc::new(Pinned { expected: expected.map(str::to_string), seen: Mutex::default(), crypto: crypto.clone() });
    let mut config = ClientConfig::builder_with_provider(crypto)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(pinned.clone())
        .with_no_client_auth();
    config.enable_sni = false;
    let name = ServerName::try_from(host.to_string()).unwrap_or_else(|_| ServerName::try_from("vnc").unwrap());
    tokio_rustls::TlsConnector::from(Arc::new(config)).connect(name, io).await.map_err(|e| match pinned.seen.lock().unwrap().take() {
        Some(f) if Some(f.as_str()) != expected => Problem::Certificate { fingerprint: f, changed: expected.is_some() },
        _ => Problem::Other(format!("échec de TLS : {e}")),
    })
}
