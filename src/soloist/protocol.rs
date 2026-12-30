//! Only commands documented by Spotify's Soloist WebSocket API. Context
//! loads retain their offsets through Spotifast's existing Spotify API path.
use crate::{
    api::{client::ApiError, models::*},
    backend::{ApiRequest, ApiResponse, RemoteAction},
};
use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::Duration,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream,
    tungstenite::{Message, protocol::WebSocketConfig},
};

type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;
pub async fn connect(port: u16) -> Result<Socket> {
    let config = WebSocketConfig::default()
        .max_message_size(Some(4 * 1024 * 1024))
        .max_frame_size(Some(4 * 1024 * 1024));
    let (socket, _) = tokio_tungstenite::connect_async_with_config(
        format!("ws://127.0.0.1:{port}"),
        Some(config),
        false,
    )
    .await?;
    Ok(socket)
}
pub async fn send(socket: &mut Socket, mut body: Value) -> Result<()> {
    body["type"] = json!("command");
    socket.send(Message::Text(body.to_string().into())).await?;
    Ok(())
}
pub async fn send_reconnecting(socket: &mut Socket, port: u16, body: Value) -> Result<bool> {
    if send(socket, body.clone()).await.is_ok() {
        return Ok(false);
    }
    *socket = tokio::time::timeout(Duration::from_secs(5), connect(port))
        .await
        .context("Soloist's local API did not reconnect in time")??;
    send(socket, body).await?;
    Ok(true)
}
pub async fn receive(socket: &mut Socket) -> Result<Value> {
    loop {
        match socket.next().await.context("Soloist disconnected")?? {
            Message::Text(text) => return Ok(serde_json::from_str(&text)?),
            Message::Close(_) => bail!("Soloist disconnected"),
            Message::Ping(_) => socket.flush().await?,
            _ => {}
        }
    }
}

pub async fn receive_reconnecting(socket: &mut Socket, port: u16) -> Result<(Option<Value>, bool)> {
    match receive(socket).await {
        Ok(message) => Ok((Some(message), false)),
        Err(_) => {
            *socket = tokio::time::timeout(Duration::from_secs(5), connect(port))
                .await
                .context("Soloist's local API did not reconnect in time")??;
            Ok((None, true))
        }
    }
}

#[derive(Default)]
struct Endpoint {
    port: Option<u16>,
    device: Option<Device>,
    active: bool,
}
#[derive(Clone, Default)]
pub struct Client {
    endpoint: Arc<RwLock<Endpoint>>,
    /// Soloist acknowledgements have command names, not request IDs.
    serial: Arc<tokio::sync::Mutex<()>>,
    /// How far behind Soloist's position the sound is, in our audio route.
    audio_delay_ms: Arc<AtomicU32>,
    /// The Autoplay setting turned off; on by default, as the setting is.
    no_autoplay: Arc<AtomicBool>,
}
impl Client {
    pub fn bind(&self, device: Option<Device>) {
        self.endpoint
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .device = device;
    }
    pub fn listening(&self, port: Option<u16>) {
        let mut state = self.endpoint.write().unwrap_or_else(|e| e.into_inner());
        state.port = port;
        state.active = false;
    }
    pub fn active(&self, active: bool) {
        self.endpoint
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .active = active;
    }
    /// Lyrics and the clock follow what is heard, not what Soloist has sent.
    pub fn audio_delay(&self, ms: u32) {
        self.audio_delay_ms.store(ms, Ordering::Relaxed);
    }
    /// Follows the Autoplay setting: see `single_song`.
    pub fn set_autoplay(&self, on: bool) {
        self.no_autoplay.store(!on, Ordering::Relaxed);
    }
    fn autoplay(&self) -> bool {
        !self.no_autoplay.load(Ordering::Relaxed)
    }
    pub fn clear(&self) {
        *self.endpoint.write().unwrap_or_else(|e| e.into_inner()) = Endpoint::default();
    }

    /// Answers a request meant for Soloist. A skip or a new play waits for
    /// a queue edit still on its way over Connect, or it would act on the
    /// order from before the edit. `None` when the request takes another
    /// route, which waits for its own turn.
    pub async fn answer(
        &self,
        request: &ApiRequest,
        place: &crate::sonos::Place,
    ) -> Option<ApiResponse> {
        let controller = &place.controller;
        let _turn = match request {
            ApiRequest::SkipTo { device_id, .. } | ApiRequest::ShufflePlay { device_id, .. }
                if self.is_own(device_id.as_deref()) =>
            {
                Some(controller.queue_skip_turn().await)
            }
            ApiRequest::Remote {
                action, device_id, ..
            } if self.is_own(device_id.as_deref()) => controller.command_turn(*action).await,
            _ => None,
        };
        match request {
            ApiRequest::SkipTo {
                device_id, skips, ..
            } => self.skip_down(device_id.as_deref(), *skips, place).await,
            _ => self.dispatch(request).await,
        }
    }

    fn is_own(&self, device_id: Option<&str>) -> bool {
        let state = self.endpoint.read().unwrap_or_else(|e| e.into_inner());
        let own = state
            .device
            .as_ref()
            .and_then(|device| device.id.as_deref());
        own.is_some() && own == device_id
    }

    /// A Next up click meant for Soloist: one skip per row, in turn, since
    /// its own commands have no skip that names a song. `None` when the
    /// click is for another device.
    pub async fn skip_down(
        &self,
        device_id: Option<&str>,
        skips: usize,
        place: &crate::sonos::Place,
    ) -> Option<ApiResponse> {
        let port = {
            let state = self.endpoint.read().unwrap_or_else(|e| e.into_inner());
            let own = state.device.as_ref()?.id.as_deref()?;
            (device_id == Some(own)).then_some(state.port?)?
        };
        let _guard = self.serial.lock().await;
        let next = |_| async {
            let command = json!({"command":"skip_next"});
            self.rpc_unlocked(port, command, None).await.map(drop)
        };
        let (_, result) = place.step_down(skips.max(1), next).await;
        Some(ApiResponse::Remote {
            action: RemoteAction::Next,
            result: result.map_err(failure),
        })
    }

    pub async fn dispatch(&self, request: &ApiRequest) -> Option<ApiResponse> {
        let (port, device, active) = {
            let state = self.endpoint.read().unwrap_or_else(|e| e.into_inner());
            (state.port?, state.device.clone()?, state.active)
        };
        match request {
            ApiRequest::PlaybackState { seq } if active => {
                let state = self
                    .rpc(port, json!({"command":"get_state"}), Some("playback_state"))
                    .await;
                if state
                    .as_ref()
                    .is_ok_and(|state| state["is_active"] == false)
                {
                    self.active(false);
                    return None;
                }
                let result = state
                    .and_then(|state| {
                        playback(&state, device, self.audio_delay_ms.load(Ordering::Relaxed))
                    })
                    .map(Some)
                    .map_err(failure);
                Some(ApiResponse::PlaybackState { seq: *seq, result })
            }
            ApiRequest::Queue { seq } if active => {
                let state = self
                    .rpc(port, json!({"command":"get_state"}), Some("playback_state"))
                    .await;
                if state
                    .as_ref()
                    .is_ok_and(|state| state["is_active"] == false)
                {
                    self.active(false);
                    return None;
                }
                let result = async {
                    let state = state?;
                    let queue = self
                        .rpc(
                            port,
                            json!({"command":"get_queue", "limit":0}),
                            Some("queue_changed"),
                        )
                        .await?;
                    Ok(Queue {
                        currently_playing: item(&state["item"]),
                        queue: queue["upcoming"]
                            .as_array()
                            .context("Missing Soloist queue")?
                            .iter()
                            .filter_map(|entry| item(&entry["item"]))
                            .collect(),
                    })
                }
                .await
                .map_err(failure);
                Some(ApiResponse::Queue { seq: *seq, result })
            }
            ApiRequest::Remote {
                action, device_id, ..
            } if device_id.is_some() && device_id == &device.id => {
                let commands = commands(request, self.autoplay())?;
                let result = async {
                    let _guard = self.serial.lock().await;
                    for command in commands {
                        self.rpc_unlocked(port, command, None).await?;
                    }
                    Ok(())
                }
                .await
                .map_err(failure);
                Some(ApiResponse::Remote {
                    action: *action,
                    result,
                })
            }
            ApiRequest::ShufflePlay { device_id, play }
                if device_id.is_some() && device_id == &device.id =>
            {
                let commands = shuffle_play_commands(play, self.autoplay())?;
                let result = async {
                    let _guard = self.serial.lock().await;
                    for command in commands {
                        self.rpc_unlocked(port, command, None).await?;
                    }
                    Ok(())
                }
                .await
                .map_err(failure);
                // The same answer the Web API's shuffle play gives.
                Some(ApiResponse::Remote {
                    action: RemoteAction::Play,
                    result,
                })
            }
            // Adding remains on the existing serialized queue writer, so an
            // album and a single addition cannot overtake one another.
            _ => None,
        }
    }
    async fn rpc(&self, port: u16, body: Value, response_type: Option<&str>) -> Result<Value> {
        let _guard = self.serial.lock().await;
        self.rpc_unlocked(port, body, response_type).await
    }
    async fn rpc_unlocked(
        &self,
        port: u16,
        body: Value,
        response_type: Option<&str>,
    ) -> Result<Value> {
        if self.endpoint.read().unwrap_or_else(|e| e.into_inner()).port != Some(port) {
            bail!("Soloist restarted before this command could be sent");
        }
        tokio::time::timeout(Duration::from_secs(5), async {
            let mut socket = connect(port).await?;
            send(&mut socket, body.clone()).await?;
            loop {
                let response = receive(&mut socket).await?;
                let kind = response["type"].as_str().unwrap_or_default();
                if kind == "error" {
                    bail!("Soloist refused this command. Check its connection and try again.");
                }
                if response_type == Some(kind)
                    || (response_type.is_none()
                        && kind == "command_result"
                        && response["command"] == body["command"])
                {
                    return Ok(response);
                }
            }
        })
        .await
        .context("Soloist did not answer in time")?
    }
}
/// The song to hand Soloist's `play`, when the request is one song with
/// nothing around it, from its start: a one-song list (a search row) or a
/// track as its own context (`play-uri`, `play-search`).
///
/// The Web API plays either as a list with no context, so the song stops at
/// its end; Soloist's own `play` with the song's URI loads it as a context of
/// its own, and Spotify's Autoplay carries on from it, as a song from a search
/// does in the Spotify apps and in local playback (see `local_load`). Soloist
/// has no Autoplay switch of its own, so with Autoplay off the song keeps the
/// Web API route and stops where it ends.
fn single_song(play: &crate::api::PlayRequest, autoplay: bool) -> Option<&str> {
    let uri = match (play.uris.as_slice(), play.context_uri.as_deref()) {
        ([uri], None) => uri.as_str(),
        ([], Some(context)) => context,
        _ => return None,
    };
    let id = uri.strip_prefix("spotify:track:")?;
    (autoplay
        && !id.is_empty()
        && !id.contains(':')
        && play.position_ms == 0
        && play
            .offset_uri
            .as_deref()
            .is_none_or(|offset| offset == uri)
        && play.offset_position.is_none_or(|position| position == 0))
    .then_some(uri)
}

/// Shuffle Play of one song: shuffle on first, so what Autoplay adds after
/// it plays shuffled too, as the Web API's shuffle play would.
fn shuffle_play_commands(play: &crate::api::PlayRequest, autoplay: bool) -> Option<Vec<Value>> {
    Some(vec![
        json!({"command":"set_shuffle", "enabled":true}),
        json!({"command":"play", "uri":single_song(play, autoplay)?}),
    ])
}

fn failure(error: anyhow::Error) -> ApiError {
    ApiError::Network(error.to_string())
}

fn commands(request: &ApiRequest, autoplay: bool) -> Option<Vec<Value>> {
    let ApiRequest::Remote {
        action,
        play,
        position_ms,
        percent,
        flag,
        repeat,
        ..
    } = request
    else {
        return None;
    };
    let command = match action {
        RemoteAction::Play if play.is_none() => json!({"command":"play"}),
        RemoteAction::Play
            if let Some(uri) = play.as_ref().and_then(|play| single_song(play, autoplay)) =>
        {
            json!({"command":"play", "uri":uri})
        }
        RemoteAction::Play => return None, // Preserve context, ordering and selected occurrence.
        RemoteAction::Pause => json!({"command":"pause"}),
        RemoteAction::Next => json!({"command":"skip_next"}),
        RemoteAction::Previous => json!({"command":"skip_prev"}),
        RemoteAction::Seek => json!({"command":"seek", "position_ms":position_ms}),
        RemoteAction::Volume { .. } => json!({"command":"set_volume", "volume":percent.min(&100)}),
        RemoteAction::Shuffle => json!({"command":"set_shuffle", "enabled":flag}),
        RemoteAction::Repeat if repeat == "track" => {
            return Some(vec![
                json!({"command":"set_repeat_context", "enabled":false}),
                json!({"command":"set_repeat_track", "enabled":true}),
            ]);
        }
        RemoteAction::Repeat => {
            return Some(vec![
                json!({"command":"set_repeat_track", "enabled":repeat == "track"}),
                json!({"command":"set_repeat_context", "enabled":repeat == "context"}),
            ]);
        }
    };
    Some(vec![command])
}
fn name(entity: &Value) -> String {
    entity["decorations"]["identity"]["name"]
        .as_str()
        .unwrap_or_default()
        .into()
}
fn uri(entity: &Value) -> String {
    entity["uri"].as_str().unwrap_or_default().into()
}
fn id(entity: &Value) -> Option<String> {
    uri(entity)
        .rsplit(':')
        .next()
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}
fn images(entity: &Value) -> Vec<Image> {
    entity["decorations"]["visual_identity"]["cover"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|image| {
            let url = image["url"].as_str()?;
            let width = match image["size"].as_str() {
                Some("small") => 64,
                Some("default") => 300,
                Some("large") => 640,
                _ => 1280,
            };
            Some(Image {
                url: url.into(),
                width: Some(width),
                height: Some(width),
            })
        })
        .collect()
}
fn item(entity: &Value) -> Option<PlayableItem> {
    let decorations = &entity["decorations"];
    let duration_ms = decorations["playback"]["duration_ms"]
        .as_u64()
        .and_then(|ms| u32::try_from(ms).ok())
        .unwrap_or(0);
    let explicit = decorations["playback"]["content_ratings"]
        .as_array()
        .is_some_and(|ratings| ratings.iter().any(|rating| rating == "explicit"));
    match entity["entity_type"].as_str()? {
        "track" => {
            let parent = &decorations["parent"]["entity"];
            let artists = decorations["creators"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|creator| {
                    let entity = &creator["entity"];
                    ArtistRef {
                        id: id(entity),
                        name: name(entity),
                        uri: Some(uri(entity)),
                    }
                })
                .collect();
            Some(PlayableItem::Track(Track {
                id: id(entity),
                uri: uri(entity),
                name: name(entity),
                duration_ms,
                explicit,
                artists,
                album: Some(Album {
                    id: id(parent).unwrap_or_default(),
                    uri: uri(parent),
                    name: name(parent),
                    images: images(entity),
                    ..Default::default()
                }),
                ..Default::default()
            }))
        }
        "episode" => Some(PlayableItem::Episode(Episode {
            id: id(entity).unwrap_or_default(),
            uri: uri(entity),
            name: name(entity),
            duration_ms,
            explicit,
            images: images(entity),
            ..Default::default()
        })),
        _ => None,
    }
}
fn playback(state: &Value, mut device: Device, delay_ms: u32) -> Result<PlaybackState> {
    let active = state["is_active"]
        .as_bool()
        .context("Missing Soloist activity state")?;
    device.is_active = active;
    device.volume_percent = state["volume"].as_u64().map(|v| v.min(100) as u8);
    let context = &state["context"];
    let position = &state["position"];
    let position_ms = position["position_ms"].as_u64().unwrap_or(0);
    let at = position["timestamp_ms"].as_u64().unwrap_or(0);
    let speed = position["speed"].as_f64().unwrap_or(0.0).clamp(0.0, 4.0);
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64;
    let elapsed = if at == 0 {
        0
    } else {
        now_ms.saturating_sub(at)
    };
    let advanced = position_ms.saturating_add((elapsed as f64 * speed) as u64);
    let heard = if speed > 0.0 {
        advanced.saturating_sub(u64::from(delay_ms))
    } else {
        advanced
    };
    Ok(PlaybackState {
        device: Some(device),
        item: item(&state["item"]),
        is_playing: active && state["status"] == "playing",
        progress_ms: Some(heard.min(u32::MAX as u64) as u32),
        // A plain list of songs has no context. Soloist names it with a
        // placeholder Spotify makes up, where the Web API reports none.
        context: context["uri"]
            .as_str()
            .filter(|s| !s.is_empty() && !s.starts_with("spotify:webapi:"))
            .map(|uri| crate::api::models::Context {
                uri: uri.into(),
                kind: context["entity_type"].as_str().unwrap_or_default().into(),
            }),
        repeat_state: state["options"]["repeat"].as_str().unwrap_or("off").into(),
        shuffle_state: state["options"]["shuffle"].as_bool().unwrap_or(false),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A moving position is ahead of what is heard by our queue's delay.
    #[test]
    fn a_playing_position_is_held_back_by_the_route_s_delay() {
        let state =
            json!({"is_active":true,"status":"playing","position":{"position_ms":2300,"speed":1}});
        let position = |delay| {
            playback(&state, Device::default(), delay)
                .unwrap()
                .progress_ms
        };
        assert_eq!(position(0), Some(2300));
        assert_eq!(position(70), Some(2230));
        assert_eq!(position(9000), Some(0));
    }

    #[test]
    fn documented_state_keeps_context_and_metadata() {
        let state = json!({"is_active":true,"status":"playing","volume":52,"position":{"position_ms":2300,"speed":0},"context":{"uri":"spotify:playlist:p","entity_type":"playlist"},"options":{"shuffle":true,"repeat":"track"},"item":{"uri":"spotify:track:t","entity_type":"track","decorations":{"identity":{"name":"Song"},"playback":{"duration_ms":123000},"creators":[{"entity":{"uri":"spotify:artist:a","decorations":{"identity":{"name":"Artist"}}}}]}}});
        let got = playback(
            &state,
            Device {
                id: Some("own".into()),
                ..Default::default()
            },
            70,
        )
        .unwrap();
        assert_eq!(got.progress_ms, Some(2300), "paused: nothing is queued");
        assert_eq!(got.context.unwrap().uri, "spotify:playlist:p");
        assert_eq!(got.item.unwrap().name(), "Song");
        assert_eq!(got.repeat_state, "track");
        assert!(got.shuffle_state);
    }

    /// A list of songs plays with no context, as the Web API reports it, so
    /// the playlist it was started from keeps its playing row (#1425).
    #[test]
    fn a_list_of_songs_reports_no_context() {
        let state = json!({"is_active":true,"status":"playing","context":{"uri":"spotify:webapi:69mQf32PT0xDjXooR6bReG","entity_type":"unknown","decorations":{}}});
        let got = playback(&state, Device::default(), 0).unwrap();
        assert!(got.context.is_none());
    }
    #[tokio::test]
    async fn unbound_or_inactive_player_does_not_replace_remote_state() {
        let client = Client::default();
        client.listening(Some(12345));
        client.active(true);
        assert!(
            client
                .dispatch(&ApiRequest::PlaybackState { seq: 1 })
                .await
                .is_none()
        );
        client.bind(Some(Device::default()));
        client.active(false);
        assert!(
            client
                .dispatch(&ApiRequest::PlaybackState { seq: 1 })
                .await
                .is_none()
        );
    }
    fn remote(action: RemoteAction) -> ApiRequest {
        ApiRequest::Remote {
            action,
            device_id: Some("soloist".into()),
            play: None,
            position_ms: 0,
            percent: 50,
            flag: false,
            repeat: "off".into(),
        }
    }
    fn remote_play(play: crate::api::PlayRequest) -> ApiRequest {
        let mut request = remote(RemoteAction::Play);
        if let ApiRequest::Remote { play: slot, .. } = &mut request {
            *slot = Some(play);
        }
        request
    }

    #[test]
    fn a_song_on_its_own_goes_through_soloist_play_so_autoplay_follows_it() {
        let song = || crate::api::PlayRequest::tracks(vec!["spotify:track:one".into()]);
        // A search row, the same with its row named, and `play-uri` /
        // `play-search`, which ask for the track as its own context.
        for play in [
            song(),
            song().starting_at_index(0),
            song().starting_at_uri("spotify:track:one"),
            crate::api::PlayRequest::context("spotify:track:one"),
        ] {
            assert_eq!(
                commands(&remote_play(play.clone()), true).unwrap(),
                vec![json!({"command":"play", "uri":"spotify:track:one"})]
            );
            assert_eq!(
                shuffle_play_commands(&play, true).unwrap(),
                vec![
                    json!({"command":"set_shuffle", "enabled":true}),
                    json!({"command":"play", "uri":"spotify:track:one"}),
                ]
            );
            // With Autoplay off the song stops at its end, as before.
            assert!(commands(&remote_play(play.clone()), false).is_none());
            assert!(shuffle_play_commands(&play, false).is_none());
        }
        // Everything else keeps the Web API route: its context, its order,
        // the chosen row and a resumed position.
        for play in [
            crate::api::PlayRequest::context("spotify:album:album"),
            crate::api::PlayRequest::context("spotify:episode:episode"),
            crate::api::PlayRequest::context("spotify:track:one").starting_at_index(3),
            crate::api::PlayRequest {
                position_ms: 10_000,
                ..crate::api::PlayRequest::context("spotify:track:one")
            },
            crate::api::PlayRequest::tracks(vec![
                "spotify:track:one".into(),
                "spotify:track:two".into(),
            ]),
            crate::api::PlayRequest::tracks(vec!["spotify:episode:episode".into()]),
            crate::api::PlayRequest {
                position_ms: 10_000,
                ..song()
            },
            song().starting_at_uri("spotify:track:other"),
            song().starting_at_index(1),
        ] {
            assert!(commands(&remote_play(play.clone()), true).is_none());
            assert!(shuffle_play_commands(&play, true).is_none());
        }
    }

    /// The setting reaches the route through the client the backend keeps.
    #[test]
    fn the_client_follows_the_autoplay_setting() {
        let client = Client::default();
        assert!(client.autoplay());
        client.set_autoplay(false);
        assert!(!client.autoplay());
        client.set_autoplay(true);
        assert!(client.autoplay());
    }

    #[tokio::test]
    async fn acknowledgements_are_correlated_and_remote_errors_are_redacted() {
        for reject in [false, true] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
                let message = socket.next().await.unwrap().unwrap();
                let command: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
                assert_eq!(command["type"], "command");
                assert_eq!(command["command"], "pause");
                socket
                    .send(Message::Text(
                        json!({"type":"command_result", "command":"play"})
                            .to_string()
                            .into(),
                    ))
                    .await
                    .unwrap();
                let result = if reject {
                    json!({"type":"error", "message":"private-server-detail"})
                } else {
                    json!({"type":"command_result", "command":"pause"})
                };
                socket
                    .send(Message::Text(result.to_string().into()))
                    .await
                    .unwrap();
            });
            let client = Client::default();
            client.listening(Some(port));
            client.bind(Some(Device {
                id: Some("soloist".into()),
                ..Default::default()
            }));
            let Some(ApiResponse::Remote { result, .. }) =
                client.dispatch(&remote(RemoteAction::Pause)).await
            else {
                panic!("command did not reach Soloist");
            };
            assert_eq!(result.is_err(), reject);
            if let Err(error) = result {
                assert!(!error.to_string().contains("private-server-detail"));
            }
            server.await.unwrap();
        }
    }
    /// A Next up click on Soloist sends one skip per row, and a song
    /// started meanwhile ends the ones left.
    #[tokio::test]
    async fn a_next_up_click_skips_per_row_until_a_song_is_started() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let connect = std::sync::Arc::new(crate::sonos::Controller::default());
        let starts = std::sync::Arc::clone(&connect);
        let server = tokio::spawn(async move {
            for skip in 0..2 {
                let (stream, _) = listener.accept().await.unwrap();
                let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
                let message = socket.next().await.unwrap().unwrap();
                let command: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
                assert_eq!(command["command"], "skip_next");
                if skip == 1 {
                    starts.place(true);
                }
                let result = json!({"type":"command_result", "command":"skip_next"});
                socket
                    .send(Message::Text(result.to_string().into()))
                    .await
                    .unwrap();
            }
        });
        let client = Client::default();
        client.listening(Some(port));
        client.bind(Some(Device {
            id: Some("soloist".into()),
            ..Default::default()
        }));
        let place = connect.place(false);
        let other = client.skip_down(Some("speaker"), 5, &place).await;
        assert!(other.is_none());
        let Some(ApiResponse::Remote { action, result }) =
            client.skip_down(Some("soloist"), 5, &place).await
        else {
            panic!("the click did not reach Soloist");
        };
        assert_eq!(action, RemoteAction::Next);
        assert!(result.is_ok(), "a third skip would find no server");
        server.await.unwrap();
    }
    /// Next and a Next up click pressed right after a reorder reach Soloist
    /// once the edit is done, so they follow the new order. Pause does not
    /// depend on the order and goes at once.
    #[tokio::test]
    async fn skips_wait_for_a_queue_edit_still_on_its_way() {
        async fn acknowledge(listener: &tokio::net::TcpListener) -> Value {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            let message = socket.next().await.unwrap().unwrap();
            let command: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
            let result = json!({"type":"command_result", "command":command["command"]});
            socket
                .send(Message::Text(result.to_string().into()))
                .await
                .unwrap();
            command["command"].clone()
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = Client::default();
        client.listening(Some(listener.local_addr().unwrap().port()));
        client.bind(Some(Device {
            id: Some("soloist".into()),
            ..Default::default()
        }));
        let controller = Arc::new(crate::sonos::Controller::default());
        let place = controller.place(false);
        let click = ApiRequest::SkipTo {
            device_id: Some("soloist".into()),
            uri: "spotify:track:a".into(),
            occurrence: 0,
            skips: 1,
        };
        for request in [remote(RemoteAction::Next), click] {
            let edit = controller.queue_skip_turn().await;
            let pause = remote(RemoteAction::Pause);
            let (paused, _) = tokio::join!(client.answer(&pause, &place), acknowledge(&listener));
            assert!(paused.is_some(), "a pause does not wait");
            let mut skip = Box::pin(client.answer(&request, &place));
            tokio::select! {
                _ = &mut skip => panic!("the skip did not wait for the edit"),
                _ = listener.accept() => panic!("the skip went out during the edit"),
                () = tokio::time::sleep(Duration::from_millis(50)) => {}
            }
            drop(edit);
            let (skipped, command) = tokio::join!(skip, acknowledge(&listener));
            assert_eq!(command, "skip_next");
            assert!(matches!(
                skipped,
                Some(ApiResponse::Remote { result: Ok(()), .. })
            ));
        }
    }
    #[tokio::test]
    async fn event_connection_recovers_after_soloist_drops_it() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            tokio_tungstenite::accept_async(stream)
                .await
                .unwrap()
                .close(None)
                .await
                .unwrap();
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            socket
                .send(Message::Text(
                    json!({"type":"auth_state","logged_in":false})
                        .to_string()
                        .into(),
                ))
                .await
                .unwrap();
        });
        let mut socket = connect(port).await.unwrap();
        let (message, reconnected) = receive_reconnecting(&mut socket, port).await.unwrap();
        assert!(message.is_none());
        assert!(reconnected);
        let (message, reconnected) = receive_reconnecting(&mut socket, port).await.unwrap();
        let message = message.unwrap();
        assert_eq!(message["type"], "auth_state");
        assert!(!reconnected);
        server.await.unwrap();
    }
    #[tokio::test]
    async fn command_connection_recovers_after_soloist_drops_it() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            socket.next().await.unwrap().unwrap();
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            let message = socket.next().await.unwrap().unwrap();
            let command: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
            assert_eq!(command["command"], "get_state");
        });
        let mut socket = connect(port).await.unwrap();
        socket.close(None).await.unwrap();
        assert!(
            send_reconnecting(&mut socket, port, json!({"command":"get_state"}))
                .await
                .unwrap()
        );
        server.await.unwrap();
    }
    #[tokio::test]
    async fn playlist_offsets_and_other_devices_keep_the_existing_route() {
        let client = Client::default();
        client.listening(Some(12345));
        client.bind(Some(Device {
            id: Some("soloist".into()),
            ..Default::default()
        }));
        let mut request = remote(RemoteAction::Play);
        if let ApiRequest::Remote { play, .. } = &mut request {
            *play = Some(crate::api::PlayRequest {
                context_uri: Some("spotify:playlist:original".into()),
                offset_position: Some(17),
                ..Default::default()
            });
        }
        assert!(client.dispatch(&request).await.is_none());
        let mut other = remote(RemoteAction::Pause);
        if let ApiRequest::Remote { device_id, .. } = &mut other {
            *device_id = Some("speaker".into());
        }
        assert!(client.dispatch(&other).await.is_none());
    }
    #[test]
    fn repeat_track_does_not_also_enable_context_repeat() {
        let mut request = remote(RemoteAction::Repeat);
        if let ApiRequest::Remote { repeat, .. } = &mut request {
            *repeat = "track".into();
        }
        assert_eq!(
            commands(&request, true).unwrap(),
            vec![
                json!({"command":"set_repeat_context","enabled":false}),
                json!({"command":"set_repeat_track","enabled":true})
            ]
        );
    }
    #[tokio::test]
    async fn a_transfer_during_a_queue_read_leaves_the_new_devices_queue_alone() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            let command = socket.next().await.unwrap().unwrap();
            let command: Value = serde_json::from_str(command.to_text().unwrap()).unwrap();
            assert_eq!(command["command"], "get_state");
            socket
                .send(Message::Text(
                    json!({"type":"playback_state","is_active":false})
                        .to_string()
                        .into(),
                ))
                .await
                .unwrap();
        });
        let client = Client::default();
        client.listening(Some(port));
        client.bind(Some(Device {
            id: Some("soloist".into()),
            ..Default::default()
        }));
        client.active(true);
        assert!(
            client
                .dispatch(&ApiRequest::Queue { seq: 9 })
                .await
                .is_none()
        );
        server.await.unwrap();
    }
}
