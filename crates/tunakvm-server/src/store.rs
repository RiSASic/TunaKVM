use anyhow::{ensure, Result};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

pub fn random() -> Result<String> {
    let mut b = [0; 32];
    SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| anyhow::anyhow!("randomness unavailable"))?;
    Ok(hex::encode(b))
}
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn digest(data: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(data))
}

fn save(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = path.with_extension(format!("tmp-{}", random()?));
    let mut opts = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.write(true).create_new(true).open(&tmp)?;
    let result = (|| {
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
fn lock(dir: &Path) -> Result<File> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("state.lock"))?;
    file.lock()?;
    Ok(file)
}
#[derive(Serialize, Deserialize)]
struct Identity {
    key_pkcs8_hex: String,
    cert_der_hex: String,
}

pub struct Server {
    dir: PathBuf,
    pub fingerprint: String,
    pub tls: Arc<rustls::ServerConfig>,
    pub admin: String,
    pub started: Instant,
    pub relay_addr: String,
    pub tickets: crate::relay::Tickets,
}
impl Server {
    pub fn open(dir: &Path, init: bool, relay_addr: String) -> Result<Self> {
        if init {
            fs::create_dir_all(dir)?;
        }
        let _guard = lock(dir)?;
        let identity = dir.join("server_identity.json");
        let token = dir.join("admin.token");
        let state = dir.join("state.json");
        if init {
            if !identity.try_exists()? {
                let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ED25519)?;
                let cert = rcgen::CertificateParams::new(vec![
                    "localhost".into(),
                    "127.0.0.1".into(),
                    "::1".into(),
                ])?
                .self_signed(&key)?;
                save(
                    &identity,
                    &serde_json::to_vec(&Identity {
                        key_pkcs8_hex: hex::encode(key.serialize_der()),
                        cert_der_hex: hex::encode(cert.der()),
                    })?,
                )?;
            }
            if !token.try_exists()? {
                save(&token, random()?.as_bytes())?;
            }
            if !state.try_exists()? {
                save(&state, br#"{"groups":[]}"#)?;
            }
        }
        let id: Identity = serde_json::from_slice(&fs::read(identity)?)?;
        let admin = fs::read_to_string(token)?.trim().to_owned();
        ensure!(admin.len() == 64, "invalid admin token file");
        let cert = hex::decode(id.cert_der_hex)?;
        let fingerprint = digest(&cert);
        // The workspace explicitly selects the ring provider.
        #[allow(deprecated)]
        let tls = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.into()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(hex::decode(id.key_pkcs8_hex)?).into(),
        )?;
        Ok(Self {
            dir: dir.into(),
            tls: Arc::new(tls),
            fingerprint,
            admin,
            started: Instant::now(),
            relay_addr,
            tickets: Default::default(),
        })
    }
    pub fn transaction<T>(
        &self,
        write: bool,
        f: impl FnOnce(&mut crate::State) -> Result<T>,
    ) -> Result<T> {
        let _guard = lock(&self.dir)?;
        let path = self.dir.join("state.json");
        let mut state = serde_json::from_slice(&fs::read(&path)?)?;
        let out = f(&mut state)?;
        if write {
            save(&path, &serde_json::to_vec(&state)?)?;
        }
        Ok(out)
    }
}
