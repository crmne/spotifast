//! The Android core through its public surface. The shared sources carry
//! their own tests, which run with the desktop app.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{Value, json};
use spotifast_android::host::Host;
use spotifast_android::setup::{Request, code_from, escape, read_request};
use spotifast_android::{auth, backend, credentials, sink};

#[derive(Default)]
struct Fake {
    replies: Mutex<HashMap<i64, Sender<(bool, String)>>>,
    secrets: Mutex<HashMap<String, Vec<u8>>>,
    written: Mutex<Vec<i16>>,
}

impl Host for Fake {
    fn reply(&self, id: i64, ok: bool, body: &str) {
        if let Some(waiting) = self.replies.lock().unwrap().remove(&id) {
            let _ = waiting.send((ok, body.to_owned()));
        }
    }
    fn event(&self, _: &str) {}
    fn secret_save(&self, name: &str, value: &[u8]) -> bool {
        self.secrets
            .lock()
            .unwrap()
            .insert(name.into(), value.into());
        true
    }
    fn secret_load(&self, name: &str) -> Option<Vec<u8>> {
        self.secrets.lock().unwrap().get(name).cloned()
    }
    fn secret_delete(&self, name: &str) {
        self.secrets.lock().unwrap().remove(name);
    }
    fn audio_write(&self, samples: &[i16]) -> bool {
        self.written.lock().unwrap().extend(samples);
        std::thread::sleep(Duration::from_millis(5));
        true
    }
    fn audio_play(&self) {}
    fn audio_pause(&self) {}
    fn audio_flush(&self) {}
}

/// The demo backend behind the fake platform, started once.
fn fake() -> &'static Arc<Fake> {
    static FAKE: OnceLock<Arc<Fake>> = OnceLock::new();
    FAKE.get_or_init(|| {
        let fake = Arc::new(Fake::default());
        spotifast_android::host::install(Arc::clone(&fake) as Arc<dyn Host>);
        let files = std::env::temp_dir().join("spotifast-android-test");
        backend::Backend::start(files.clone(), files, r#"{"demo":true}"#).unwrap();
        fake
    })
}

fn ask(method: &str, args: Value) -> Result<Value, String> {
    static NEXT: Mutex<i64> = Mutex::new(0);
    let id = {
        let mut next = NEXT.lock().unwrap();
        *next += 1;
        *next
    };
    let (sender, receiver): (_, Receiver<(bool, String)>) = channel();
    fake().replies.lock().unwrap().insert(id, sender);
    backend::request(id, method.into(), &args.to_string());
    let (ok, body) = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
    if ok {
        Ok(serde_json::from_str(&body).unwrap())
    } else {
        Err(body)
    }
}

#[test]
fn requests_are_answered_in_the_shape_the_interface_reads() {
    let status = ask("status", json!({})).unwrap();
    assert_eq!(status["paired"], true);
    let songs = ask("library", json!({"kind": "songs"})).unwrap();
    assert_eq!(songs["items"].as_array().unwrap().len(), 50);
    assert_eq!(songs["next"], 50);
    let song = &songs["items"][0];
    for name in [
        "uri",
        "title",
        "subtitle",
        "image",
        "imageLarge",
        "durationMs",
    ] {
        assert!(!song[name].is_null(), "{name}");
    }
    assert!(ask("nonsense", json!({})).is_err());
}

#[test]
fn a_qr_code_is_square() {
    fake();
    let code = ask("qr", json!({"text": "http://192.168.0.2:8989/?k=123456"})).unwrap();
    let width = code["width"].as_u64().unwrap() as usize;
    assert_eq!(code["cells"].as_str().unwrap().len(), width * width);
}

#[test]
fn playing_sends_sound_and_moves_the_analyser() {
    let fake = fake();
    ask(
        "play",
        json!({"uris": ["spotify:track:demo3", "spotify:track:demo4"]}),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(600));
    assert!(
        fake.written
            .lock()
            .unwrap()
            .iter()
            .any(|sample| sample.abs() > 1000)
    );
    let bars = backend::spectrum().expect("the analyser sees sound");
    assert!(bars.iter().any(|bar| *bar > 0.1));
    let queue = ask("queue", json!({})).unwrap();
    assert_eq!(queue["rows"][0]["item"]["uri"], "spotify:track:demo4");
    // Skips combined into one go land as far along as single ones.
    let uris: Vec<_> = (0..9).map(|n| format!("spotify:track:demo{n}")).collect();
    ask("play", json!({"uris": uris})).unwrap();
    ask("command", json!({"name": "next", "value": 3})).unwrap();
    let queue = ask("queue", json!({})).unwrap();
    assert_eq!(queue["rows"][0]["item"]["uri"], "spotify:track:demo4");
}

#[test]
fn a_volume_change_ramps_and_never_wraps() {
    let mut out = Vec::new();
    sink::render(&[2.0; 8], 1.0, 1.0, &mut out);
    assert_eq!(out, [i16::MAX; 8]);
    sink::render(&[-2.0; 2], 1.0, 1.0, &mut out);
    assert_eq!(out, [i16::MIN; 2]);
    sink::render(&[0.5; 200], 0.0, 1.0, &mut out);
    assert_eq!(out[0], 0);
    assert!(out.windows(2).all(|pair| pair[1] - pair[0] < 400));
}

#[test]
fn a_signed_out_grant_is_neither_current_nor_written_back() {
    let fake = fake();
    let generation = Arc::default();
    let old = credentials::Lease::next(&generation);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let grant = || credentials::Grant::Web(auth::StoredToken::default());
    runtime.block_on(old.save(grant())).unwrap();
    assert!(fake.secret_load(credentials::WEB).is_some());
    credentials::delete(credentials::WEB);
    let new = credentials::Lease::next(&generation);
    assert!(!old.current() && new.current());
    assert_eq!(
        runtime.block_on(old.save(grant())),
        Err(credentials::Error::Stale)
    );
    assert!(fake.secret_load(credentials::WEB).is_none());
}

fn read(bytes: &str) -> anyhow::Result<Request> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(read_request(&mut bytes.as_bytes()))
}

#[test]
fn the_setup_page_reads_forms_and_refuses_oversized_ones() {
    let form =
        read("POST /finish?k=1 HTTP/1.1\r\nContent-Length: 27\r\n\r\naddress=http%3A%2F%2Fa%3Fb+")
            .unwrap();
    assert_eq!(
        (form.method.as_str(), form.path.as_str()),
        ("POST", "/finish")
    );
    assert_eq!(
        form.fields,
        [
            ("k".into(), "1".into()),
            ("address".into(), "http://a?b ".into())
        ]
    );
    assert!(read("POST / HTTP/1.1\r\nContent-Length: 999999\r\n\r\n").is_err());
    assert!(read("GET / HTTP/1.1\r\n").is_err());
}

#[test]
fn only_the_matching_redirect_gives_a_code() {
    let fields = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    };
    assert_eq!(
        code_from(&fields(&[("code", "abc"), ("state", "s")]), "s").unwrap(),
        "abc"
    );
    assert!(code_from(&fields(&[("code", "abc"), ("state", "x")]), "s").is_err());
    assert!(code_from(&fields(&[("code", "abc")]), "s").is_err());
    assert!(code_from(&fields(&[("error", "access_denied"), ("state", "s")]), "s").is_err());
}

#[test]
fn text_from_the_network_cannot_become_markup() {
    assert_eq!(
        escape(r#"<a href="x">&"#),
        "&lt;a href=&quot;x&quot;&gt;&amp;"
    );
}

#[test]
fn a_qr_sign_in_waits_until_spotify_decides() {
    use spotifast_android::device_auth::{Answer, read_answer};
    assert_eq!(
        read_answer(r#"{"error":"authorization_pending"}"#),
        Answer::Waiting
    );
    assert_eq!(read_answer("<html>502</html>"), Answer::Waiting);
    assert_eq!(read_answer(r#"{"error":"slow_down"}"#), Answer::SlowDown);
    assert_eq!(
        read_answer(r#"{"error":"access_denied"}"#),
        Answer::Declined
    );
    assert_eq!(read_answer(r#"{"error":"expired_token"}"#), Answer::Expired);
    assert_eq!(
        read_answer(r#"{"access_token":"t"}"#),
        Answer::Approved("t".into())
    );
}
