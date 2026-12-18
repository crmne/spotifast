//! Soloist opens the default WASAPI endpoint itself. Its process loopback
//! capture only feeds the visualizers, so reopening capture cannot move it.
use cpal::{
    DeviceId,
    traits::{DeviceTrait, HostTrait},
};
use std::time::{Duration, Instant};

async fn default_id() -> Option<DeviceId> {
    tokio::task::spawn_blocking(|| {
        let device = cpal::default_host().default_output_device()?;
        device.id().ok()
    })
    .await
    .ok()
    .flatten()
}

#[derive(Default)]
pub(super) struct Output {
    opened: Option<DeviceId>,
    candidate: Option<DeviceId>,
    playing: bool,
    checked: Option<Instant>,
}

impl Output {
    pub(super) async fn at_launch() -> Self {
        Self {
            opened: default_id().await,
            ..Self::default()
        }
    }

    pub(super) fn observe(&mut self, message: &serde_json::Value) {
        if message["is_active"] == false || message["logged_in"] == false {
            self.playing = false;
        } else if let Some(status) = message["status"].as_str() {
            match status {
                "playing" => self.playing = true,
                "paused" | "idle" | "buffering" => self.playing = false,
                _ => {}
            }
        }
        if !self.playing {
            self.candidate = None;
        }
    }

    pub(super) async fn changed(&mut self) -> bool {
        if !self.playing
            || self
                .checked
                .is_some_and(|at| at.elapsed() < Duration::from_millis(400))
        {
            return false;
        }
        let current = default_id().await;
        self.checked = Some(Instant::now());
        self.confirm(current)
    }

    // Bluetooth handovers can briefly leave no default, or select speakers
    // on the way to headphones. Require two consecutive matching readings.
    fn confirm(&mut self, current: Option<DeviceId>) -> bool {
        let Some(id) = current else {
            self.candidate = None;
            return false;
        };
        if self.opened.is_none() {
            self.opened = Some(id);
            return false;
        }
        if self.opened.as_ref() == Some(&id) {
            self.candidate = None;
            return false;
        }
        if self.candidate.as_ref() == Some(&id) {
            return true;
        }
        self.candidate = Some(id);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn endpoint(id: &str) -> DeviceId {
        DeviceId::new(cpal::HostId::Wasapi, id)
    }

    #[tokio::test]
    #[ignore = "requires a Windows playback endpoint"]
    async fn the_default_wasapi_endpoint_replaces_a_stale_one() {
        let mut output = Output::at_launch().await;
        assert!(output.opened.is_some());
        output.observe(&json!({"status": "playing", "is_active": true}));
        assert!(!output.changed().await);
        assert!(output.candidate.is_none());
        output.opened = Some(endpoint("stale"));
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!output.changed().await);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(output.changed().await);
    }

    #[test]
    fn only_a_stable_new_endpoint_reopens_the_player() {
        let mut output = Output::default();
        for id in [
            None,
            Some("a"),
            Some("a"),
            Some("b"),
            None,
            Some("b"),
            Some("a"),
            Some("b"),
            Some("c"),
        ] {
            assert!(!output.confirm(id.map(endpoint)));
        }
        assert!(output.confirm(Some(endpoint("c"))));
    }

    #[tokio::test]
    async fn a_pause_or_transfer_cancels_a_pending_switch() {
        for message in [
            json!({"status": "paused"}),
            json!({"status": "idle"}),
            json!({"is_active": false, "status": "playing"}),
            json!({"logged_in": false}),
        ] {
            let mut output = Output::default();
            output.observe(&json!({"status": "playing", "is_active": true}));
            assert!(output.playing);
            assert!(!output.confirm(Some(endpoint("a"))));
            assert!(!output.confirm(Some(endpoint("b"))));
            output.observe(&message);
            assert!(!output.changed().await);
            assert!(output.checked.is_none());
            output.observe(&json!({"status": "playing"}));
            assert!(!output.confirm(Some(endpoint("b"))));
            assert!(output.confirm(Some(endpoint("b"))));
        }
    }
}
