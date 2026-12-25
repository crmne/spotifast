//! Speakers Spotify will not let the Web API control, Sonos above all.
//!
//! Spotify marks some Connect devices as restricted: the Web API refuses
//! every player command aimed at one ("Restriction violated"), even while it
//! plays from this account, and leaves it out of `/me/player/devices`.
//! Spotify's own apps steer those devices over the Connect state service
//! instead, the one librespot's session already speaks: a transfer, and
//! player commands sent from this device to that one. Those work here too, so
//! commands for a restricted device take that route.
//!
//! A Sonos does not appear in the device list while idle, so it is found by
//! its ZeroConf endpoint (`/spotifyzc` on port 1400) and offered from there.
//! It asks for an OAuth authorization code rather than librespot's login
//! blob. No credential is sent to its HTTP receiver: the existing session
//! transfers and controls playback through Spotify instead.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use librespot_core::http_client::HttpClientError;
use librespot_core::session::Session;
use serde_json::{Value, json};

use crate::api::client::PlayRequest;
use crate::api::models::Device;
use crate::backend::RemoteAction;

const PORT: u16 = 1400;
const ZEROCONF_PATH: &str = "/spotifyzc";

/// A Sonos player known by its Spotify Connect device id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Speaker {
    pub device_id: String,
    pub name: String,
    pub address: IpAddr,
}

#[derive(Default)]
struct Known {
    speakers: HashMap<String, Speaker>,
    /// Devices Spotify reported as restricted.
    restricted: HashSet<String>,
    /// The device Spotify last reported as playing, when it is restricted.
    active_restricted: Option<String>,
    playback_seq: Option<u64>,
    /// The device the Connect cluster named as playing when each playback
    /// poll still unanswered went out.
    polls_sent: HashMap<u64, Option<String>>,
}

/// Receiver identities and queue writes belong to one signed-in backend.
#[derive(Default)]
pub struct Controller {
    known: Mutex<Known>,
    queue_writes: tokio::sync::Mutex<()>,
    /// Skips to a Next up row, and Next and Previous, reach the device in
    /// the order they were asked for: a second click's skip follows the
    /// first one's, and a Next pressed after a click follows its skip.
    queue_skips: tokio::sync::Mutex<()>,
    /// The songs started on other devices so far. See [`Place`].
    starts: AtomicU64,
}

/// The place of one request among the songs started on other devices. A
/// skip to a Next up row asked for before a song was started gives way to
/// it: the Nexts it has left would skip away from the new song.
pub struct Place {
    pub controller: Arc<Controller>,
    starts: u64,
}

impl Place {
    /// Whether a song was started after this request was made.
    pub fn overtaken(&self) -> bool {
        self.controller.starts.load(Ordering::SeqCst) != self.starts
    }

    /// Sends the `count` commands of a skip in turn, each once the one
    /// before it is answered, until one fails or a song is started. Returns
    /// how many the device took.
    pub async fn step_down<F, Fut, E>(&self, count: usize, mut send: F) -> (usize, Result<(), E>)
    where
        F: FnMut(usize) -> Fut,
        Fut: std::future::Future<Output = Result<(), E>>,
    {
        for sent in 0..count {
            if self.overtaken() {
                return (sent, Ok(()));
            }
            if let Err(error) = send(sent).await {
                return (sent, Err(error));
            }
        }
        (count, Ok(()))
    }
}

impl Controller {
    fn known(&self) -> std::sync::MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Remembers the Sonos players among resolved receivers.
    pub fn remember(&self, receivers: &[crate::zeroconf::Receiver]) {
        let mut known = self.known();
        known.speakers = receivers
            .iter()
            .filter(|receiver| is_sonos(receiver))
            .filter_map(|receiver| {
                let id = receiver.device_id.as_ref()?;
                Some((
                    id.clone(),
                    Speaker {
                        device_id: id.clone(),
                        name: receiver.name.clone(),
                        address: receiver.address,
                    },
                ))
            })
            .collect();
    }

    /// The Sonos player behind a Connect device id, if it is one.
    pub fn speaker(&self, device_id: &str) -> Option<Speaker> {
        self.known().speakers.get(device_id).cloned()
    }

    /// Notes which devices Spotify reports as restricted.
    pub fn observe_devices(&self, devices: &[Device]) {
        let mut known = self.known();
        for device in devices.iter().filter(|device| device.is_restricted) {
            if let Some(id) = &device.id {
                known.restricted.insert(id.clone());
            }
        }
    }

    /// Notes a device the Web API refused as restricted without having
    /// reported it as such.
    pub fn mark_restricted(&self, device_id: &str) {
        self.known().restricted.insert(device_id.to_string());
    }

    /// Notes the device Spotify's Connect cluster names as playing as a
    /// playback poll goes out.
    pub fn poll_sent(&self, seq: u64, playing: Option<String>) {
        self.known().polls_sent.insert(seq, playing);
    }

    /// Forgets a playback poll that failed.
    pub fn poll_failed(&self, seq: u64) {
        self.known().polls_sent.remove(&seq);
    }

    /// Updates the active restricted device, ignoring older playback polls.
    /// The Web API reports a Sonos without its id, so `playing`, the device
    /// Spotify's Connect cluster names as playing, stands in for a missing
    /// one if the cluster named it as the poll went out too.
    pub fn observe_playing(&self, seq: u64, device: Option<&Device>, playing: Option<String>) {
        let mut known = self.known();
        // Older polls' answers are ignored from here on.
        let sent_with = known.polls_sent.remove(&seq).flatten();
        known.polls_sent.retain(|&sent, _| sent > seq);
        if known.playback_seq.is_some_and(|latest| seq < latest) {
            return;
        }
        known.playback_seq = Some(seq);
        // Playback may have moved while the poll was out, and its answer
        // then describes another device than the cluster names now.
        let playing = playing.filter(|now| sent_with.as_ref() == Some(now));
        // Spotify does not always flag a Sonos as restricted, and a device
        // without an id cannot be named in a Web API command either.
        known.active_restricted = device
            .filter(|device| device.is_restricted || device.id.is_none())
            .and_then(|device| device.id.clone().or(playing));
        if let Some(id) = known.active_restricted.clone() {
            known.restricted.insert(id);
        }
    }

    /// An explicit target takes precedence over the last active device.
    pub fn restricted_target(&self, device_id: Option<&str>) -> Option<String> {
        let known = self.known();
        match device_id {
            Some(id) if known.restricted.contains(id) || known.speakers.contains_key(id) => {
                Some(id.to_string())
            }
            Some(_) => None,
            None => known.active_restricted.clone(),
        }
    }

    /// The restricted device a command goes to. One naming no device goes
    /// to the device Spotify's Connect cluster names as playing, `playing`,
    /// which is current where the last playback poll may not be.
    pub fn command_target(&self, device: Option<&str>, playing: Option<&str>) -> Option<String> {
        match device {
            None if playing.is_some() => self.restricted_target(playing),
            _ => self.restricted_target(device),
        }
    }

    /// Gives a request its place, as it is asked for. One that starts a
    /// song ends the skips asked for before it.
    pub fn place(self: &Arc<Self>, starts_song: bool) -> Place {
        let started = u64::from(starts_song);
        Place {
            controller: Arc::clone(self),
            starts: self.starts.fetch_add(started, Ordering::SeqCst) + started,
        }
    }

    /// Holds skips to a Next up row to one at a time, in the order asked.
    pub async fn queue_skip_turn(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.queue_skips.lock().await
    }

    /// The turn a Next, a Previous or a new play takes among skips to a
    /// Next up row. Sent while such a skip waits, a Next would reach the
    /// device first, and the skip, which names its row, would then undo it.
    /// A new play waits only for the one Next already sent: the rest of
    /// that skip gives way to it (see [`Place`]). Other actions leave the
    /// place in the queue alone and need no turn.
    pub async fn command_turn(
        &self,
        action: RemoteAction,
    ) -> Option<tokio::sync::MutexGuard<'_, ()>> {
        match action {
            RemoteAction::Next | RemoteAction::Previous | RemoteAction::Play => {
                Some(self.queue_skips.lock().await)
            }
            _ => None,
        }
    }
}

/// Whether a ZeroConf receiver is a Sonos player.
pub fn is_sonos(receiver: &crate::zeroconf::Receiver) -> bool {
    receiver.port == PORT
        && receiver.path.trim_matches('/') == ZEROCONF_PATH.trim_start_matches('/')
}

/// A device row for a Sonos receiver, which Spotify does not list while idle.
pub fn device_row(receiver: &crate::zeroconf::Receiver, active: bool) -> Option<Device> {
    if !is_sonos(receiver) {
        return None;
    }
    Some(Device {
        id: Some(receiver.device_id.clone().filter(|id| !id.is_empty())?),
        name: receiver.name.clone(),
        is_active: active,
        is_restricted: false,
        volume_percent: None,
        supports_volume: Some(true),
        kind: "speaker".into(),
    })
}

/// The Connect state service's player command for a remote action.
pub fn command_body(
    action: RemoteAction,
    play: Option<&PlayRequest>,
    position_ms: u32,
    flag: bool,
    repeat: &str,
) -> Option<Value> {
    let command = match action {
        RemoteAction::Play => match play {
            None => json!({ "endpoint": "resume" }),
            Some(request) => play_command(request),
        },
        RemoteAction::Pause => json!({ "endpoint": "pause" }),
        RemoteAction::Next => json!({ "endpoint": "skip_next" }),
        RemoteAction::Previous => json!({ "endpoint": "skip_prev" }),
        RemoteAction::Seek => json!({ "endpoint": "seek_to", "value": position_ms }),
        RemoteAction::Shuffle => json!({ "endpoint": "set_shuffling_context", "value": flag }),
        RemoteAction::Repeat => json!({
            "endpoint": "set_options",
            "repeating_context": repeat != "off",
            "repeating_track": repeat == "track",
        }),
        // Volume has its own endpoint, see `set_volume`.
        RemoteAction::Volume { .. } => return None,
    };
    Some(json!({ "command": command }))
}

/// A skip to one row of the device's Next up. Spotify's own apps name the
/// row in the skip, where one skip per row above it would have the device
/// start every song on the way, and a second click would count its rows in
/// a list still moving. The row's uid tells copies of a song apart; without
/// one the song alone is named, and the device goes to its first copy.
pub fn skip_to_body(uri: &str, uid: Option<&str>) -> Value {
    let mut track = json!({ "uri": uri });
    if let Some(uid) = uid.filter(|uid| !uid.is_empty()) {
        track["uid"] = json!(uid);
    }
    json!({ "command": { "endpoint": "skip_next", "track": track } })
}

/// The commands that take the device to a row of its Next up, the
/// `occurrence`th copy (from 0) of `uri`, `skips` rows down: one skip that
/// names the row. The song alone names its first copy, so a later copy
/// that no uid tells apart is reached by a Next per row instead.
pub fn skip_to_commands(
    uri: &str,
    uid: Option<&str>,
    occurrence: usize,
    skips: usize,
) -> Vec<Value> {
    if occurrence == 0 || uid.is_some_and(|uid| !uid.is_empty()) {
        return vec![skip_to_body(uri, uid)];
    }
    let next = json!({ "command": { "endpoint": "skip_next" } });
    vec![next; skips.max(1)]
}

/// Keeps a Spotify context intact or builds an ordered page for explicit tracks.
fn play_command(request: &PlayRequest) -> Value {
    let single = request
        .context_uri
        .as_deref()
        .filter(|uri| matches!(crate::util::uri_kind(uri), Some("track" | "episode")));
    let context = match (single, &request.context_uri) {
        (None, Some(uri)) => {
            json!({ "uri": uri, "url": format!("context://{uri}"), "metadata": {} })
        }
        _ => {
            let uris: Vec<&str> = match single {
                Some(uri) => vec![request.offset_uri.as_deref().unwrap_or(uri)],
                None => request.uris.iter().map(String::as_str).collect(),
            };
            let tracks: Vec<Value> = uris.iter().map(|uri| json!({ "uri": uri })).collect();
            json!({ "uri": "", "url": "", "pages": [{ "tracks": tracks }], "metadata": {} })
        }
    };
    let mut skip_to = serde_json::Map::new();
    if single.is_none() {
        if let Some(uri) = &request.offset_uri {
            skip_to.insert("track_uri".into(), json!(uri));
        } else if let Some(index) = request.offset_position {
            skip_to.insert("track_index".into(), json!(index));
        }
    }
    let mut options = json!({
        "license": "on-demand",
        "skip_to": Value::Object(skip_to),
        "player_options_override": {},
    });
    if request.position_ms > 0 {
        options["seek_to"] = json!(request.position_ms);
    }
    json!({
        "endpoint": "play",
        "context": context,
        "play_origin": { "feature_identifier": "spotifast" },
        "options": options,
    })
}

fn failure(error: impl std::fmt::Display) -> crate::api::client::ApiError {
    crate::api::client::ApiError::Network(error.to_string())
}

/// Sends a player command to a restricted device over the session.
pub async fn command(
    session: &Session,
    to: &str,
    body: &Value,
) -> Result<(), crate::api::client::ApiError> {
    send_command(session, to, body).await.map_err(failure)
}

/// Whether the device clearly refused a skip that names its row, so the
/// same skip may go again as one Next per row. A failure without such an
/// answer, a timeout or a lost reply, can come after the device moved.
fn skip_refused(error: &librespot_core::Error) -> bool {
    matches!(
        error.error.downcast_ref::<HttpClientError>(),
        Some(HttpClientError::StatusCode(status))
            if matches!(status.as_u16(), 400 | 403 | 404 | 405 | 422 | 501)
    )
}

/// Sends a skip that names its row. `Ok(false)` when the device clearly
/// refused it (see `skip_refused`).
pub async fn named_skip(
    session: &Session,
    to: &str,
    body: &Value,
) -> Result<bool, crate::api::client::ApiError> {
    match send_command(session, to, body).await {
        Ok(()) => Ok(true),
        Err(error) if skip_refused(&error) => Ok(false),
        Err(error) => Err(failure(error)),
    }
}

async fn send_command(
    session: &Session,
    to: &str,
    body: &Value,
) -> Result<(), librespot_core::Error> {
    let path = format!(
        "/connect-state/v1/player/command/from/{}/to/{to}",
        session.device_id()
    );
    session
        .spclient()
        .request(
            &reqwest::Method::POST,
            &path,
            None,
            Some(body.to_string().as_bytes()),
        )
        .await
        .map(drop)
}

/// Sets a restricted device's volume over the session.
pub async fn set_volume(
    session: &Session,
    to: &str,
    percent: u8,
) -> Result<(), crate::api::client::ApiError> {
    let path = format!(
        "/connect-state/v1/connect/volume/from/{}/to/{to}",
        session.device_id()
    );
    let volume = u32::from(percent.min(100)) * 65535 / 100;
    session
        .spclient()
        .request(
            &reqwest::Method::PUT,
            &path,
            None,
            Some(json!({ "volume": volume }).to_string().as_bytes()),
        )
        .await
        .map(drop)
        .map_err(failure)
}

impl Controller {
    /// Moves playback to a restricted device through Spotify Connect.
    pub async fn transfer(
        &self,
        session: &Session,
        to: &str,
    ) -> Result<(), crate::api::client::ApiError> {
        let spclient = session.spclient();
        // `to` as the source too means "from whichever device is active".
        match spclient.transfer(to, to, None).await {
            Ok(_) => Ok(()),
            Err(first) => {
                log::debug!("Connect transfer from the active device failed: {first}");
                spclient
                    .transfer(session.device_id(), to, None)
                    .await
                    .map(drop)
                    .map_err(failure)
            }
        }
    }

    /// Serializes complete batches with individual additions, as the Web API does.
    pub async fn add_to_queue(
        &self,
        session: &Session,
        to: &str,
        uris: &[String],
    ) -> (usize, Result<(), crate::api::client::ApiError>) {
        self.append_many(uris, |uri| async move {
            command(
                session,
                to,
                &json!({
                    "command": { "endpoint": "add_to_queue", "track": { "uri": uri } }
                }),
            )
            .await
        })
        .await
    }

    /// Locks the whole batch and reports only the prefix accepted before a failure.
    async fn append_many<F, Fut>(
        &self,
        uris: &[String],
        mut append: F,
    ) -> (usize, Result<(), crate::api::client::ApiError>)
    where
        F: FnMut(String) -> Fut,
        Fut: std::future::Future<Output = Result<(), crate::api::client::ApiError>>,
    {
        let _write = self.queue_writes.lock().await;
        for (added, uri) in uris.iter().enumerate() {
            if let Err(error) = append(uri.clone()).await {
                return (added, Err(error));
            }
        }
        (uris.len(), Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receiver(port: u16, path: &str) -> crate::zeroconf::Receiver {
        crate::zeroconf::Receiver {
            name: "Sonos Move".into(),
            device_id: Some("d0c4".into()),
            address: "192.168.2.47".parse().unwrap(),
            port,
            path: path.into(),
            cast: false,
        }
    }

    /// A named skip goes again as one Next per row only after a clear
    /// refusal: after a timeout or a server error the device may have moved.
    #[test]
    fn only_a_definitive_skip_rejection_allows_plain_nexts() {
        for status in [400, 403, 404, 408, 429, 500, 502, 504] {
            let error =
                HttpClientError::StatusCode(http::StatusCode::from_u16(status).unwrap()).into();
            assert_eq!(skip_refused(&error), matches!(status, 400 | 403 | 404));
        }
        assert!(!skip_refused(&librespot_core::Error::not_found("no reply")));
    }

    #[test]
    fn recognises_sonos_receivers_by_their_endpoint() {
        assert!(is_sonos(&receiver(1400, "/spotifyzc")));
        assert!(is_sonos(&receiver(1400, "spotifyzc/")));
        assert!(!is_sonos(&receiver(80, "/spotifyzc")));
        assert!(!is_sonos(&receiver(1400, "/zc")));
    }

    #[test]
    fn a_playlist_starts_at_the_named_song() {
        let request = PlayRequest::context("spotify:playlist:abc").starting_at_index(2);
        let body = command_body(RemoteAction::Play, Some(&request), 0, false, "").unwrap();
        let command = &body["command"];
        assert_eq!(command["endpoint"], "play");
        assert_eq!(command["context"]["uri"], "spotify:playlist:abc");
        assert_eq!(command["context"]["url"], "context://spotify:playlist:abc");
        assert_eq!(command["options"]["skip_to"]["track_index"], 2);
    }

    #[test]
    fn a_lone_track_plays_as_a_one_page_context() {
        let request = PlayRequest::context("spotify:track:t1");
        let body = command_body(RemoteAction::Play, Some(&request), 0, false, "").unwrap();
        let tracks = &body["command"]["context"]["pages"][0]["tracks"];
        assert_eq!(tracks[0]["uri"], "spotify:track:t1");
        assert!(
            body["command"]["options"]["skip_to"]
                .as_object()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn play_without_a_request_resumes() {
        let body = command_body(RemoteAction::Play, None, 0, false, "").unwrap();
        assert_eq!(body["command"]["endpoint"], "resume");
        assert!(command_body(RemoteAction::Volume { request: 1 }, None, 0, false, "").is_none());
    }

    /// A Next up click on a restricted device is one skip that names its
    /// row, not a skip for every row above it.
    #[test]
    fn a_skip_to_a_queue_row_names_the_row() {
        let body = skip_to_body("spotify:track:c", Some("u3"));
        let command = &body["command"];
        assert_eq!(command["endpoint"], "skip_next");
        assert_eq!(command["track"]["uri"], "spotify:track:c");
        assert_eq!(command["track"]["uid"], "u3");

        let song_alone = json!({ "uri": "spotify:track:c" });
        let unknown = skip_to_body("spotify:track:c", None);
        assert_eq!(unknown["command"]["track"], song_alone);
        let empty = skip_to_body("spotify:track:c", Some(""));
        assert_eq!(empty["command"]["track"], song_alone);
    }

    /// Naming the song alone takes the device to its first copy. A later
    /// copy that no uid tells apart is reached by a Next per row instead.
    #[test]
    fn a_later_copy_without_a_uid_is_reached_by_counted_skips() {
        let c = "spotify:track:c";
        let named = skip_to_body(c, Some("u3"));
        assert_eq!(skip_to_commands(c, Some("u3"), 1, 3), vec![named]);
        let first = skip_to_body(c, None);
        assert_eq!(skip_to_commands(c, None, 0, 2), vec![first]);
        let next = command_body(RemoteAction::Next, None, 0, false, "").unwrap();
        assert_eq!(skip_to_commands(c, None, 1, 3), vec![next.clone(); 3]);
        assert_eq!(skip_to_commands(c, Some(""), 1, 3), vec![next; 3]);
    }

    /// A Next, a Previous or a new play asked for while a skip to a Next up
    /// row waits for its answer goes after it, not ahead of it.
    #[test]
    fn a_next_waits_for_a_skip_to_a_queue_row() {
        use futures_util::FutureExt as _;
        let controller = Controller::default();
        let skip = controller.queue_skip_turn().now_or_never();
        assert!(skip.is_some(), "no skip waits yet");
        for action in [
            RemoteAction::Next,
            RemoteAction::Previous,
            RemoteAction::Play,
        ] {
            let turn = controller.command_turn(action).now_or_never();
            assert!(turn.is_none(), "it waits for the skip");
        }
        let pause = controller.command_turn(RemoteAction::Pause).now_or_never();
        assert!(matches!(pause, Some(None)), "a pause needs no turn");
        drop(skip);
        let next = controller.command_turn(RemoteAction::Next).now_or_never();
        assert!(matches!(next, Some(Some(_))));
    }

    /// A song started while a skip still has Nexts to send ends that skip,
    /// also when the skip still waits its turn. One asked for after the
    /// song goes ahead, and a Next leaves a skip alone.
    #[tokio::test]
    async fn a_song_started_during_a_skip_cancels_the_skips_left() {
        let controller = Arc::new(Controller::default());
        let skip = controller.place(false);
        let waiting = controller.place(false);
        let (sent, result) = skip
            .step_down(5, |at| {
                if at == 1 {
                    controller.place(true);
                }
                std::future::ready(Ok::<(), ()>(()))
            })
            .await;
        assert_eq!((sent, result), (2, Ok(())), "the Next on its way ends");
        assert!(waiting.overtaken());

        let later = controller.place(false);
        controller.place(false);
        let refused = |at| std::future::ready(if at < 2 { Ok(()) } else { Err(()) });
        assert_eq!(later.step_down(2, refused).await, (2, Ok(())));
        assert_eq!(later.step_down(5, refused).await, (2, Err(())));
    }

    #[test]
    fn a_device_the_web_api_refused_takes_the_connect_route() {
        let controller = Controller::default();
        assert_eq!(controller.restricted_target(Some("move")), None);
        controller.mark_restricted("move");
        assert_eq!(
            controller.restricted_target(Some("move")).as_deref(),
            Some("move")
        );
    }

    #[test]
    fn commands_find_the_restricted_device_that_plays() {
        let controller = Controller::default();
        let device = Device {
            id: Some("restricted-one".into()),
            is_restricted: true,
            ..Device::default()
        };
        controller.observe_playing(2, Some(&device), None);
        assert_eq!(
            controller.restricted_target(None).as_deref(),
            Some("restricted-one")
        );
        assert_eq!(
            controller
                .restricted_target(Some("restricted-one"))
                .as_deref(),
            Some("restricted-one")
        );
        assert_eq!(controller.restricted_target(Some("someone-else")), None);
        controller.observe_playing(1, None, None);
        assert_eq!(
            controller.restricted_target(None).as_deref(),
            Some("restricted-one")
        );
        controller.observe_playing(3, None, None);
        assert_eq!(controller.restricted_target(None), None);
    }

    /// The Web API reports a Sonos the phone started without an id; the
    /// Connect cluster has it.
    #[test]
    fn commands_reach_a_sonos_the_web_api_reports_without_an_id() {
        let controller = Controller::default();
        let sonos = Device {
            id: None,
            is_restricted: true,
            volume_percent: Some(30),
            ..Device::default()
        };
        controller.observe_playing(1, Some(&sonos), None);
        assert_eq!(controller.command_target(None, None), None);
        controller.poll_sent(2, Some("d0c4".into()));
        controller.observe_playing(2, Some(&sonos), Some("d0c4".into()));
        assert_eq!(
            controller.command_target(None, Some("d0c4")).as_deref(),
            Some("d0c4")
        );
        assert_eq!(
            controller.command_target(None, None).as_deref(),
            Some("d0c4")
        );
        // Playback moved to the phone, which takes Web API commands.
        assert_eq!(controller.command_target(None, Some("phone")), None);
        assert_eq!(
            controller
                .command_target(Some("d0c4"), Some("phone"))
                .as_deref(),
            Some("d0c4")
        );

        // Playback moved to the phone while a poll was out. Its answer still
        // names the Sonos, which the phone does not stand in for.
        let controller = Controller::default();
        controller.poll_sent(1, Some("d0c4".into()));
        controller.observe_playing(1, Some(&sonos), Some("phone".into()));
        assert_eq!(controller.command_target(None, None), None);
        assert_eq!(controller.command_target(None, Some("phone")), None);

        // Reported without an id but not flagged as restricted.
        let controller = Controller::default();
        let unflagged = Device {
            is_restricted: false,
            ..sonos
        };
        controller.poll_sent(1, Some("d0c4".into()));
        controller.observe_playing(1, Some(&unflagged), Some("d0c4".into()));
        assert_eq!(
            controller.command_target(None, None).as_deref(),
            Some("d0c4")
        );
    }

    /// Polls leave nothing behind once answered, or once they fail.
    #[test]
    fn finished_playback_polls_are_forgotten() {
        let controller = Controller::default();
        controller.poll_sent(1, Some("d0c4".into()));
        controller.poll_sent(2, None);
        controller.poll_sent(3, None);
        controller.poll_failed(1);
        assert_eq!(controller.known().polls_sent.len(), 2);
        controller.observe_playing(3, None, None);
        assert!(controller.known().polls_sent.is_empty());
    }

    /// A refusal before any playback poll marks the cluster's device.
    #[test]
    fn a_refused_command_naming_no_device_finds_the_playing_one() {
        let controller = Controller::default();
        assert_eq!(controller.command_target(None, Some("d0c4")), None);
        controller.mark_restricted("d0c4");
        assert_eq!(
            controller.command_target(None, Some("d0c4")).as_deref(),
            Some("d0c4")
        );
    }

    #[test]
    fn discovery_updates_addresses_and_only_offers_resolved_identities() {
        let controller = Controller::default();
        let mut found = receiver(1400, "/spotifyzc");
        controller.remember(std::slice::from_ref(&found));
        found.address = "192.168.2.48".parse().unwrap();
        controller.remember(std::slice::from_ref(&found));
        assert_eq!(controller.speaker("d0c4").unwrap().address, found.address);
        assert_eq!(device_row(&found, false).unwrap().id, found.device_id);
        found.device_id = None;
        assert!(device_row(&found, false).is_none());
        controller.remember(&[]);
        assert_eq!(controller.restricted_target(Some("d0c4")), None);
    }

    #[test]
    fn filtered_tracks_preserve_duplicates_offsets_and_resume_position() {
        let mut request = PlayRequest::tracks(vec![
            "spotify:track:a".into(),
            "spotify:track:b".into(),
            "spotify:track:a".into(),
        ]);
        request.offset_position = Some(2);
        request.position_ms = 12_345;
        let body = command_body(RemoteAction::Play, Some(&request), 0, false, "").unwrap();
        let command = &body["command"];
        assert_eq!(
            command["context"]["pages"][0]["tracks"],
            json!([
                {"uri": "spotify:track:a"}, {"uri": "spotify:track:b"}, {"uri": "spotify:track:a"}
            ])
        );
        assert_eq!(command["options"]["skip_to"]["track_index"], 2);
        assert_eq!(command["options"]["seek_to"], 12_345);
    }

    #[tokio::test]
    async fn queue_batches_keep_order_and_duplicates_and_stop_at_a_failed_write() {
        let controller = Controller::default();
        let uris = vec!["a".to_string(), "b".to_string(), "a".to_string()];
        for fail in [false, true] {
            let mut written = Vec::new();
            let (added, result) = controller
                .append_many(&uris, |uri| {
                    written.push(uri);
                    std::future::ready(if fail && written.len() == 2 {
                        Err(crate::api::client::ApiError::Network(
                            "test-only refusal".into(),
                        ))
                    } else {
                        Ok(())
                    })
                })
                .await;
            assert_eq!(added, if fail { 1 } else { 3 });
            assert_eq!(result.is_err(), fail);
            assert_eq!(
                written,
                if fail {
                    uris[..2].to_vec()
                } else {
                    uris.clone()
                }
            );
        }
    }

    #[tokio::test]
    async fn an_individual_queue_add_waits_for_the_whole_album() {
        let controller = Controller::default();
        let written = Mutex::new(Vec::new());
        let first = tokio::sync::Notify::new();
        let album = vec!["a".to_string(), "b".to_string(), "a".to_string()];
        let later = vec!["later".to_string()];
        let (batch, single) = tokio::join!(
            controller.append_many(&album, |uri| {
                written.lock().unwrap().push(uri);
                first.notify_one();
                async {
                    tokio::task::yield_now().await;
                    Ok(())
                }
            }),
            async {
                first.notified().await;
                controller
                    .append_many(&later, |uri| {
                        written.lock().unwrap().push(uri);
                        std::future::ready(Ok(()))
                    })
                    .await
            }
        );
        assert_eq!(batch.0, 3);
        batch.1.unwrap();
        assert_eq!(single.0, 1);
        single.1.unwrap();
        assert_eq!(*written.lock().unwrap(), ["a", "b", "a", "later"]);
    }
}
