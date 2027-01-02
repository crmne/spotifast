//! The credential store behind `api::WebTokens`, over the platform's sealed
//! storage (an Android Keystore key on the device).

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::host::host;

pub const PLAYBACK: &str = "playback";
pub const WEB: &str = "web";

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("The device could not store this sign-in. It lasts until the app closes.")]
    Unavailable,
    #[error("The sign-in changed while it was being stored.")]
    Stale,
}

pub enum Grant {
    Web(crate::auth::StoredToken),
}

pub fn save<T: Serialize>(name: &str, value: &T) -> Result<(), Error> {
    let bytes = serde_json::to_vec(value).map_err(|_| Error::Unavailable)?;
    host()
        .is_some_and(|host| host.secret_save(name, &bytes))
        .then_some(())
        .ok_or(Error::Unavailable)
}

pub fn load<T: DeserializeOwned>(name: &str) -> Option<T> {
    serde_json::from_slice(&host()?.secret_load(name)?).ok()
}

pub fn delete(name: &str) {
    if let Some(host) = host() {
        host.secret_delete(name);
    }
}

/// Ties a grant to the sign-in it came from: after a sign-out, a refresh
/// still on its way may neither be used nor written back.
#[derive(Clone)]
pub struct Lease {
    current: Arc<AtomicU64>,
    generation: u64,
}

impl Lease {
    pub fn next(current: &Arc<AtomicU64>) -> Self {
        Self {
            generation: current.fetch_add(1, Ordering::SeqCst) + 1,
            current: Arc::clone(current),
        }
    }

    pub fn current(&self) -> bool {
        self.current.load(Ordering::SeqCst) == self.generation
    }

    pub fn save(&self, grant: Grant) -> impl Future<Output = Result<(), Error>> + Send + 'static {
        let lease = self.clone();
        async move {
            tokio::task::spawn_blocking(move || {
                if !lease.current() {
                    return Err(Error::Stale);
                }
                let Grant::Web(token) = grant;
                save(WEB, &token)?;
                if !lease.current() {
                    delete(WEB);
                    return Err(Error::Stale);
                }
                Ok(())
            })
            .await
            .unwrap_or(Err(Error::Unavailable))
        }
    }
}
