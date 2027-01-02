//! Signing in by QR code: Spotify's device authorization, as other TV apps
//! use. The TV shows a code, the listener approves it on a phone, and the TV
//! learns of it by asking. Nobody types a password here.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::auth::{PLAYBACK_CLIENT_ID, PLAYBACK_SCOPES};

const AUTHORIZE_URL: &str = "https://accounts.spotify.com/oauth2/device/authorize";
const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
const GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// No Debug: the device code stands for the sign-in until it is used.
#[derive(Deserialize)]
pub struct Pending {
    device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    #[serde(default)]
    verification_uri_complete: Option<String>,
    #[serde(default = "default_expiry")]
    pub expires_in: u64,
    #[serde(default = "default_interval")]
    interval: u64,
}

fn default_expiry() -> u64 {
    600
}

fn default_interval() -> u64 {
    5
}

impl Pending {
    /// The page to open, with the code filled in where Spotify gives that.
    pub fn url(&self) -> &str {
        self.verification_uri_complete
            .as_deref()
            .unwrap_or(&self.verification_uri)
    }
}

/// What one poll says.
#[derive(Debug, PartialEq)]
pub enum Answer {
    Approved(String),
    Waiting,
    /// Ask less often.
    SlowDown,
    Declined,
    Expired,
}

pub fn read_answer(body: &str) -> Answer {
    let body: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    if let Some(token) = body["access_token"].as_str() {
        return Answer::Approved(token.to_owned());
    }
    match body["error"].as_str() {
        Some("slow_down") => Answer::SlowDown,
        Some("access_denied") => Answer::Declined,
        Some("expired_token" | "invalid_grant" | "invalid_request") => Answer::Expired,
        // Also an answer that is no answer, such as a gateway's error page.
        _ => Answer::Waiting,
    }
}

pub async fn begin(http: &reqwest::Client) -> Result<Pending> {
    let scopes = PLAYBACK_SCOPES.join(" ");
    let response = http
        .post(AUTHORIZE_URL)
        .form(&[
            ("client_id", PLAYBACK_CLIENT_ID),
            ("scope", scopes.as_str()),
        ])
        .send()
        .await
        .context("Can't reach Spotify for a sign-in code.")?;
    if !response.status().is_success() {
        bail!("Spotify gave no sign-in code ({}).", response.status());
    }
    response
        .json()
        .await
        .context("Spotify's sign-in code was unreadable.")
}

/// Waits until the code is approved, declined or too old. The access token
/// it gives is exchanged for a lasting credential by the first connection.
pub async fn wait(http: &reqwest::Client, pending: &Pending) -> Result<String> {
    let mut interval = pending.interval.max(1);
    let poll = async {
        loop {
            tokio::time::sleep(Duration::from_secs(interval)).await;
            let form = [
                ("client_id", PLAYBACK_CLIENT_ID),
                ("grant_type", GRANT),
                ("device_code", pending.device_code.as_str()),
            ];
            // A dropped connection is no reason to throw the code away.
            let Ok(response) = http.post(TOKEN_URL).form(&form).send().await else {
                continue;
            };
            match read_answer(&response.text().await.unwrap_or_default()) {
                Answer::Approved(token) => return Ok(token),
                Answer::Waiting => {}
                Answer::SlowDown => interval += 5,
                Answer::Declined => bail!("The sign-in was declined on your phone."),
                Answer::Expired => bail!("expired"),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(pending.expires_in), poll)
        .await
        .context("expired")?
}
