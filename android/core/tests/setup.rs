//! The Client ID page as a phone sees it. In a file of its own: the backend
//! is one per process, and this one is not the demo.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{Value, json};
use spotifast_android::backend;
use spotifast_android::host::Host;

struct Fake(Mutex<Option<Sender<(bool, String)>>>);

impl Host for Fake {
    fn reply(&self, _: i64, ok: bool, body: &str) {
        let waiting = self.0.lock().unwrap().take();
        waiting.unwrap().send((ok, body.to_owned())).unwrap();
    }
    fn event(&self, _: &str) {}
    fn secret_save(&self, _: &str, _: &[u8]) -> bool {
        true
    }
    fn secret_load(&self, _: &str) -> Option<Vec<u8>> {
        None
    }
    fn secret_delete(&self, _: &str) {}
    fn audio_write(&self, _: &[i16]) -> bool {
        true
    }
    fn audio_play(&self) {}
    fn audio_pause(&self) {}
    fn audio_flush(&self) {}
}

/// The one backend of this process, for one test at a time.
fn start() -> MutexGuard<'static, Arc<Fake>> {
    static FAKE: LazyLock<Mutex<Arc<Fake>>> = LazyLock::new(|| {
        let fake = Arc::new(Fake(Mutex::default()));
        spotifast_android::host::install(Arc::clone(&fake) as Arc<dyn Host>);
        let files = std::env::temp_dir().join("spotifast-android-setup-test");
        backend::Backend::start(files.clone(), files, "{}").unwrap();
        Mutex::new(fake)
    });
    FAKE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn ask(fake: &Fake, method: &str, args: Value) -> (bool, String) {
    let (sender, receiver) = channel();
    *fake.0.lock().unwrap() = Some(sender);
    backend::request(1, method.into(), &args.to_string());
    receiver.recv_timeout(Duration::from_secs(30)).unwrap()
}

fn fetch(request: &str) -> String {
    let mut stream = TcpStream::connect("127.0.0.1:8989").unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

fn get(target: &str) -> String {
    fetch(&format!("GET {target} HTTP/1.1\r\nHost: tv\r\n\r\n"))
}

fn post(target: &str, body: &str) -> String {
    let length = body.len();
    fetch(&format!(
        "POST {target} HTTP/1.1\r\nContent-Length: {length}\r\n\r\n{body}"
    ))
}

#[test]
fn the_page_answers_only_to_the_code_on_the_tv_and_only_while_open() {
    let fake = start();

    // Nobody is signed in, and the interface is told what to do about it.
    let (ok, why) = ask(&fake, "library", json!({"kind": "playlists"}));
    assert!(!ok && why.contains("Pair this TV"), "{why}");

    let (ok, page) = ask(&fake, "setupStart", json!({}));
    assert!(ok, "{page}");
    let page: Value = serde_json::from_str(&page).unwrap();
    let code = page["code"].as_str().unwrap();

    assert!(get("/").starts_with("HTTP/1.1 403"));
    assert!(get("/?k=wrong").starts_with("HTTP/1.1 403"));
    assert!(post("/client", "k=wrong&client_id=x").starts_with("HTTP/1.1 403"));
    assert!(get("/other").starts_with("HTTP/1.1 404"));
    let first = get(&format!("/?k={code}"));
    assert!(first.starts_with("HTTP/1.1 200") && first.contains("http://127.0.0.1:8989/login"));

    let bad = post("/client", &format!("k={code}&client_id=%3Cscript%3E"));
    assert!(bad.contains("32 letters and digits") && !bad.contains("<script>"));
    // A redirect nobody asked for changes nothing.
    assert!(get("/login?code=abc&state=abc").starts_with("HTTP/1.1 400"));

    // Opening it again closes the first page and changes the code.
    let (ok, again) = ask(&fake, "setupStart", json!({}));
    assert!(ok, "{again}");
    let again: Value = serde_json::from_str(&again).unwrap();
    assert_eq!(
        get(&format!("/?k={code}")).starts_with("HTTP/1.1 200"),
        again["code"] == code
    );

    assert!(ask(&fake, "setupStop", json!({})).0);
    assert!(TcpStream::connect("127.0.0.1:8989").is_err());
}

/// Spotify and LRCLIB for real; run by hand with `--ignored`.
#[test]
#[ignore = "needs the internet"]
fn spotify_refuses_an_unknown_client_id_and_offers_a_qr_sign_in_and_lyrics_are_found() {
    let fake = start();
    let (_, page) = ask(&fake, "setupStart", json!({}));
    let page: Value = serde_json::from_str(&page).unwrap();
    let code = page["code"].as_str().unwrap();
    let unknown = post("/client", &format!("k={code}&client_id={}", "0".repeat(32)));
    assert!(unknown.contains("know this Client ID"), "{unknown}");
    let (ok, qr) = ask(&fake, "qrStart", json!({}));
    assert!(ok && qr.contains("https://spotify.com/pair?code="), "{qr}");
    assert!(ask(&fake, "pairStop", json!({})).0);
    let song = json!({
        "uri": "spotify:track:4u7EnebtmKWzUH433cf5Qv", "title": "Bohemian Rhapsody",
        "artist": "Queen", "album": "A Night at the Opera", "durationMs": 354_947,
    });
    let (ok, lyrics) = ask(&fake, "lyrics", song);
    let lyrics: Value = serde_json::from_str(&lyrics).unwrap();
    assert!(ok && lyrics["synced"] == true, "{}", lyrics["source"]);
}

/// Every library read needs this token. On Android it must come under the
/// same identity as the sign-in, which librespot-android.patch sees to.
#[test]
#[ignore = "needs the internet"]
fn spotify_grants_this_platform_a_client_token() {
    let config = librespot_core::SessionConfig::default();
    assert_eq!(
        config.client_id,
        spotifast_android::auth::PLAYBACK_CLIENT_ID
    );
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let session = librespot_core::Session::new(config, None);
        assert!(!session.spclient().client_token().await.unwrap().is_empty());
        // The access point list comes over the same TLS roots.
        assert!(!session.spclient().base_url().await.unwrap().is_empty());
    });
}
