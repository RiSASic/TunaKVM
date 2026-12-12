use anyhow::{bail, Context, Result};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
pub const MAX_FRAME: usize = 256 * 1024;
pub const ALPN: &[u8] = b"tunakvm/2";
pub fn fingerprint(cert: &[u8]) -> String {
    hex::encode(Sha256::digest(cert))
}
pub fn pairing_code(cert: &[u8]) -> String {
    let h = Sha256::digest(cert);
    format!(
        "{:06}",
        u32::from_be_bytes(h[..4].try_into().unwrap()) % 1_000_000
    )
}
pub fn generate_identity() -> Result<(Vec<u8>, Vec<u8>)> {
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec!["tunakvm".into()])?;
    Ok((cert.der().to_vec(), signing_key.serialize_der()))
}
pub fn endpoint(
    addr: SocketAddr,
    cert: &[u8],
    key: &[u8],
    trusted: &[Vec<u8>],
) -> Result<quinn::Endpoint> {
    let mut roots = rustls::RootCertStore::empty();
    if trusted.is_empty() {
        // 首次安装尚无已互信电脑时，使用一次性丢弃私钥的占位根证书保持守护进程正常待命，
        // 既不拒绝本地控制管道启动，也确保任何未授权远端绝对无法通过 mTLS 校验。
        let (ephemeral_cert, _) = generate_identity()?;
        roots
            .add(CertificateDer::from(ephemeral_cert))
            .context("ephemeral standby certificate")?;
    } else {
        for c in trusted {
            roots
                .add(CertificateDer::from(c.clone()))
                .context("trusted certificate")?;
        }
    }
    let provider = Arc::new(provider());
    let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
        Arc::new(roots.clone()),
        provider.clone(),
    )
    .build()?;
    let keys = || PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.to_vec()));
    let chain = || vec![CertificateDer::from(cert.to_vec())];
    let mut server = rustls::ServerConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(verifier)
        .with_single_cert(chain(), keys())?;
    server.alpn_protocols = vec![ALPN.to_vec()];
    server.max_early_data_size = 0;
    let mut transport = quinn::TransportConfig::default();
    transport.max_idle_timeout(Some(Duration::from_secs(10).try_into()?));
    transport.keep_alive_interval(Some(Duration::from_secs(2)));
    transport.datagram_receive_buffer_size(Some(64 * 1024));
    transport.datagram_send_buffer_size(64 * 1024);
    transport.max_concurrent_bidi_streams(16u32.into());
    transport.max_concurrent_uni_streams(16u32.into());
    let mut ack = quinn::AckFrequencyConfig::default();
    ack.ack_eliciting_threshold(0u32.into())
        .max_ack_delay(Some(Duration::from_millis(1)));
    transport.ack_frequency_config(Some(ack));
    let transport = Arc::new(transport);
    let mut config = quinn::ServerConfig::with_crypto(Arc::new(
        quinn::crypto::rustls::QuicServerConfig::try_from(server)?,
    ));
    config.transport_config(transport.clone());
    let mut endpoint = quinn::Endpoint::server(config, addr)?;
    let mut client = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_root_certificates(roots)
        .with_client_auth_cert(chain(), keys())?;
    client.alpn_protocols = vec![ALPN.to_vec()];
    client.enable_early_data = false;
    let mut client = quinn::ClientConfig::new(Arc::new(
        quinn::crypto::rustls::QuicClientConfig::try_from(client)?,
    ));
    client.transport_config(transport);
    endpoint.set_default_client_config(client);
    Ok(endpoint)
}

/// Hot-reloads the trusted peer certificate set on a running QUIC endpoint without restarting the daemon.
pub fn reload_trusted(
    endpoint: &mut quinn::Endpoint,
    cert: &[u8],
    key: &[u8],
    trusted: &[Vec<u8>],
) -> Result<()> {
    let mut roots = rustls::RootCertStore::empty();
    if trusted.is_empty() {
        let (ephemeral_cert, _) = generate_identity()?;
        roots
            .add(CertificateDer::from(ephemeral_cert))
            .context("ephemeral standby certificate")?;
    } else {
        for c in trusted {
            roots
                .add(CertificateDer::from(c.clone()))
                .context("trusted certificate")?;
        }
    }
    let provider = Arc::new(provider());
    let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
        Arc::new(roots.clone()),
        provider.clone(),
    )
    .build()?;
    let keys = || PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.to_vec()));
    let chain = || vec![CertificateDer::from(cert.to_vec())];
    let mut server = rustls::ServerConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(verifier)
        .with_single_cert(chain(), keys())?;
    server.alpn_protocols = vec![ALPN.to_vec()];
    server.max_early_data_size = 0;
    let mut transport = quinn::TransportConfig::default();
    transport.max_idle_timeout(Some(Duration::from_secs(10).try_into()?));
    transport.keep_alive_interval(Some(Duration::from_secs(2)));
    transport.datagram_receive_buffer_size(Some(64 * 1024));
    transport.datagram_send_buffer_size(64 * 1024);
    transport.max_concurrent_bidi_streams(16u32.into());
    transport.max_concurrent_uni_streams(16u32.into());
    let mut ack = quinn::AckFrequencyConfig::default();
    ack.ack_eliciting_threshold(0u32.into())
        .max_ack_delay(Some(Duration::from_millis(1)));
    transport.ack_frequency_config(Some(ack));
    let transport = Arc::new(transport);
    let mut server_cfg = quinn::ServerConfig::with_crypto(Arc::new(
        quinn::crypto::rustls::QuicServerConfig::try_from(server)?,
    ));
    server_cfg.transport_config(transport.clone());
    endpoint.set_server_config(Some(server_cfg));

    let mut client = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_root_certificates(roots)
        .with_client_auth_cert(chain(), keys())?;
    client.alpn_protocols = vec![ALPN.to_vec()];
    client.enable_early_data = false;
    let mut client_cfg = quinn::ClientConfig::new(Arc::new(
        quinn::crypto::rustls::QuicClientConfig::try_from(client)?,
    ));
    client_cfg.transport_config(transport);
    endpoint.set_default_client_config(client_cfg);
    Ok(())
}
pub fn peer_fingerprint(connection: &quinn::Connection) -> Result<String> {
    let identity = connection
        .peer_identity()
        .context("missing client certificate")?;
    let chain = identity
        .downcast::<Vec<CertificateDer<'static>>>()
        .map_err(|_| anyhow::anyhow!("unknown TLS identity type"))?;
    Ok(fingerprint(chain.first().context("empty TLS identity")?))
}
pub async fn write_frame<W: AsyncWrite + Unpin, T: Serialize>(w: &mut W, value: &T) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    if bytes.len() > MAX_FRAME {
        bail!("frame exceeds limit");
    }
    w.write_u32_le(bytes.len() as u32).await?;
    w.write_all(&bytes).await?;
    w.flush().await?;
    Ok(())
}
pub async fn read_frame<R: AsyncRead + Unpin, T: for<'de> Deserialize<'de>>(
    r: &mut R,
) -> Result<T> {
    let n = r.read_u32_le().await? as usize;
    if n == 0 || n > MAX_FRAME {
        bail!("invalid frame length {n}");
    }
    let mut bytes = vec![0; n];
    r.read_exact(&mut bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn bounded_frame_rejects_oversize_before_allocation() {
        let (mut a, mut b) = tokio::io::duplex(16);
        a.write_u32_le(MAX_FRAME as u32 + 1).await.unwrap();
        assert!(read_frame::<_, serde_json::Value>(&mut b).await.is_err());
    }
    #[test]
    fn pair_code_is_six_digits_and_identity_stable() {
        let (c, _) = generate_identity().unwrap();
        assert_eq!(pairing_code(&c).len(), 6);
        assert_eq!(fingerprint(&c), fingerprint(&c));
    }
}

#[cfg(test)]
mod tls_tests {
    use super::*;
    #[tokio::test]
    async fn tls_requires_both_pinned_device_certificates() -> Result<()> {
        let (a, ak) = generate_identity()?;
        let (b, bk) = generate_identity()?;
        let ea = endpoint("127.0.0.1:0".parse()?, &a, &ak, &[b.clone()])?;
        let eb = endpoint("127.0.0.1:0".parse()?, &b, &bk, &[a.clone()])?;
        let client = ea.connect(eb.local_addr()?, "tunakvm")?;
        let server = async {
            eb.accept()
                .await
                .context("no incoming")?
                .await
                .map_err(anyhow::Error::from)
        };
        let (c, s) = tokio::time::timeout(Duration::from_secs(3), async {
            tokio::join!(client, server)
        })
        .await?;
        let c = c?;
        let s = s?;
        assert_eq!(peer_fingerprint(&c)?, fingerprint(&b));
        assert_eq!(peer_fingerprint(&s)?, fingerprint(&a));
        c.close(0u32.into(), b"test");
        s.close(0u32.into(), b"test");
        ea.close(0u32.into(), b"test");
        eb.close(0u32.into(), b"test");
        Ok(())
    }
}
#[cfg(test)]
mod reject_unknown {
    use super::*;
    #[tokio::test]
    async fn rejects_an_untrusted_client_certificate() -> Result<()> {
        let (a, ak) = generate_identity()?;
        let (b, bk) = generate_identity()?;
        let (c, _) = generate_identity()?;
        let ea = endpoint("127.0.0.1:0".parse()?, &a, &ak, &[b.clone()])?;
        let eb = endpoint("127.0.0.1:0".parse()?, &b, &bk, &[c])?;
        let client = ea.connect(eb.local_addr()?, "tunakvm")?;
        let server = async {
            eb.accept()
                .await
                .context("incoming")?
                .await
                .map_err(anyhow::Error::from)
        };
        let (_, server) = tokio::time::timeout(Duration::from_secs(3), async {
            tokio::join!(client, server)
        })
        .await?;
        assert!(server.is_err());
        ea.close(0u32.into(), b"test");
        eb.close(0u32.into(), b"test");
        Ok(())
    }
}

/// R1 device certificates are ECDSA P-256/P-384; avoid loading unused RSA/legacy TLS suites.
pub fn provider() -> rustls::crypto::CryptoProvider {
    #[allow(deprecated)]
    let default = rustls::crypto::ring::default_provider();
    rustls::crypto::CryptoProvider {
        cipher_suites: vec![rustls::crypto::ring::cipher_suite::TLS13_AES_128_GCM_SHA256],
        kx_groups: vec![rustls::crypto::ring::kx_group::X25519],
        signature_verification_algorithms: ECDSA_ALGORITHMS,
        secure_random: default.secure_random,
        key_provider: default.key_provider,
    }
}

static ECDSA_ALGORITHMS: rustls::crypto::WebPkiSupportedAlgorithms =
    rustls::crypto::WebPkiSupportedAlgorithms {
        all: &[
            webpki::ring::ECDSA_P256_SHA256,
            webpki::ring::ECDSA_P384_SHA384,
        ],
        mapping: &[
            (
                rustls::SignatureScheme::ECDSA_NISTP256_SHA256,
                &[webpki::ring::ECDSA_P256_SHA256],
            ),
            (
                rustls::SignatureScheme::ECDSA_NISTP384_SHA384,
                &[webpki::ring::ECDSA_P384_SHA384],
            ),
        ],
    };

/// Connect to a pinned peer device using mutual TLS and the TunaKVM SNI.
pub async fn connect_device(
    endpoint: &quinn::Endpoint,
    address: SocketAddr,
) -> Result<quinn::Connection> {
    endpoint
        .connect(address, "tunakvm")?
        .await
        .context("TunaKVM mTLS connection failed")
}
