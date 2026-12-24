//! Account-scoped snapshots of what Spotify last showed.
//!
//! A restart shows the last good answer for the verified account at once,
//! while the app asks Spotify again behind it. A snapshot is metadata only;
//! a missing, corrupt, older-format or other account's file is ignored and
//! the data is fetched as if there were none.

use serde::{Deserialize, Serialize, de::DeserializeOwned};

const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cache<T> {
    version: u32,
    pub account_id: String,
    pub data: T,
}

impl<T> Cache<T> {
    pub fn new(account_id: String, data: T) -> Self {
        Self {
            version: VERSION,
            account_id,
            data,
        }
    }
}

pub async fn read<T: DeserializeOwned>(path: &std::path::Path, account: &str) -> Option<T> {
    let bytes = tokio::fs::read(path).await.ok()?;
    let cache: Cache<T> = serde_json::from_slice(&bytes).ok()?;
    (cache.version == VERSION && cache.account_id == account).then_some(cache.data)
}

/// Writes `bytes` unless the file already holds them. A refresh mostly finds
/// what the last one did, and a write waits for the disk.
pub(crate) fn replace(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if std::fs::read(path).is_ok_and(|held| held == bytes) {
        return Ok(());
    }
    fastframe_file::write(path, bytes)
}

/// Replaces the snapshot atomically, so a failed write leaves the previous
/// one readable.
pub async fn write<T: Serialize>(path: &std::path::Path, cache: &Cache<T>) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(cache).map_err(std::io::Error::other)?;
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || crate::account_cache::replace(&path, &bytes))
        .await
        .map_err(std::io::Error::other)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::{Image, Playlist};

    fn root(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "spotifast-account-cache-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ))
    }

    #[tokio::test]
    async fn a_playlist_list_round_trips_for_its_account_only() {
        let root = root("round-trip");
        let path = root.join("library").join("listener.json");
        let playlists = vec![Playlist {
            id: "one".into(),
            uri: "spotify:playlist:one".into(),
            name: "Morning".into(),
            images: vec![Image {
                url: "https://i.scdn.co/image/one".into(),
                ..Image::default()
            }],
            snapshot_id: Some("snap".into()),
            ..Playlist::default()
        }];
        write(&path, &Cache::new("listener".into(), playlists.clone()))
            .await
            .unwrap();
        assert_eq!(
            read::<Vec<Playlist>>(&path, "listener").await,
            Some(playlists)
        );
        assert_eq!(read::<Vec<Playlist>>(&path, "someone-else").await, None);
        assert!(!path.with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn unchanged_bytes_leave_the_file_alone() {
        let root = root("unchanged");
        let path = root.join("home.json");
        let written = |path: &std::path::Path| {
            let file = std::fs::metadata(path).unwrap();
            file.modified().unwrap()
        };
        replace(&path, b"one").unwrap();
        // Any time but now shows whether the file is written again.
        let past = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000);
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(past).unwrap();
        // Windows does not replace a file that is still open.
        drop(file);
        replace(&path, b"one").unwrap();
        assert_eq!(written(&path), past);
        replace(&path, b"two").unwrap();
        assert_ne!(written(&path), past);
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn corrupt_and_other_format_snapshots_are_ignored() {
        let root = root("ignored");
        std::fs::create_dir_all(&root).unwrap();
        let corrupt = root.join("corrupt.json");
        std::fs::write(&corrupt, b"{\"version\":1,\"account_id\":\"listener\",").unwrap();
        let newer = root.join("newer.json");
        std::fs::write(
            &newer,
            br#"{"version":99,"account_id":"listener","data":[]}"#,
        )
        .unwrap();
        assert_eq!(read::<Vec<Playlist>>(&corrupt, "listener").await, None);
        assert_eq!(read::<Vec<Playlist>>(&newer, "listener").await, None);
        assert_eq!(
            read::<Vec<Playlist>>(&root.join("missing.json"), "listener").await,
            None
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
