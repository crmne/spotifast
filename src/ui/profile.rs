//! A listener's profile and the two lists behind its counts.
use crate::api::models::pick_image;
use crate::app::App;
use crate::i18n::{gettext, ngettext, pgettext};
use crate::model::{Action, Loadable, Page, ProfilePage};
use crate::session_reads::{ProfileEntry, ProfileView};
use crate::theme::{self, Icon};

use super::collection::{Hero, HeroImages, hero};
use super::widgets::{self, CardCover};

pub(super) fn show(app: &mut App, ui: &mut egui::Ui, id: &str, route: &Page) {
    let page = std::mem::take(&mut app.profile);
    let own = app.is_me(id);
    // What was read stays on show while the playback session is away.
    let view = (page.id == id).then(|| page.view.get()).flatten();
    let account = app.user.as_ref().filter(|_| own);
    // Names and pictures found elsewhere are kept under the raw id.
    let raw_id = crate::link::shown_user_id(id);
    let friend = app.friends.get().and_then(|friends| {
        friends
            .iter()
            .find(|f| f.user_uri.strip_prefix("spotify:user:") == Some(id))
    });
    let name = view
        .and_then(|v| v.user.name.as_deref())
        .or_else(|| account.map(|u| u.name()))
        .or_else(|| app.user_names.get(&*raw_id).and_then(Option::as_deref))
        .or_else(|| friend.map(|f| f.user_name.as_str()))
        .map_or_else(
            || crate::link::shown_user_id(id).into_owned(),
            str::to_owned,
        );
    let image = view
        .and_then(|v| v.user.image_url.as_deref())
        .or_else(|| account.and_then(|u| pick_image(&u.images, 320)))
        .or_else(|| app.user_images.get(&*raw_id).and_then(Option::as_deref))
        .or_else(|| friend.and_then(|f| f.image_url.as_deref()))
        .map(str::to_owned);
    let palette = app.palette;
    let locale = app.locale;
    let me = app.user_id().map(str::to_owned);
    match route {
        Page::User(_) => {
            let mut byline = Vec::new();
            if let Some(view) = view {
                if let Some(count) = view.playlist_count {
                    byline.push((
                        ngettext(
                            locale,
                            // Translators: {count} is how many public playlists the listener has.
                            "{count} public playlist",
                            "{count} public playlists",
                            count.try_into().unwrap_or(u32::MAX),
                        )
                        .replace("{count}", &crate::util::format_count(count)),
                        None,
                    ));
                }
                // The listener's own presses move the count at once, from
                // nobody too.
                let count = view
                    .followers_count
                    .unwrap_or(view.followers.len() as u64)
                    .saturating_add_signed(page.follow_change);
                if count > 0 {
                    byline.push((
                        ngettext(
                            locale,
                            // Translators: {count} is the number of people who follow the listener.
                            "{count} follower",
                            "{count} followers",
                            count.try_into().unwrap_or(u32::MAX),
                        )
                        .replace("{count}", &crate::util::format_count(count)),
                        Some(Page::Followers(id.into())),
                    ));
                }
                let count = view.following_count.unwrap_or(view.following.len() as u64);
                if count > 0 {
                    byline.push((
                        ngettext(
                            locale,
                            // Translators: {count} is how many people and artists the
                            // listener follows; English uses the same word for one and many.
                            "{count} following",
                            "{count} following",
                            count.try_into().unwrap_or(u32::MAX),
                        )
                        .replace("{count}", &crate::util::format_count(count)),
                        Some(Page::Following(id.into())),
                    ));
                }
                if !own && page.follows(me.as_deref()) {
                    byline.push((gettext(locale, "Follows you").to_string(), None));
                }
            }
            hero(
                app,
                ui,
                Hero {
                    images: HeroImages {
                        image: image.as_deref(),
                        enlarged: image.as_deref(),
                        thumbnail: image.as_deref(),
                        ..Default::default()
                    },
                    liked: false,
                    kind: gettext(locale, "Profile"),
                    title: &name,
                    description: None,
                    byline,
                    byline_tooltip: None,
                    avatar: None,
                    round: true,
                },
            );
            if own {
                // The page's actions row, as on an artist's page.
                ui.horizontal(|ui| {
                    let more = theme::icon_button(
                        ui,
                        Icon::Ellipsis,
                        26.0,
                        palette.secondary,
                        palette.text,
                        &gettext(locale, "More"),
                    );
                    egui::Popup::menu(&more)
                        .frame(widgets::menu_frame(&palette))
                        .show(|ui| {
                            if widgets::menu_item(
                                ui,
                                &palette,
                                None,
                                &gettext(locale, "Edit profile in Spotify"),
                            ) {
                                // The id is kept encoded, as the link has it.
                                app.actions.push(Action::OpenUrl(format!(
                                    "https://open.spotify.com/user/{id}"
                                )));
                            }
                        });
                });
                ui.add_space(12.0);
                if page.id == id {
                    top_shelves(app, ui, &page);
                }
            } else if me.is_some() {
                let uri = format!("spotify:user:{id}");
                let saved = app.is_saved(&uri);
                let following = if page.id == id {
                    page.followed_by(me.as_deref(), saved)
                } else {
                    saved.unwrap_or(false)
                };
                // Follow and More, as on an artist's page.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 18.0;
                    if theme::pill_button(
                        ui,
                        &palette,
                        &if following {
                            pgettext(locale, "artist", "Following")
                        } else {
                            pgettext(locale, "artist", "Follow")
                        },
                        false,
                    )
                    .clicked()
                    {
                        app.actions.push(Action::SetSavedMany {
                            uris: vec![uri.clone()],
                            saved: !following,
                        });
                    }
                    let more = theme::icon_button(
                        ui,
                        Icon::Ellipsis,
                        26.0,
                        palette.secondary,
                        palette.text,
                        &gettext(locale, "More"),
                    );
                    egui::Popup::menu(&more)
                        .frame(widgets::menu_frame(&palette))
                        .show(|ui| {
                            if widgets::menu_item(
                                ui,
                                &palette,
                                Some(Icon::ExternalLink),
                                &gettext(locale, "Open in Spotify"),
                            ) {
                                app.actions.push(Action::OpenInSpotify(uri.clone()));
                            }
                        });
                });
                ui.add_space(12.0);
            }
            if let Some(entries) = view.and_then(|v| v.playlists.as_ref()) {
                shelf(
                    app,
                    ui,
                    "profile-playlists",
                    &gettext(locale, "Public playlists"),
                    entries,
                    None,
                );
            } else if own {
                let entries = own_public_playlists(app);
                shelf(
                    app,
                    ui,
                    "profile-playlists",
                    &gettext(locale, "Public playlists"),
                    &entries,
                    None,
                );
            }
            if let Some(view) = view {
                let lists = [
                    (
                        "profile-followers",
                        gettext(locale, "Followers"),
                        &view.followers,
                        view.followers_failed,
                        Page::Followers(id.into()),
                    ),
                    (
                        "profile-following",
                        gettext(locale, "Following"),
                        &view.following,
                        view.following_failed,
                        Page::Following(id.into()),
                    ),
                ];
                for (key, title, entries, failed, open) in lists {
                    if failed && page.rereading {
                        ui.add_space(8.0);
                        theme::section_title(ui, &palette, &title);
                        widgets::loading_row(ui, &palette, locale);
                    } else if failed {
                        // A list that was not read is no empty list.
                        let error = gettext(locale, "Spotify could not show this list.");
                        failed_shelf(app, ui, id, &title, &error);
                    } else {
                        // Each title opens the whole list, as its count does.
                        let shown = &entries[..entries.len().min(20)];
                        shelf(app, ui, key, &title, shown, Some(open));
                    }
                }
            }
        }
        Page::Followers(_) | Page::Following(_) => {
            people(app, ui, route, view, page.filter, page.rereading, &name)
        }
        _ => {}
    }
    if !app.local_ready && view.is_none() && (!own || !matches!(route, Page::User(_))) {
        theme::subtle(
            ui,
            &palette,
            &gettext(locale, "Connect Spotify to see this profile."),
        );
        super::settings::spotify_access_control(app, ui);
    } else if page.id == id
        && let Loadable::Failed(error) = &page.view
    {
        // The read failed: say so and offer it again, rather than show a
        // profile with nothing on it.
        widgets::error_row(ui, app, error, Some(route.clone()));
    } else if page.id == id && page.view.is_loading() {
        widgets::loading_row(ui, &palette, locale);
    }
    app.profile = page;
}

/// The listener's own public playlists, for want of a read of their profile.
/// Owners are kept as Spotify gives them, where the page's id is encoded.
fn own_public_playlists(app: &App) -> Vec<ProfileEntry> {
    let Some(me) = app.user_id() else {
        return Vec::new();
    };
    app.library
        .playlists
        .get()
        .into_iter()
        .flatten()
        .filter(|p| p.public == Some(true) && p.owner.id.as_deref() == Some(me))
        .take(50)
        .map(|p| ProfileEntry {
            page: Page::Playlist(p.id.clone()),
            name: p.name.clone(),
            image: pick_image(&p.images, 200).map(str::to_owned),
        })
        .collect()
}

fn shelf(
    app: &mut App,
    ui: &mut egui::Ui,
    id: &str,
    title: &str,
    entries: &[ProfileEntry],
    open: Option<Page>,
) {
    if entries.is_empty() {
        return;
    }
    let palette = app.palette;
    let cards = |ui: &mut egui::Ui| {
        for entry in entries {
            entry_card(app, ui, entry);
        }
    };
    match open {
        Some(page) => {
            if widgets::linked_shelf(ui, &palette, id, title, cards) {
                app.actions.push(Action::Open(page));
            }
        }
        None => widgets::shelf(ui, &palette, id, title, cards),
    }
}

/// A person or an artist in a round card, a playlist in a square one; each
/// opens its page.
fn entry_card(app: &mut App, ui: &mut egui::Ui, entry: &ProfileEntry) {
    let circular = matches!(entry.page, Page::Artist(_) | Page::User(_));
    let label = match entry.page {
        Page::Artist(_) => gettext(app.locale, "Artist"),
        Page::User(_) => gettext(app.locale, "Profile"),
        _ => gettext(app.locale, "Playlist"),
    };
    if widgets::card(
        ui,
        app,
        entry.image.as_deref(),
        &entry.name,
        &label,
        CardCover {
            circular,
            ..Default::default()
        },
    )
    .clicked
    {
        app.actions.push(Action::Open(entry.page.clone()));
    }
}

/// A shelf only the signed-in listener sees, said so under its title.
fn private_shelf(
    ui: &mut egui::Ui,
    palette: &theme::Palette,
    locale: crate::i18n::Locale,
    id: &str,
    title: &str,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    ui.add_space(8.0);
    theme::section_title(ui, palette, title);
    theme::subtle(ui, palette, &gettext(locale, "Only visible to you"));
    widgets::shelf_cards(ui, id, add_contents);
}

fn top_shelves(app: &mut App, ui: &mut egui::Ui, page: &ProfilePage) {
    let locale = app.locale;
    let palette = app.palette;
    if let Some(artists) = page.top_artists.get().filter(|items| !items.is_empty()) {
        let title = gettext(locale, "Top artists this month");
        private_shelf(ui, &palette, locale, "profile-top-artists", &title, |ui| {
            for a in artists {
                if widgets::card(
                    ui,
                    app,
                    pick_image(&a.images, 200),
                    &a.name,
                    &gettext(locale, "Artist"),
                    CardCover {
                        circular: true,
                        ..Default::default()
                    },
                )
                .clicked
                {
                    app.actions.push(Action::Open(Page::Artist(a.id.clone())));
                }
            }
        });
    }
    if let Loadable::Failed(error) = &page.top_artists {
        let title = gettext(locale, "Top artists this month");
        failed_shelf(app, ui, &page.id, &title, error);
    }
    if let Some(tracks) = page.top_tracks.get().filter(|items| !items.is_empty()) {
        let title = gettext(locale, "Top tracks this month");
        private_shelf(ui, &palette, locale, "profile-top-tracks", &title, |ui| {
            for (index, t) in tracks.iter().enumerate() {
                let response = widgets::card(
                    ui,
                    app,
                    t.image(200),
                    &t.name,
                    &t.artist_names(),
                    CardCover::square(false),
                );
                if response.play || response.clicked {
                    app.actions.push(Action::PlayUris {
                        uris: tracks.iter().map(|t| t.uri.clone()).collect(),
                        index: index as u32,
                    });
                }
            }
        });
    }
    if let Loadable::Failed(error) = &page.top_tracks {
        let title = gettext(locale, "Top tracks this month");
        failed_shelf(app, ui, &page.id, &title, error);
    }
}

/// A ranking or list that could not be read keeps its heading, says so and
/// offers it again.
fn failed_shelf(app: &mut App, ui: &mut egui::Ui, id: &str, title: &str, error: &str) {
    let palette = app.palette;
    ui.add_space(8.0);
    theme::section_title(ui, &palette, title);
    widgets::error_row(ui, app, error, Some(Page::User(id.to_owned())));
}

fn people(
    app: &mut App,
    ui: &mut egui::Ui,
    route: &Page,
    view: Option<&ProfileView>,
    filter: Option<bool>,
    rereading: bool,
    name: &str,
) {
    let palette = app.palette;
    let locale = app.locale;
    let followers = matches!(route, Page::Followers(_));
    let title = if followers {
        gettext(locale, "Followers")
    } else {
        gettext(locale, "Following")
    };
    // Headed like Your top songs: the list's name, whose it is under it.
    ui.add_space(12.0);
    theme::text(ui, title, theme::bold(30.0), palette.text);
    ui.add_space(4.0);
    theme::text(ui, name, theme::regular(13.5), palette.secondary);
    ui.add_space(12.0);
    let Some(view) = view else { return };
    let (entries, failed) = if followers {
        (&view.followers, view.followers_failed)
    } else {
        (&view.following, view.following_failed)
    };
    // A list that was not read is no empty list: say so and offer it again.
    if failed && rereading {
        widgets::loading_row(ui, &palette, locale);
        return;
    }
    if failed {
        let error = gettext(locale, "Spotify could not show this list.");
        widgets::error_row(ui, app, &error, Some(route.clone()));
        return;
    }
    if entries.is_empty() {
        theme::subtle(ui, &palette, &gettext(locale, "No public list to show."));
        return;
    }
    let artist = |e: &ProfileEntry| matches!(e.page, Page::Artist(_));
    let mixed = entries.iter().any(artist) && entries.iter().any(|e| !artist(e));
    if mixed {
        if let Some(value) = widgets::chips(
            ui,
            &palette,
            &[
                (None, &pgettext(locale, "filter", "All")),
                (Some(true), &gettext(locale, "Artists")),
                (Some(false), &gettext(locale, "Profiles")),
            ],
            filter,
        ) {
            app.actions.push(Action::FilterPeople(value));
        }
        ui.add_space(10.0);
    }
    // Round cards in a grid, as the shelf on the profile draws them.
    widgets::grid(ui, |ui| {
        for entry in entries
            .iter()
            .filter(|e| !mixed || filter.is_none_or(|want| want == artist(e)))
        {
            entry_card(app, ui, entry);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::{Image, Owner, Playlist, User};

    fn test_app() -> App {
        let root = std::env::temp_dir().join(format!(
            "spotifast-profile-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        App::new(
            &crate::backend::Waker::default(),
            crate::paths::AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            crate::settings::Settings::default(),
            crate::app::AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
                autostart: false,
            },
        )
    }

    /// The text `route` draws.
    fn drawn(app: &mut App, id: &str, route: &Page) -> Vec<String> {
        drawn_by(app, |app, ui| show(app, ui, id, route))
    }

    /// The text `draw` puts on screen.
    fn drawn_by(app: &mut App, mut draw: impl FnMut(&mut App, &mut egui::Ui)) -> Vec<String> {
        fn texts(shape: &egui::epaint::Shape, found: &mut Vec<String>) {
            match shape {
                egui::epaint::Shape::Text(text) => found.push(text.galley.text().to_owned()),
                egui::epaint::Shape::Vec(shapes) => {
                    shapes.iter().for_each(|shape| texts(shape, found));
                }
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 2000.0),
                )),
                ..Default::default()
            },
            |ui| draw(app, ui),
        );
        output.textures_delta.clear();
        let mut found = Vec::new();
        output
            .shapes
            .iter()
            .for_each(|clipped| texts(&clipped.shape, &mut found));
        found
    }

    /// A playlist opened from a profile shows its card's cover and name at
    /// once, keeps that cover until the page's larger one is ready, and
    /// names no owner the card did not give.
    #[test]
    fn a_playlist_opened_from_a_profile_opens_on_its_card() {
        use super::super::collection::{HeroArt, hero_images};
        let card = "https://mosaic.scdn.co/300/aa";
        let mut app = test_app();
        app.profile = ProfilePage {
            id: "ana".into(),
            view: Loadable::Loaded(ProfileView {
                playlists: Some(vec![ProfileEntry {
                    page: Page::Playlist("trip".into()),
                    name: "Road trip".into(),
                    image: Some(card.into()),
                }]),
                ..Default::default()
            }),
            ..Default::default()
        };
        let preview = app.profile_playlist("trip").expect("on the profile");
        assert_eq!(preview.name, "Road trip");
        assert_eq!(preview.uri, "spotify:playlist:trip");
        assert_eq!(preview.owner, Owner::default());
        let art = HeroArt::of(&app);
        let opened = hero_images(&preview.images, None, false, art);
        assert_eq!(opened.image, Some(card));
        assert!(app.profile_playlist("elsewhere").is_none());

        app.playlist_pages.insert(
            "trip".into(),
            crate::model::PlaylistPage {
                playlist: Loadable::Loading,
                ..Default::default()
            },
        );
        let shown = drawn_by(&mut app, |app, ui| {
            super::super::collection::playlist(app, ui, "trip");
        });
        assert!(shown.iter().any(|text| text == "Road trip"), "{shown:?}");
        assert!(!shown.iter().any(|text| text == "Spotify"), "{shown:?}");

        let read = vec![
            Image {
                url: "https://i.scdn.co/image/large".into(),
                width: Some(640),
                height: Some(640),
            },
            Image {
                url: "https://i.scdn.co/image/small".into(),
                width: Some(60),
                height: Some(60),
            },
        ];
        let images = hero_images(&read, Some(preview.images.as_slice()), false, art);
        assert_eq!(images.previous, Some(card));
        assert_eq!(images.thumbnail, Some(card));
        app.backend.shutdown();
    }

    /// Spotify names a playlist's owner by the raw account id, which the
    /// listener's own page keeps encoded.
    #[test]
    fn the_listeners_own_public_playlists_show_under_any_account_id() {
        let mut app = test_app();
        app.user = Some(User {
            id: "zoé".into(),
            ..Default::default()
        });
        let playlist = |id: &str, owner: &str, public: bool| Playlist {
            id: id.into(),
            name: id.into(),
            public: Some(public),
            owner: Owner {
                id: Some(owner.into()),
                ..Default::default()
            },
            ..Default::default()
        };
        app.library.playlists = Loadable::Loaded(vec![
            playlist("mine", "zoé", true),
            playlist("private", "zoé", false),
            playlist("theirs", "ana", true),
        ]);
        assert!(app.is_me("zo%C3%A9"));
        let shown: Vec<Page> = own_public_playlists(&app)
            .into_iter()
            .map(|entry| entry.page)
            .collect();
        assert_eq!(shown, vec![Page::Playlist("mine".into())]);
        app.backend.shutdown();
    }

    /// A list that was not read is no empty list: the profile keeps its
    /// heading, says so and offers it again, and while it is read again
    /// says only that.
    #[test]
    fn a_list_that_was_not_read_says_so_on_the_profile() {
        let mut app = test_app();
        app.local_ready = true;
        app.profile = ProfilePage {
            id: "ana".into(),
            view: Loadable::Loaded(ProfileView {
                followers_failed: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let route = Page::User("ana".into());
        let error = "Spotify could not show this list.";
        let shown = drawn(&mut app, "ana", &route);
        assert!(shown.iter().any(|text| text == "Followers"), "{shown:?}");
        assert_eq!(
            shown.iter().filter(|text| *text == error).count(),
            1,
            "only the list that was not read: {shown:?}"
        );
        assert!(!shown.iter().any(|text| text == "Following"), "{shown:?}");

        app.profile.rereading = true;
        let shown = drawn(&mut app, "ana", &route);
        assert!(shown.iter().any(|text| text == "Followers"), "{shown:?}");
        assert!(!shown.iter().any(|text| text == error), "{shown:?}");
        app.backend.shutdown();
    }

    /// A profile that was read stays on show while the playback session
    /// is away, without asking to connect.
    #[test]
    fn a_profile_that_was_read_stays_on_show_without_the_session() {
        let mut app = test_app();
        app.local_ready = false;
        app.profile = ProfilePage {
            id: "ana".into(),
            view: Loadable::Loaded(ProfileView {
                user: crate::session_reads::UserProfile {
                    name: Some("Ana Lima".into()),
                    image_url: None,
                },
                followers_count: Some(3),
                ..Default::default()
            }),
            ..Default::default()
        };
        let shown = drawn(&mut app, "ana", &Page::User("ana".into()));
        assert!(
            shown.iter().any(|text| text.contains("Ana Lima")),
            "{shown:?}"
        );
        assert!(
            shown.iter().any(|text| text.contains("3 followers")),
            "{shown:?}"
        );
        let connect = "Connect Spotify to see this profile.";
        assert!(!shown.iter().any(|text| text == connect), "{shown:?}");
        app.backend.shutdown();
    }

    /// Names found elsewhere are kept under the raw account id; the page
    /// keeps it encoded.
    #[test]
    fn a_profile_takes_a_name_found_elsewhere_under_any_account_id() {
        let mut app = test_app();
        app.local_ready = true;
        app.user_names
            .insert("zoé".into(), Some("Zoé Martin".into()));
        app.profile = ProfilePage {
            id: "zo%C3%A9".into(),
            view: Loadable::Loading,
            ..Default::default()
        };
        let shown = drawn(&mut app, "zo%C3%A9", &Page::User("zo%C3%A9".into()));
        assert!(
            shown.iter().any(|text| text.contains("Zoé Martin")),
            "{shown:?}"
        );
        app.backend.shutdown();
    }
}
