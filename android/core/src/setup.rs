//! Adding a Client ID from a phone: a small page the TV serves on the home
//! network while its setup screen is open, so nobody types 32 characters
//! with a remote.
//!
//! Spotify only sends a sign-in back to a loopback address, which on a phone
//! is the phone. The page asks for that address to be pasted back. Through
//! `adb forward tcp:8989 tcp:8989` the redirect reaches the TV by itself.
//!
//! The page answers only to the code shown on the TV. The Client ID is
//! public by design and the authorization code is useless without the PKCE
//! verifier, which never leaves the TV.

use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use rand::Rng;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::auth::{self, Flow, Grant, StoredToken, WEB_REDIRECT_PORT};
use crate::backend::{Backend, emit};

const LARGEST_REQUEST: usize = 16 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Wrong codes before the page closes; each opening has a new code.
const MOST_GUESSES: u32 = 20;

pub struct Setup {
    pub url: String,
    pub address: String,
    pub code: String,
    task: tokio::task::JoinHandle<()>,
}

struct Page {
    backend: Arc<Backend>,
    code: String,
    flow: Mutex<Option<(Grant, Flow)>>,
    guesses: Mutex<u32>,
}

/// This device's address on the home network. Connecting a UDP socket sends
/// nothing; it only picks the interface.
fn local_ip() -> Option<IpAddr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    Some(socket.local_addr().ok()?.ip()).filter(|ip| !ip.is_unspecified())
}

impl Setup {
    pub async fn start(backend: Arc<Backend>) -> Result<Self> {
        let ip = local_ip().context("Connect this TV to your network first.")?;
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, WEB_REDIRECT_PORT))
            .await
            .map_err(|error| {
                anyhow!("The setup page can't open (port {WEB_REDIRECT_PORT}): {error}")
            })?;
        let code = format!("{:06}", rand::rng().random_range(0..1_000_000));
        let address = format!("{ip}:{WEB_REDIRECT_PORT}");
        let page = Arc::new(Page {
            backend,
            code: code.clone(),
            flow: Mutex::default(),
            guesses: Mutex::default(),
        });
        let task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                if *page.guesses.lock().unwrap_or_else(|p| p.into_inner()) >= MOST_GUESSES {
                    emit("setup", serde_json::json!({"closed": true}));
                    return;
                }
                let page = Arc::clone(&page);
                tokio::spawn(async move {
                    let _ = tokio::time::timeout(Duration::from_secs(60), async {
                        let read = tokio::time::timeout(REQUEST_TIMEOUT, read_request(&mut stream));
                        let Ok(Ok(request)) = read.await else {
                            return;
                        };
                        let response = page.answer(&request).await;
                        let _ = stream.write_all(response.as_bytes()).await;
                        let _ = stream.shutdown().await;
                    })
                    .await;
                });
            }
        });
        Ok(Self {
            url: format!("http://{address}/?k={code}"),
            address,
            code,
            task,
        })
    }

    pub async fn stop(self) {
        self.task.abort();
        // Waiting for it frees the port.
        let _ = self.task.await;
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub fields: Vec<(String, String)>,
}

impl Request {
    fn field(&self, name: &str) -> &str {
        self.fields
            .iter()
            .find(|(key, _)| key == name)
            .map_or("", |(_, value)| value.trim())
    }
}

/// Reads one request: its line, and a form body when it has one.
pub async fn read_request(stream: &mut (impl AsyncRead + Unpin)) -> Result<Request> {
    let mut bytes = Vec::new();
    let head = loop {
        if let Some(end) = bytes.windows(4).position(|four| four == b"\r\n\r\n") {
            break end + 4;
        }
        if bytes.len() > LARGEST_REQUEST {
            bail!("request too large");
        }
        if stream.read_buf(&mut bytes).await? == 0 {
            bail!("request cut short");
        }
    };
    let text = String::from_utf8_lossy(&bytes[..head]).into_owned();
    let mut lines = text.lines();
    let mut line = lines.next().unwrap_or_default().split_whitespace();
    let method = line.next().context("no method")?.to_owned();
    let target = line.next().context("no path")?.to_owned();
    let length = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    if length > LARGEST_REQUEST {
        bail!("request too large");
    }
    while bytes.len() < head + length {
        if stream.read_buf(&mut bytes).await? == 0 {
            bail!("request cut short");
        }
    }
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let body = String::from_utf8_lossy(&bytes[head..head + length]).into_owned();
    Ok(Request {
        method,
        path: path.to_owned(),
        fields: fields(query).into_iter().chain(fields(&body)).collect(),
    })
}

fn fields(text: &str) -> Vec<(String, String)> {
    let decode = |text: &str| {
        let text = text.replace('+', " ");
        urlencoding::decode(&text).map_or(text.clone(), |text| text.into_owned())
    };
    text.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(key), decode(value))
        })
        .collect()
}

/// The authorization code in Spotify's redirect, if it answers `state`.
pub fn code_from(fields: &[(String, String)], state: &str) -> Result<String> {
    let get = |name: &str| {
        let found = fields.iter().find(|(key, _)| key == name);
        found.map(|(_, value)| value.as_str())
    };
    if get("error").is_some() {
        bail!("Spotify didn't approve the sign-in. Try again.");
    }
    if get("state") != Some(state) {
        bail!("That address is from another sign-in. Use the newest one.");
    }
    get("code")
        .filter(|code| !code.is_empty())
        .map(str::to_owned)
        .context("That address has no sign-in in it. Copy all of it.")
}

impl Page {
    async fn answer(&self, request: &Request) -> String {
        // The redirect carries no code of ours; its state is as good.
        if request.method == "GET" && request.path == auth::REDIRECT_PATH {
            return match self.finish(&request.fields).await {
                Ok(()) => respond("200 OK", DONE),
                Err(error) => respond("400 Bad Request", &problem(&error.to_string())),
            };
        }
        if request.path != "/" && !matches!(request.path.as_str(), "/client" | "/finish") {
            return respond("404 Not Found", "");
        }
        if request.field("k") != self.code {
            if !request.field("k").is_empty() {
                *self.guesses.lock().unwrap_or_else(|p| p.into_inner()) += 1;
            }
            return respond("403 Forbidden", ASK_CODE);
        }
        let problem_text = match (request.method.as_str(), request.path.as_str()) {
            ("POST", "/client") => self.begin(request.field("client_id")).await.err(),
            ("POST", "/finish") => {
                let pasted = request.field("address");
                let query = pasted.split_once('?').map_or("", |(_, query)| query);
                match self.finish(&fields(query)).await {
                    Ok(()) => return respond("200 OK", DONE),
                    Err(error) => Some(error),
                }
            }
            _ => None,
        };
        let note = problem_text.map_or(String::new(), |error| problem(&error.to_string()));
        let flow = self.flow.lock().unwrap_or_else(|p| p.into_inner());
        let body = match flow.as_ref() {
            None => format!("{note}{}", self.first_step()),
            Some((_, flow)) => format!("{note}{}", self.second_step(&flow.url)),
        };
        respond("200 OK", &body)
    }

    async fn begin(&self, client_id: &str) -> Result<()> {
        if client_id.is_empty() {
            // "Use another Client ID".
            *self.flow.lock().unwrap_or_else(|p| p.into_inner()) = None;
            return Ok(());
        }
        if !auth::looks_like_client_id(client_id) {
            bail!("A Client ID is 32 letters and digits. Copy it from your app's page.");
        }
        let http = self.backend.http().client().map_err(anyhow::Error::msg)?;
        if auth::client_known(&http, client_id).await == Some(false) {
            bail!("Spotify doesn't know this Client ID. Copy it again.");
        }
        let grant = Grant::personal_web_api(client_id)?;
        let flow = auth::begin(grant.clone());
        *self.flow.lock().unwrap_or_else(|p| p.into_inner()) = Some((grant, flow));
        Ok(())
    }

    async fn finish(&self, fields: &[(String, String)]) -> Result<()> {
        let (grant, flow) = self
            .flow
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .context("Start with your Client ID.")?;
        let code = code_from(fields, &flow.state)?;
        let http = self.backend.http().client().map_err(anyhow::Error::msg)?;
        let response = auth::exchange_code(&http, &grant, &code, &flow.verifier).await?;
        let token = StoredToken::from_response(&grant.client_id, response, None)?;
        self.backend.adopt_web(token).await?;
        emit("setup", serde_json::json!({"done": true}));
        Ok(())
    }

    fn first_step(&self) -> String {
        format!(
            r#"<h1>Connect your Spotify app</h1>
<ol><li>Open the <a href="https://developer.spotify.com/dashboard" target="_blank" rel="noreferrer">Spotify developer dashboard</a> and choose <b>Create app</b>. Any name works. This needs Premium.</li>
<li>Add this redirect URI exactly, and tick <b>Web API</b>:<input readonly onclick="this.select()" value="{}"></li>
<li>Copy the app's <b>Client ID</b> and paste it here.</li></ol>
<form method="post" action="/client"><input type="hidden" name="k" value="{}">
<input name="client_id" placeholder="Client ID" autocomplete="off" autocapitalize="off" required>
<button>Continue</button></form>"#,
            auth::personal_redirect_uri(),
            self.code
        )
    }

    fn second_step(&self, url: &str) -> String {
        format!(
            r#"<h1>Sign in to Spotify</h1>
<p><a class="button" href="{}" target="_blank" rel="noreferrer">Open Spotify sign-in</a></p>
<p>After you approve, your browser shows a page that <b>can't be opened</b>. That is expected. Copy its whole address (it starts with <code>http://127.0.0.1:8989/login</code>) and paste it here.</p>
<form method="post" action="/finish"><input type="hidden" name="k" value="{k}">
<input name="address" placeholder="http://127.0.0.1:8989/login?code=…" autocomplete="off" autocapitalize="off" required>
<button>Finish</button></form>
<form method="post" action="/client"><input type="hidden" name="k" value="{k}"><button class="quiet">Use another Client ID</button></form>"#,
            escape(url),
            k = self.code
        )
    }
}

const DONE: &str = "<h1>All set</h1><p>Your TV is connected. You can close this page.</p>";
const ASK_CODE: &str = r#"<h1>Enter the code on your TV</h1><form method="get" action="/"><input name="k" inputmode="numeric" placeholder="Code" required><button>Continue</button></form>"#;

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn problem(text: &str) -> String {
    format!(r#"<p class="problem">{}</p>"#, escape(text))
}

fn respond(status: &str, body: &str) -> String {
    let page = format!(
        r#"<!DOCTYPE html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Spotifast TV</title>
<style>:root{{color-scheme:dark}}body{{font:17px/1.5 system-ui,sans-serif;background:#121212;color:#eee;max-width:34rem;margin:auto;padding:1.5rem}}h1{{font-size:1.5rem}}a{{color:#1ed760}}li{{margin:.8rem 0}}input{{box-sizing:border-box;width:100%;padding:.8rem;margin:.5rem 0;font-size:1rem;border:1px solid #555;border-radius:.5rem;background:#1e1e1e;color:inherit}}button,.button{{display:block;box-sizing:border-box;width:100%;padding:.9rem;margin:.5rem 0;font-size:1rem;font-weight:600;text-align:center;text-decoration:none;border:0;border-radius:2rem;background:#1ed760;color:#000}}.quiet{{background:none;color:#aaa}}.problem{{background:#5a1d1d;padding:.8rem;border-radius:.5rem}}code{{word-break:break-all}}</style>
<body>{body}</body></html>"#
    );
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{page}",
        page.len()
    )
}
