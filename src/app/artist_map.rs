//! The Connections page: which artists to ask Spotify about, and what the
//! listener does on the map. The map itself is in `crate::artist_map`.

use super::*;
use crate::artist_map::MapAction;

/// Artists offered to start another map from.
const STARTERS: usize = 12;

impl App {
    /// Opens the map around an artist and reads what it still needs.
    pub(super) fn open_artist_map(&mut self, id: &str) {
        let known = self.map_artist(id);
        if known.is_none() {
            // A page restored at startup knows nothing but the id.
            self.ensure_loaded(Page::Artist(id.to_string()));
        }
        self.artist_maps.open(known.unwrap_or_else(|| Artist {
            id: id.to_string(),
            uri: format!("spotify:artist:{id}"),
            ..Artist::default()
        }));
        self.sync_artist_map(Instant::now());
    }

    fn map_artist(&self, id: &str) -> Option<Artist> {
        self.artist_pages
            .get(id)
            .and_then(|page| page.artist.get())
            .or_else(|| self.known_artist(id))
            .cloned()
    }

    /// Takes an artist's details for a map opened before they were known.
    pub(super) fn name_artist_map(&mut self, id: &str) {
        if matches!(self.page(), Page::ArtistMap(root) if root == id)
            && let Some(artist) = self.map_artist(id)
        {
            self.artist_maps.open(artist);
        }
    }

    /// Reads the lists the map on screen lacks. The links between shown
    /// artists take one read each, so they are only looked for over the
    /// playback session: without it every read would spend the Web API's
    /// budget, which the rest of the app needs.
    fn sync_artist_map(&mut self, now: Instant) {
        let Page::ArtistMap(root) = self.page().clone() else {
            return;
        };
        if !self.network_reachable {
            return;
        }
        loop {
            let mut known = false;
            for id in self.artist_maps.sync(&root, self.local_ready, now) {
                match self.artist_pages.get(&id).map(|page| &page.related) {
                    Some(Loadable::Loaded(artists)) => {
                        let artists = artists.clone();
                        self.artist_maps.answer(&id, Ok(artists));
                        known = true;
                    }
                    // The artist page asked already; its answer comes here too.
                    Some(Loadable::Loading) => {}
                    _ => self.backend.api(ApiRequest::RelatedArtists { id }),
                }
            }
            if !known {
                return;
            }
        }
    }

    /// Hands an answer to the map, which moves only if it is on screen.
    pub(super) fn answer_artist_map(
        &mut self,
        id: &str,
        result: &Result<Vec<Artist>, crate::api::ApiError>,
    ) {
        let result = match result {
            Ok(artists) => Ok(artists.clone()),
            Err(error) => Err(friendly_api_error(self.locale, error)),
        };
        self.artist_maps.answer(id, result);
        self.sync_artist_map(Instant::now());
    }

    /// Asks again for what failed on the map on screen.
    pub(super) fn retry_artist_map(&mut self) {
        self.artist_maps.retry();
        self.sync_artist_map(Instant::now());
    }

    pub(super) fn act_on_artist_map(&mut self, action: MapAction) {
        let Page::ArtistMap(root) = self.page().clone() else {
            return;
        };
        let now = Instant::now();
        let read = matches!(action, MapAction::Select { .. });
        self.artist_maps.act(&root, action, now);
        if read {
            self.sync_artist_map(now);
        }
    }

    /// The listener's top and followed artists that are loaded already, to
    /// start another map from.
    pub fn map_starters(&self, root: &str) -> Vec<Artist> {
        let mut seen = HashSet::from([root]);
        self.home
            .top_artists
            .get()
            .into_iter()
            .flatten()
            .chain(&self.library.artists.items)
            .filter(|artist| !artist.id.is_empty() && seen.insert(artist.id.as_str()))
            .take(STARTERS)
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::ApiError;
    use crate::artist_map::{Status, View};

    fn app(name: &str) -> App {
        let root = std::env::temp_dir().join(format!(
            "spotifast-artist-map-{name}-{}",
            std::process::id()
        ));
        let mut app = App::new(
            &Waker::default(),
            AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
                autostart: false,
            },
        );
        // Requests are dropped; each test answers for Spotify.
        app.backend.set_offline(true);
        app.auth = AuthStatus::Connected {
            username: "test".into(),
        };
        app
    }

    fn artist(id: &str) -> Artist {
        Artist {
            id: id.into(),
            name: id.to_uppercase(),
            uri: format!("spotify:artist:{id}"),
            ..Artist::default()
        }
    }

    fn know(app: &mut App, id: &str) {
        app.artist_pages.insert(
            id.into(),
            ArtistPage {
                artist: Loadable::Loaded(artist(id)),
                ..ArtistPage::default()
            },
        );
    }

    fn answer(app: &mut App, id: &str, related: &[&str]) {
        app.handle_api(ApiResponse::RelatedArtists {
            id: id.into(),
            result: Ok(related.iter().map(|id| artist(id)).collect()),
        });
    }

    fn fail(app: &mut App, id: &str) {
        app.handle_api(ApiResponse::RelatedArtists {
            id: id.into(),
            result: Err(ApiError::Status {
                status: 503,
                message: "busy".into(),
            }),
        });
    }

    fn shown(app: &App, root: &str) -> Vec<String> {
        app.artist_maps
            .map(root)
            .expect("the map")
            .blobs()
            .iter()
            .map(|blob| blob.artist.id.clone())
            .collect()
    }

    fn select(id: &str) -> Action {
        Action::ArtistMap(MapAction::Select {
            id: id.into(),
            from: View {
                center: egui::Vec2::ZERO,
                zoom: 1.0,
            },
        })
    }

    #[test]
    fn the_map_opens_grows_and_ignores_answers_after_it_is_left() {
        let ctx = egui::Context::default();
        let mut app = app("grows");
        know(&mut app, "a");
        app.apply(Action::Open(Page::ArtistMap("a".into())), &ctx);
        assert_eq!(app.artist_maps.status("a"), Status::Loading);
        answer(&mut app, "a", &["b", "c"]);
        assert_eq!(shown(&app, "a"), ["a", "b", "c"]);

        app.apply(select("b"), &ctx);
        app.apply(Action::Open(Page::Home), &ctx);
        answer(&mut app, "b", &["d"]);
        assert_eq!(shown(&app, "a"), ["a", "b", "c"]);

        // Back takes the listener to the map as it was, with the answer.
        app.apply(Action::Back, &ctx);
        assert_eq!(app.page(), &Page::ArtistMap("a".into()));
        assert_eq!(shown(&app, "a"), ["a", "b", "c", "d"]);
        app.backend.shutdown();
    }

    #[test]
    fn the_artist_pages_list_serves_the_map_and_survives_its_failures() {
        let ctx = egui::Context::default();
        let mut app = app("shared");
        know(&mut app, "a");
        app.artist_pages.get_mut("a").unwrap().related = Loadable::Loaded(vec![artist("b")]);
        app.apply(Action::Open(Page::ArtistMap("a".into())), &ctx);
        assert_eq!(shown(&app, "a"), ["a", "b"]);

        fail(&mut app, "a");
        assert!(app.artist_pages["a"].related.get().is_some());
        assert_eq!(app.artist_maps.status("a"), Status::Ready);
        app.backend.shutdown();
    }

    #[test]
    fn a_failed_map_says_so_and_retry_reads_again() {
        let ctx = egui::Context::default();
        let mut app = app("retry");
        know(&mut app, "a");
        app.apply(Action::Open(Page::ArtistMap("a".into())), &ctx);
        fail(&mut app, "a");
        assert!(matches!(app.artist_maps.status("a"), Status::Failed(_)));
        app.apply(Action::Reload(Page::ArtistMap("a".into())), &ctx);
        assert_eq!(app.artist_maps.status("a"), Status::Loading);
        answer(&mut app, "a", &[]);
        assert_eq!(app.artist_maps.status("a"), Status::Empty);
        app.backend.shutdown();
    }

    #[test]
    fn links_are_only_looked_for_over_the_playback_session() {
        let ctx = egui::Context::default();
        let mut app = app("links");
        know(&mut app, "a");
        app.local_ready = false;
        app.apply(Action::Open(Page::ArtistMap("a".into())), &ctx);
        answer(&mut app, "a", &["b", "c"]);
        // Nothing was asked about b, so its failure is not the map's.
        fail(&mut app, "b");
        app.apply(select("b"), &ctx);
        let map = app.artist_maps.map("a").unwrap();
        assert!(app.artist_maps.is_reading(map.selected()));

        app.handle_playback(LocalPlayback::Ready {
            device_id: "here".into(),
        });
        // Now c was asked about too, and its answer joins it to b.
        answer(&mut app, "c", &["b"]);
        let map = app.artist_maps.map("a").unwrap();
        assert_eq!(map.degree(map.index("c").unwrap()), 2);
        app.backend.shutdown();
    }

    #[test]
    fn an_artist_known_only_by_id_gets_a_name_once_spotify_gives_it() {
        let ctx = egui::Context::default();
        let mut app = app("restored");
        app.apply(Action::Open(Page::ArtistMap("a".into())), &ctx);
        assert!(app.artist_pages["a"].artist.is_loading());
        answer(&mut app, "a", &["b"]);
        app.handle_api(ApiResponse::Artist {
            id: "a".into(),
            result: Ok(artist("a")),
        });
        let map = app.artist_maps.map("a").unwrap();
        assert_eq!(map.blobs()[0].artist.name, "A");
        assert_eq!(map.blobs().len(), 2);
        assert_eq!(
            Page::decode(&Page::ArtistMap("a".into()).encode()),
            Some(Page::ArtistMap("a".into()))
        );
        app.backend.shutdown();
    }

    #[test]
    fn signing_out_forgets_every_map() {
        let ctx = egui::Context::default();
        let mut app = app("sign-out");
        know(&mut app, "a");
        app.apply(Action::Open(Page::ArtistMap("a".into())), &ctx);
        answer(&mut app, "a", &["b"]);
        app.reset_data();
        assert!(app.artist_maps.map("a").is_none());
        app.backend.shutdown();
    }

    #[test]
    fn starters_are_the_listeners_own_artists_once_each() {
        let mut app = app("starters");
        app.home.top_artists = Loadable::Loaded(vec![artist("a"), artist("b")]);
        app.library.artists.items = vec![artist("b"), artist("c")];
        let ids: Vec<_> = app
            .map_starters("a")
            .into_iter()
            .map(|artist| artist.id)
            .collect();
        assert_eq!(ids, ["b", "c"]);
        app.backend.shutdown();
    }
}
