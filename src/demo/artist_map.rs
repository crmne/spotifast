//! Sample data for the Connections page: invented overlaps between known
//! artists, the same ones every time.

use super::artist;
use crate::api::models::Artist;
use crate::app::App;
use crate::artist_map::{ArtistMaps, MapAction, View};
use crate::model::{Action, Page};

/// More artists than the rest of the demo needs, in an order that runs from
/// one taste to the next. The first eight are the demo's own.
const MORE: &[&str] = &[
    "Caribou",
    "Tycho",
    "Ólafur Arnalds",
    "Kelly Lee Owens",
    "Thundercat",
    "Hiatus Kaiyote",
    "BADBADNOTGOOD",
    "Loyle Carner",
    "Greentea Peng",
    "Men I Trust",
    "Mount Kimbie",
    "Aphex Twin",
    "Boards of Canada",
    "Max Richter",
    "Kiasmos",
    "Rival Consoles",
    "Kamasi Washington",
    "Yussef Dayes",
    "Tom Misch",
    "Jordan Rakei",
    "Michael Kiwanuka",
    "Cleo Sol",
    "Arlo Parks",
    "Crumb",
    "Mild High Club",
    "Bicep",
    "Overmono",
    "Daphni",
    "Joy Orbison",
    "Burial",
    "A Winged Victory for the Sullen",
    "Hania Rani",
    "GoGo Penguin",
    "Portico Quartet",
];

/// How many artists each list names.
const LISTED: usize = 16;

fn listener(index: usize) -> Artist {
    let mut artist = artist(index);
    if let Some(name) = index.checked_sub(super::ARTISTS.len()) {
        artist.name = MORE[name].into();
    }
    artist
}

/// The artists `index`'s fans also like: the demo artist page's own list for
/// the first, and those with a similar taste, unevenly, for the others.
fn related(index: usize) -> Vec<Artist> {
    let count = super::ARTISTS.len() + MORE.len();
    if index == 0 {
        return (1..=LISTED).map(listener).collect();
    }
    let mut others: Vec<usize> = (0..count).filter(|other| *other != index).collect();
    others.sort_by_key(|&other| {
        let apart = index.abs_diff(other) % 12;
        let far = index.abs_diff(other) / 6;
        let taste = (index * 31 + other * 17) % 7;
        (apart * 2 + far * 3 + taste, other)
    });
    others.into_iter().take(LISTED).map(listener).collect()
}

pub(super) fn populate(app: &mut App) {
    for index in 0..super::ARTISTS.len() + MORE.len() {
        app.artist_maps
            .answer(&format!("art{index}"), Ok(related(index)));
    }
}

/// The states `--demo-show` names, for the map around the demo's artist.
pub(super) fn show(app: &mut App, surface: &str) {
    let root = "art0";
    match surface {
        "artist-map-grown" => {
            app.open(Page::ArtistMap(root.into()));
            for id in ["art3", "art6"] {
                app.actions.push(Action::ArtistMap(MapAction::Select {
                    id: id.into(),
                    from: View {
                        center: egui::Vec2::ZERO,
                        zoom: 1.0,
                    },
                }));
            }
            return;
        }
        "artist-map-empty" => {
            app.artist_maps = ArtistMaps::default();
            app.artist_maps.answer(root, Ok(Vec::new()));
        }
        "artist-map-loading" | "artist-map-error" => {
            app.artist_maps = ArtistMaps::default();
            app.artist_pages.remove(root);
        }
        _ => return,
    }
    app.open(Page::ArtistMap(root.into()));
    if surface == "artist-map-error" {
        app.artist_maps
            .answer(root, Err("Spotify did not answer in time".into()));
    }
}

#[cfg(test)]
mod tests {
    use egui::accesskit::{self, Role};

    use super::*;
    use crate::app::AppOptions;
    use crate::artist_map::Status;
    use crate::paths::AppDirs;
    use crate::settings::Settings;

    fn demo(name: &str) -> (egui::Context, App) {
        let root =
            std::env::temp_dir().join(format!("spotifast-map-ui-{name}-{}", std::process::id()));
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let waker = crate::backend::Waker::default();
        waker.attach(&ctx);
        let mut app = App::new(
            &waker,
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
        app.attach(&ctx);
        super::super::populate(&mut app);
        app.reveal_theme_changes = false;
        // Every frame shows where the blobs end up.
        app.motion.pin(true);
        (ctx, app)
    }

    /// Draws the whole window once, applying what it asks for.
    fn frame(
        ctx: &egui::Context,
        app: &mut App,
        size: egui::Vec2,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ui| app.frame_ui(ui),
        );
        output.textures_delta.clear();
        output
    }

    const NORMAL: egui::Vec2 = egui::vec2(1280.0, 800.0);

    fn node(output: &egui::FullOutput, label: &str) -> (accesskit::NodeId, accesskit::Node) {
        let tree = output
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("a screen-reader tree");
        tree.nodes
            .iter()
            .find(|(_, node)| {
                // Plain text is a node's value, a control's name its label.
                let named = |found: Option<&str>| found.is_some_and(|text| text.starts_with(label));
                named(node.label()) || named(node.value())
            })
            .cloned()
            .unwrap_or_else(|| {
                let labels: Vec<_> = tree.nodes.iter().filter_map(|(_, n)| n.label()).collect();
                panic!("no {label:?} among {labels:?}")
            })
    }

    fn activate(target: accesskit::NodeId, action: accesskit::Action) -> egui::Event {
        egui::Event::AccessKitActionRequest(accesskit::ActionRequest {
            target_tree: accesskit::TreeId::ROOT,
            target_node: target,
            action,
            data: None,
        })
    }

    fn click(ctx: &egui::Context, app: &mut App, label: &str) {
        let output = frame(ctx, app, NORMAL, vec![]);
        let target = node(&output, label).0;
        frame(
            ctx,
            app,
            NORMAL,
            vec![activate(target, accesskit::Action::Click)],
        );
        frame(ctx, app, NORMAL, vec![]);
    }

    #[test]
    fn sample_lists_are_repeatable_and_name_each_artist_once() {
        for index in 0..super::super::ARTISTS.len() + MORE.len() {
            let ids: Vec<_> = related(index).into_iter().map(|a| a.id).collect();
            let unique: std::collections::HashSet<_> = ids.iter().collect();
            assert_eq!(unique.len(), LISTED);
            assert!(!ids.contains(&format!("art{index}")));
        }
    }

    #[test]
    fn the_artist_page_opens_the_map_and_blobs_open_their_connections() {
        let (ctx, mut app) = demo("opens");
        app.open(Page::Artist("art0".into()));
        click(&ctx, &mut app, "Connections");
        assert_eq!(app.page(), &Page::ArtistMap("art0".into()));

        let output = frame(&ctx, &mut app, NORMAL, vec![]);
        let (_, blob) = node(&output, "Khruangbin: ");
        assert_eq!(blob.role(), Role::Button);
        assert!(blob.label().unwrap().ends_with("connections on this map"));

        click(&ctx, &mut app, "Khruangbin: ");
        let map = app.artist_maps.map("art0").unwrap();
        assert_eq!(map.selected().artist.name, "Khruangbin");
        assert!(map.selected().expanded);
        click(&ctx, &mut app, "Previous artist");
        let map = app.artist_maps.map("art0").unwrap();
        assert_eq!(map.selected().artist.name, "Bonobo");
        click(&ctx, &mut app, "Go to artist");
        assert_eq!(app.page(), &Page::Artist("art0".into()));
        app.backend.shutdown();
    }

    #[test]
    fn keys_reach_every_blob_and_zoom_the_map() {
        let (ctx, mut app) = demo("keys");
        app.open(Page::ArtistMap("art0".into()));
        let output = frame(&ctx, &mut app, NORMAL, vec![]);
        let blob = node(&output, "Nils Frahm: ").0;
        frame(
            &ctx,
            &mut app,
            NORMAL,
            vec![activate(blob, accesskit::Action::Focus)],
        );
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, &mut app, NORMAL, vec![key(egui::Key::Enter)]);
        frame(&ctx, &mut app, NORMAL, vec![]);
        let size = egui::vec2(800.0, 600.0);
        let now = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let map = app.artist_maps.map("art0").unwrap();
        assert_eq!(map.selected().artist.name, "Nils Frahm");
        let before = map.framed(size, now);
        for _ in 0..3 {
            frame(&ctx, &mut app, NORMAL, vec![key(egui::Key::Plus)]);
        }
        let map = app.artist_maps.map("art0").unwrap();
        assert!(map.view(size, now).zoom > before.zoom);
        app.backend.shutdown();
    }

    #[test]
    fn a_settled_map_asks_for_no_more_frames() {
        let (ctx, mut app) = demo("idle");
        app.remote = None;
        app.motion.pin(false);
        app.open(Page::ArtistMap("art0".into()));
        frame(&ctx, &mut app, NORMAL, vec![]);
        let moving = |app: &App| {
            let map = app.artist_maps.map("art0").unwrap();
            map.moving(std::time::Instant::now())
        };
        assert!(moving(&app));
        std::thread::sleep(std::time::Duration::from_millis(600));
        // One frame ends the movement; the next has nothing left to ask for.
        frame(&ctx, &mut app, NORMAL, vec![]);
        frame(&ctx, &mut app, NORMAL, vec![]);
        assert!(!moving(&app));
        let causes = ctx.repaint_causes();
        assert!(
            !causes.iter().any(|cause| cause.file.contains("artist_map")),
            "the map keeps the app awake: {causes:?}"
        );
        app.backend.shutdown();
    }

    #[test]
    fn every_state_draws_in_narrow_and_normal_windows() {
        let (ctx, mut app) = demo("states");
        for (surface, label) in [
            ("artist-map-grown", "Zoom in"),
            ("artist-map-empty", "No connections found"),
            ("artist-map-loading", "Loading…"),
            ("artist-map-error", "Retry"),
        ] {
            show(&mut app, surface);
            for size in [NORMAL, egui::vec2(480.0, 620.0)] {
                for _ in 0..2 {
                    frame(&ctx, &mut app, size, vec![]);
                }
                let output = frame(&ctx, &mut app, size, vec![]);
                node(&output, label);
            }
        }
        assert!(matches!(app.artist_maps.status("art0"), Status::Failed(_)));
        click(&ctx, &mut app, "Retry");
        assert_eq!(app.artist_maps.status("art0"), Status::Loading);
        app.backend.shutdown();
    }
}
