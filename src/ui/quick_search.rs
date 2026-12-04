//! Quick search (#507): Ctrl+K (Cmd+K on macOS) opens a search box over the
//! page. Typing searches as the top bar's field does, sharing its query and
//! results; Up and Down choose a song and Enter or a click plays it.

use egui::{Align2, CornerRadius, Frame, Margin, Rect, Sense, Stroke, Vec2, pos2, vec2};

use crate::api::models::Track;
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
    let field_id = egui::Id::new("quick-search");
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
    let (down, up, enter) = ctx.input_mut(|input| {
        (
            input.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
            input.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
            input.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
        )
    });
    let last_row = songs.len().saturating_sub(1);
    chosen = (chosen + down).saturating_sub(up).min(last_row);

    let mut play = enter.then_some(chosen).filter(|_| !songs.is_empty());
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
            }
            if app.search.query.trim().is_empty() {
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
            let art = app.backend.art();
            for (index, track) in songs.iter().enumerate() {
                if song_row(ui, &palette, art, track, index == chosen).clicked() {
                    play = Some(index);
                }
            }
        });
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
    } else if response.should_close() {
        app.actions.push(Action::CloseDialog);
    }
}

/// The first songs of the latest search results.
fn songs(app: &App) -> Vec<Track> {
    match &app.search.results {
        Loadable::Loaded(results) => results
            .tracks
            .iter()
            .flat_map(|page| page.items.iter())
            .filter(|track| !track.uri.is_empty())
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
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, chosen, &label)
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
        app.actions.clear();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))),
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
            ctx.memory(|memory| memory.has_focus(egui::Id::new("quick-search"))),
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
}
