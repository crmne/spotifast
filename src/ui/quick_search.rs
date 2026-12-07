//! Quick search (#507): Ctrl+K (Cmd+K on macOS) opens a search box over the
//! page. Typing searches as the top bar's field does, sharing its query and
//! results; Up and Down choose a song and Enter or a click plays it.

use egui::{Align2, CornerRadius, Frame, Margin, Rect, Sense, Stroke, Vec2, pos2, vec2};

use crate::api::models::{PlayableItem, Track};
use crate::app::App;
use crate::i18n::gettext;
use crate::model::{Action, Loadable};
use crate::theme::{self, Icon, Palette};

/// How many songs the box lists.
const ROWS: usize = 8;
const ROW_HEIGHT: f32 = 48.0;

pub(super) fn show(app: &mut App, ctx: &egui::Context) {
    let palette = app.palette;
    let locale = app.locale;
    let field_id = egui::Id::unique("quick-search");
    let chosen_id = field_id.with("chosen");
    let songs = songs(app);

    // The chosen row lasts while the box is drawn; a gap in frames means it
    // has just opened, so the choice starts again at the top.
    let frame_nr = ctx.cumulative_frame_nr();
    let last = ctx
        .data(|data| data.get_temp::<(u64, usize)>(chosen_id))
        .filter(|(drawn, _)| frame_nr.saturating_sub(*drawn) <= 1);
    let mut chosen = last.map_or(0, |(_, chosen)| chosen);
    if last.is_none() {
        // As Ctrl+F does, select the query so typing replaces it. Set before
        // the field draws, so a character arriving this frame sees it.
        let mut state = egui::TextEdit::load_state(ctx, field_id).unwrap_or_default();
        let end = app.search.query.chars().count();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(end),
            )));
        state.store(ctx, field_id);
    }
    // The field keeps focus for as long as the box is open.
    ctx.memory_mut(|memory| memory.request_focus(field_id));

    // Taken before the field sees them: a single-line field gives up focus
    // on Enter.
    // The arrows apply in the order they came, each kept within the rows.
    let last_row = songs.len().saturating_sub(1);
    let mut moved = false;
    let enter = ctx.input_mut(|input| {
        input.events.retain(|event| match event {
            egui::Event::Key {
                key: key @ (egui::Key::ArrowDown | egui::Key::ArrowUp),
                modifiers,
                pressed: true,
                ..
            } if modifiers.matches_logically(egui::Modifiers::NONE) => {
                chosen = if *key == egui::Key::ArrowDown {
                    (chosen + 1).min(last_row)
                } else {
                    chosen.saturating_sub(1)
                };
                moved = true;
                false
            }
            _ => true,
        });
        input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
    });
    chosen = chosen.min(last_row);

    let mut play = None;
    let mut rows_drawn = false;
    let width = (ctx.content_rect().width() - 48.0).clamp(240.0, 560.0);
    let frame = Frame::new()
        .fill(palette.overlay)
        .stroke(Stroke::new(1.0, palette.outline))
        .corner_radius(CornerRadius::same(theme::RADIUS + 4))
        .inner_margin(Margin::same(12))
        .shadow(egui::epaint::Shadow {
            offset: [0, 10],
            blur: 40,
            spread: 0,
            color: palette.shadow,
        });
    // Anchored near the top, so the box does not move as results come and go.
    let area = egui::Modal::default_area(field_id.with("area"))
        .anchor(Align2::CENTER_TOP, vec2(0.0, 72.0));
    let response = egui::Modal::new(field_id.with("modal"))
        .area(area)
        .frame(frame)
        .backdrop_color(egui::Color32::from_black_alpha(if palette.dark {
            150
        } else {
            80
        }))
        .show(ctx, |ui| {
            ui.set_width(width);
            let before = app.search.query.clone();
            let selected = egui::TextEdit::load_state(ui.ctx(), field_id)
                .and_then(|state| state.cursor.char_range())
                .is_some_and(|range| !range.is_empty());
            super::widgets::search_field(
                ui,
                &palette,
                locale,
                field_id,
                &mut app.search.query,
                &gettext(locale, "What do you want to play?"),
                width,
            );
            // As in the top bar: typing over a selection, or emptying the
            // field, starts a new query, and a pause in typing searches.
            if app.search.query != before {
                if selected || app.search.query.is_empty() {
                    app.actions.push(Action::EndSearchRun);
                }
                app.search.typed_at = Some(std::time::Instant::now());
                chosen = 0;
                moved = true;
            }
            // A pasted link is not searched for; Enter opens it instead.
            let query = app.search.query.trim();
            if query.is_empty() || crate::link::parse(query).is_some() {
                return;
            }
            ui.add_space(8.0);
            if songs.is_empty() {
                if app.search.catalogue_pending || app.search.typed_at.is_some() {
                    super::widgets::loading_row(ui, &palette, locale);
                } else if let Some(error) = app.search.error.clone() {
                    super::widgets::error_row(ui, app, &error, None);
                } else if matches!(app.search.results, Loadable::Loaded(_)) {
                    // Translators: {query} is the text the user searched for.
                    let text = gettext(locale, "No results for “{query}”")
                        .replace("{query}", &app.search.committed);
                    theme::text(ui, text, theme::regular(13.5), palette.secondary);
                }
                return;
            }
            // At a large zoom the rows can outgrow the window; they scroll
            // within it, keeping the chosen one in view.
            let room = ui.ctx().content_rect().bottom() - ui.cursor().top() - 36.0;
            let art = app.backend.art();
            let mut rows = egui::ScrollArea::vertical()
                .max_height(room.max(ROW_HEIGHT))
                .auto_shrink([false, true]);
            // Reopened, the first song is chosen, so the rows start at the top.
            if last.is_none() {
                rows = rows.vertical_scroll_offset(0.0);
            }
            crate::autoscroll::show(
                ui,
                "quick-search-rows",
                rows,
                egui::Vec2b::new(false, true),
                |ui| {
                    for (index, track) in songs.iter().enumerate() {
                        let row = song_row(ui, &palette, art, track, index == chosen);
                        if index == chosen && moved {
                            row.scroll_to_me(None);
                        }
                        if row.clicked() {
                            play = Some(index);
                        }
                    }
                },
            );
            rows_drawn = true;
        });
    // Enter plays the row highlighted once the field has had its say, and
    // only when rows are shown: an emptied query hides the old results.
    if enter && rows_drawn {
        play = play.or(Some(chosen));
    }
    // Enter on a pasted link opens what it points at, as in the top bar.
    let link = enter && crate::link::parse(app.search.query.trim()).is_some();
    ctx.data_mut(|data| data.insert_temp(chosen_id, (frame_nr, chosen)));
    app.dialog_rect = Some(response.response.rect);
    if let Some(track) = play.and_then(|index| songs.get(index)) {
        // A song plays on its own and Spotify continues with what follows
        // it, as a song picked from the Search page does.
        app.actions.push(Action::PlayUris {
            uris: vec![track.uri.clone()],
            index: 0,
        });
        app.actions.push(Action::CloseDialog);
    } else if link {
        app.actions.push(Action::Search(app.search.query.clone()));
        app.actions.push(Action::CloseDialog);
    } else if response.should_close() {
        app.actions.push(Action::CloseDialog);
    }
}

/// The first songs of the latest search results that can play here.
fn songs(app: &App) -> Vec<Track> {
    match &app.search.results {
        Loadable::Loaded(results) => results
            .tracks
            .iter()
            .flat_map(|page| page.items.iter())
            .filter(|track| app.row_playable(&PlayableItem::Track((*track).clone())))
            .take(ROWS)
            .cloned()
            .collect(),
        _ => Vec::new(),
    }
}

/// A song: cover, title and artists. The chosen row is marked by an
/// outline and a play icon as well as its fill, so it does not rely on
/// colour alone.
fn song_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    art: &crate::images::ArtLoader,
    track: &Track,
    chosen: bool,
) -> egui::Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::click());
    if ui.is_rect_visible(rect) {
        if response.hovered() || chosen {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(6), palette.surface_hover);
        }
        if chosen {
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(6),
                Stroke::new(1.5, palette.text.gamma_multiply(0.6)),
                egui::StrokeKind::Inside,
            );
            let center = pos2(rect.right() - 22.0, rect.center().y);
            Icon::PlayFilled
                .image(palette.text, 14.0)
                .paint_at(ui, Rect::from_center_size(center, Vec2::splat(14.0)));
        }
        let cover =
            Rect::from_min_size(pos2(rect.left() + 8.0, rect.top() + 6.0), Vec2::splat(36.0));
        super::widgets::paint_cover(
            ui,
            palette,
            track.image(64),
            cover,
            4.0,
            Icon::Music,
            Some(art),
        );
        let x = cover.right() + 12.0;
        let right = rect.right() - 44.0;
        let line = |text: &str, font, color, top: f32| {
            let galley = crate::bidi::layout(
                ui.painter(),
                text,
                font,
                color,
                (right - x).max(0.0),
                1,
                Some(crate::bidi::ELLIPSIS),
            );
            let text_rect = Rect::from_min_max(pos2(x, top), pos2(right, top + galley.size().y));
            ui.painter()
                .galley(crate::bidi::galley_pos(text_rect, &galley), galley, color);
        };
        line(
            &track.name,
            theme::regular(14.0),
            palette.text,
            rect.top() + 7.0,
        );
        line(
            &track.artist_names(),
            theme::regular(12.5),
            palette.secondary,
            rect.top() + 26.0,
        );
    }
    let label = format!("{}, {}", track.name, track.artist_names());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, chosen, &label)
    });
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::AppOptions;
    use crate::model::Dialog;
    use crate::paths::AppDirs;
    use crate::settings::Settings;

    fn app(name: &str) -> App {
        let root = std::env::temp_dir().join(format!(
            "spotifast-quick-search-{name}-{}",
            std::process::id()
        ));
        let mut app = App::new(
            &crate::backend::Waker::default(),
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
        crate::demo::populate(&mut app);
        app.dialog = Some(Dialog::QuickSearch);
        app
    }

    /// Draws the box for one frame and returns the actions it asked for.
    fn frame(ctx: &egui::Context, app: &mut App, events: Vec<egui::Event>) -> String {
        frame_height(ctx, app, events, 800.0)
    }

    fn frame_height(
        ctx: &egui::Context,
        app: &mut App,
        events: Vec<egui::Event>,
        height: f32,
    ) -> String {
        app.actions.clear();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, height))),
                events,
                ..Default::default()
            },
            |ui| show(app, ui.ctx()),
        );
        output.textures_delta.clear();
        format!("{:?}", app.actions)
    }

    fn press(key: egui::Key) -> Vec<egui::Event> {
        vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]
    }

    #[test]
    fn arrows_choose_a_song_and_enter_plays_it_alone() {
        let ctx = egui::Context::default();
        let mut app = app("play");
        let uris: Vec<String> = songs(&app).into_iter().map(|track| track.uri).collect();
        assert!(uris.len() >= 3, "the demo search has songs to choose");

        // A new area measures itself on its first frame.
        assert_eq!(frame(&ctx, &mut app, vec![]), "[]");
        assert_eq!(frame(&ctx, &mut app, vec![]), "[]");
        assert!(
            ctx.memory(|memory| memory.has_focus(egui::Id::unique("quick-search"))),
            "the field has focus once the box is open"
        );
        // Up at the first song stays there; Down twice and Up once lands
        // on the second.
        frame(&ctx, &mut app, press(egui::Key::ArrowUp));
        frame(&ctx, &mut app, press(egui::Key::ArrowDown));
        frame(&ctx, &mut app, press(egui::Key::ArrowDown));
        frame(&ctx, &mut app, press(egui::Key::ArrowUp));
        assert_eq!(
            frame(&ctx, &mut app, press(egui::Key::Enter)),
            format!(
                "{:?}",
                [
                    Action::PlayUris {
                        uris: vec![uris[1].clone()],
                        index: 0,
                    },
                    Action::CloseDialog,
                ]
            )
        );
        app.backend.shutdown();
    }

    #[test]
    fn opening_again_chooses_the_first_song() {
        let ctx = egui::Context::default();
        let mut app = app("reopen");
        let first = songs(&app)[0].uri.clone();
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, press(egui::Key::ArrowDown));
        // Frames without the box: it was closed.
        for _ in 0..2 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
            output.textures_delta.clear();
        }
        frame(&ctx, &mut app, vec![]);
        assert!(
            frame(&ctx, &mut app, press(egui::Key::Enter)).contains(&format!("{first:?}")),
            "Enter plays the first song"
        );
        app.backend.shutdown();
    }

    #[test]
    fn typing_replaces_the_query_and_searches_after_a_pause() {
        let ctx = egui::Context::default();
        let mut app = app("type");
        assert_eq!(app.search.query, "Bonobo");
        // Typed in the frame the box opens, as right after Ctrl+K.
        assert_eq!(
            frame(&ctx, &mut app, vec![egui::Event::Text("k".into())]),
            format!("{:?}", [Action::EndSearchRun]),
            "typing over the selected query starts a new one"
        );
        assert_eq!(app.search.query, "k");
        assert!(
            app.search.typed_at.is_some(),
            "the search waits for a pause, as in the top bar"
        );
        app.backend.shutdown();
    }

    #[test]
    fn escape_closes_the_box_without_playing() {
        let ctx = egui::Context::default();
        let mut app = app("escape");
        frame(&ctx, &mut app, vec![]);
        assert_eq!(
            frame(&ctx, &mut app, press(egui::Key::Escape)),
            format!("{:?}", [Action::CloseDialog])
        );
        app.backend.shutdown();
    }

    #[test]
    fn enter_plays_nothing_once_the_query_is_emptied() {
        let ctx = egui::Context::default();
        let mut app = app("emptied");
        frame(&ctx, &mut app, vec![]);
        // The old results stay loaded until the pause ends, but no row shows.
        app.search.query.clear();
        assert_eq!(frame(&ctx, &mut app, press(egui::Key::Enter)), "[]");
        app.backend.shutdown();
    }

    #[test]
    fn enter_with_typing_plays_the_row_it_highlights() {
        let ctx = egui::Context::default();
        let mut app = app("type-enter");
        let first = songs(&app)[0].uri.clone();
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, press(egui::Key::ArrowDown));
        // Typing starts the choice again at the top, in the same frame.
        let mut events = vec![egui::Event::Text("k".into())];
        events.extend(press(egui::Key::Enter));
        let actions = frame(&ctx, &mut app, events);
        assert!(
            actions.contains(&format!("{first:?}")),
            "Enter plays the highlighted first song: {actions}"
        );
        app.backend.shutdown();
    }

    #[test]
    fn songs_that_cannot_play_are_left_out() {
        let mut app = app("unplayable");
        let Loadable::Loaded(results) = &mut app.search.results else {
            panic!("the demo search has results");
        };
        let tracks = &mut results.tracks.as_mut().expect("songs").items;
        tracks[0].is_playable = Some(false);
        let (gone, next) = (tracks[0].uri.clone(), tracks[1].uri.clone());
        let listed: Vec<String> = songs(&app).into_iter().map(|track| track.uri).collect();
        assert!(!listed.contains(&gone));
        assert_eq!(listed[0], next);
        app.backend.shutdown();
    }

    #[test]
    fn the_rows_scroll_inside_the_window_at_a_large_zoom() {
        let ctx = egui::Context::default();
        let mut app = app("zoom");
        // The shortest window, 520 pixels, is 400 points at 130%. The rows
        // scroll there rather than run past the bottom edge, where Down
        // could choose a song nobody can see.
        let height = 400.0;
        for _ in 0..3 {
            frame_height(&ctx, &mut app, vec![], height);
        }
        let rect = app.dialog_rect.expect("the box was drawn");
        assert!(
            rect.top() >= 0.0 && rect.bottom() <= height,
            "{rect:?} leaves a window {height} points tall"
        );
        app.backend.shutdown();
    }

    #[test]
    fn arrows_in_one_frame_apply_in_order() {
        let ctx = egui::Context::default();
        let mut app = app("order");
        let second = songs(&app)[1].uri.clone();
        frame(&ctx, &mut app, vec![]);
        // Up at the first song stays there, then Down moves to the second.
        let mut events = press(egui::Key::ArrowUp);
        events.extend(press(egui::Key::ArrowDown));
        frame(&ctx, &mut app, events);
        assert!(
            frame(&ctx, &mut app, press(egui::Key::Enter)).contains(&format!("{second:?}")),
            "Enter plays the second song"
        );
        app.backend.shutdown();
    }

    /// Whether the chosen row's outline is drawn within the rows' visible
    /// area. A row out of view is not drawn at all.
    fn chosen_row_in_view(ctx: &egui::Context, app: &mut App, height: f32) -> bool {
        app.actions.clear();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, height))),
                ..Default::default()
            },
            |ui| show(app, ui.ctx()),
        );
        output.textures_delta.clear();
        output.shapes.iter().any(|clipped| {
            matches!(&clipped.shape, egui::Shape::Rect(rect)
                if rect.stroke.width == 1.5
                    && rect.rect.height() == ROW_HEIGHT
                    && clipped.clip_rect.intersects(rect.rect))
        })
    }

    #[test]
    fn opening_again_scrolls_back_to_the_first_song() {
        let ctx = egui::Context::default();
        let mut app = app("reopen-scroll");
        let height = 400.0;
        for _ in 0..3 {
            frame_height(&ctx, &mut app, vec![], height);
        }
        let rows = songs(&app).len();
        for _ in 0..rows {
            frame_height(&ctx, &mut app, press(egui::Key::ArrowDown), height);
        }
        for _ in 0..3 {
            frame_height(&ctx, &mut app, vec![], height);
        }
        for _ in 0..2 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
            output.textures_delta.clear();
        }
        // The first song is chosen again, and scrolled to where it shows.
        for _ in 0..3 {
            frame_height(&ctx, &mut app, vec![], height);
        }
        assert!(chosen_row_in_view(&ctx, &mut app, height));
        app.backend.shutdown();
    }

    #[test]
    fn enter_on_a_pasted_link_opens_it() {
        let ctx = egui::Context::default();
        let mut app = app("link");
        let link = "https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC";
        frame(&ctx, &mut app, vec![egui::Event::Paste(link.into())]);
        assert_eq!(app.search.query, link);
        assert_eq!(
            frame(&ctx, &mut app, press(egui::Key::Enter)),
            format!("{:?}", [Action::Search(link.into()), Action::CloseDialog]),
            "the link opens, not a song from the last search"
        );
        app.backend.shutdown();
    }
}
