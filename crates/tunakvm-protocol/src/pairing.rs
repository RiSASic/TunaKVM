//! Explicit bounded enrollment only. SPAKE2 protects a pairing code or custom key;
//! key confirmation binds the encrypted channel's two actual certificates.
use super::transport::*;
use anyhow::{bail, Context, Result};
use hmac::{Hmac, Mac};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{pki_types::*, DigitallySignedStruct, DistinguishedName, SignatureScheme};
use sha2::Sha256;
use spake2::{Ed25519Group, Identity, Password, Spake2};
use std::{net::SocketAddr, sync::Arc, time::Duration};
#[derive(Debug)]
struct PairingVerifier;

fn signature(
    message: &[u8],
    cert: &CertificateDer<'_>,
    dss: &DigitallySignedStruct,
) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
    rustls::crypto::verify_tls13_signature(
        message,
        cert,
        dss,
        &provider().signature_verification_algorithms,
    )
}
impl ServerCertVerifier for PairingVerifier {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS1.2 disabled".into()))
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        signature(m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}
impl ClientCertVerifier for PairingVerifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> std::result::Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        ServerCertVerifier::verify_tls12_signature(self, m, c, d)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        signature(m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}
fn endpoint_pair(addr: SocketAddr, cert: &[u8], key: &[u8]) -> Result<quinn::Endpoint> {
    let chain = || vec![CertificateDer::from(cert.to_vec())];
    let keys = || PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.to_vec()));
    let mut s = rustls::ServerConfig::builder_with_provider(Arc::new(provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(Arc::new(PairingVerifier))
        .with_single_cert(chain(), keys())?;
    s.alpn_protocols = vec![b"tunakvm/pair/1".to_vec()];
    let mut e = quinn::Endpoint::server(
        quinn::ServerConfig::with_crypto(Arc::new(
            quinn::crypto::rustls::QuicServerConfig::try_from(s)?,
        )),
        addr,
    )?;
    let mut c = rustls::ClientConfig::builder_with_provider(Arc::new(provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PairingVerifier))
        .with_client_auth_cert(chain(), keys())?;
    c.alpn_protocols = vec![b"tunakvm/pair/1".to_vec()];
    e.set_default_client_config(quinn::ClientConfig::new(Arc::new(
        quinn::crypto::rustls::QuicClientConfig::try_from(c)?,
    )));
    Ok(e)
}
pub fn random_code() -> Result<String> {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut n = [0; 4];
    SystemRandom::new()
        .fill(&mut n)
        .map_err(|_| anyhow::anyhow!("random pairing code generation failed"))?;
    Ok(format!("{:06}", u32::from_le_bytes(n) % 1_000_000))
}
async fn exchange(
    c: &quinn::Connection,
    own_cert: &[u8],
    code: &str,
    initiator: bool,
) -> Result<Vec<u8>> {
    if !((code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()))
        || ((8..=128).contains(&code.len()) && !code.chars().any(char::is_control)))
    {
        bail!(
            "pairing secret requires six digits or 8..128 UTF-8 bytes without control characters"
        );
    }
    let identity = c
        .peer_identity()
        .context("no pairing certificate")?
        .downcast::<Vec<CertificateDer<'static>>>()
        .map_err(|_| anyhow::anyhow!("pair certificate type"))?;
    let peer = identity.first().context("empty certificate")?.to_vec();
    let (mut w, mut r) = if initiator {
        c.open_bi().await?
    } else {
        c.accept_bi().await?
    };
    let password = Password::new(code.as_bytes());
    let a = Identity::new(b"tunakvm-pair-initiator-v1");
    let b = Identity::new(b"tunakvm-pair-listener-v1");
    let (state, msg) = if initiator {
        Spake2::<Ed25519Group>::start_a(&password, &a, &b)
    } else {
        Spake2::<Ed25519Group>::start_b(&password, &a, &b)
    };
    write_frame(&mut w, &msg).await?;
    let other: Vec<u8> = read_frame(&mut r).await?;
    let secret = state
        .finish(&other)
        .map_err(|_| anyhow::anyhow!("SPAKE2 exchange rejected"))?;
    let mut transcript = b"tunakvm-pair-confirm-v1".to_vec();
    if initiator {
        transcript.extend_from_slice(own_cert);
        transcript.extend_from_slice(&peer);
    } else {
        transcript.extend_from_slice(&peer);
        transcript.extend_from_slice(own_cert);
    }
    let proof = |role: u8| -> Result<Vec<u8>> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&secret)?;
        mac.update(&transcript);
        mac.update(&[role]);
        Ok(mac.finalize().into_bytes().to_vec())
    };
    write_frame(&mut w, &proof(if initiator { 0 } else { 1 })?).await?;
    let remote: Vec<u8> = read_frame(&mut r).await?;
    let mut mac = Hmac::<Sha256>::new_from_slice(&secret)?;
    mac.update(&transcript);
    mac.update(&[if initiator { 1 } else { 0 }]);
    mac.verify_slice(&remote)
        .map_err(|_| anyhow::anyhow!("pairing code or channel binding mismatch"))?;
    // Reliable acknowledgement before tearing down enrollment transport.
    write_frame(&mut w, &true).await?;
    let _ = w.finish();
    let ack: bool = read_frame(&mut r).await?;
    if !ack {
        bail!("pair acknowledgement rejected");
    }
    let _ = tokio::time::timeout(Duration::from_millis(250), w.stopped()).await;
    Ok(peer)
}
pub async fn listen(addr: SocketAddr, cert: &[u8], key: &[u8], code: &str) -> Result<Vec<u8>> {
    let e = endpoint_pair(addr, cert, key)?;
    let outcome = tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            let incoming = e.accept().await.context("pair endpoint closed")?;
            let result = tokio::time::timeout(Duration::from_secs(15), async {
                let c = incoming.await?;
                exchange(&c, cert, code, false).await
            })
            .await;
            if let Ok(Ok(peer)) = result {
                return Ok(peer);
            }
        }
    })
    .await;
    tokio::time::sleep(Duration::from_millis(250)).await;
    e.close(0u32.into(), b"pairing complete");
    outcome?
}
pub async fn connect(addr: SocketAddr, cert: &[u8], key: &[u8], code: &str) -> Result<Vec<u8>> {
    if !((code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()))
        || ((8..=128).contains(&code.len()) && !code.chars().any(char::is_control)))
    {
        bail!(
            "pairing secret requires six digits or 8..128 UTF-8 bytes without control characters"
        );
    }
    let e = endpoint_pair("0.0.0.0:0".parse()?, cert, key)?;
    let result = tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            let attempt = tokio::time::timeout(Duration::from_secs(10), async {
                let c = e.connect(addr, "tunakvm")?.await?;
                exchange(&c, cert, code, true).await
            })
            .await;
            match attempt {
                Ok(Ok(peer)) => return Ok::<Vec<u8>, anyhow::Error>(peer),
                Ok(Err(err))
                    if err
                        .to_string()
                        .contains("pairing code or channel binding mismatch") =>
                {
                    return Err(err);
                }
                _ => {}
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    })
    .await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    e.close(0u32.into(), b"pairing complete");
    result?
}
#[cfg(test)]
mod tests {
    use super::*;
    async fn attempt(
        code_a: &str,
        code_b: &str,
        wrong_binding: bool,
    ) -> Result<(Result<Vec<u8>>, Result<Vec<u8>>)> {
        let (a, ak) = generate_identity()?;
        let (b, bk) = generate_identity()?;
        let ea = endpoint_pair("127.0.0.1:0".parse()?, &a, &ak)?;
        let eb = endpoint_pair("127.0.0.1:0".parse()?, &b, &bk)?;
        let ca = ea.connect(eb.local_addr()?, "tunakvm")?;
        let cb = async { eb.accept().await.unwrap().await };
        let (ca, cb) = tokio::join!(ca, cb);
        let ca = ca?;
        let cb = cb?;
        let bound = if wrong_binding {
            b"substituted certificate".as_slice()
        } else {
            a.as_slice()
        };
        let result = tokio::time::timeout(Duration::from_secs(3), async {
            tokio::join!(
                exchange(&ca, bound, code_a, true),
                exchange(&cb, &b, code_b, false)
            )
        })
        .await?;
        ea.close(0u32.into(), b"test");
        eb.close(0u32.into(), b"test");
        Ok(result)
    }
    #[tokio::test]
    async fn pake_authenticates_code_and_channel_binding() -> Result<()> {
        let (a, b) = attempt("123456", "123456", false).await?;
        assert!(a.is_ok() && b.is_ok());
        let (a, b) = attempt("123456", "654321", false).await?;
        assert!(a.is_err() && b.is_err());
        let (a, b) = attempt("123456", "123456", true).await?;
        assert!(a.is_err() && b.is_err());
        Ok(())
    }
}
