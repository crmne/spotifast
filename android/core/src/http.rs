//! The HTTP client the shared modules ask for, trusting the roots built into
//! the app instead of the device's.

use std::time::Duration;

#[derive(Clone)]
pub struct Http(reqwest::Client);

impl Http {
    pub fn new() -> anyhow::Result<Self> {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let roots = webpki_root_certs::TLS_SERVER_ROOT_CERTS
            .iter()
            .filter_map(|der| reqwest::Certificate::from_der(der).ok());
        Ok(Self(
            reqwest::Client::builder()
                .tls_certs_only(roots)
                .user_agent(concat!("Spotifast/", env!("CARGO_PKG_VERSION")))
                .timeout(Duration::from_secs(30))
                .build()?,
        ))
    }

    pub fn client(&self) -> Result<reqwest::Client, String> {
        Ok(self.0.clone())
    }
}

impl From<reqwest::Client> for Http {
    fn from(client: reqwest::Client) -> Self {
        Self(client)
    }
}
