//! lyrics and translations beside the library and in the full-screen player.

use egui::{Align, Layout, Margin, Sense};

use crate::app::App;
use crate::model::{Action, Loadable};
use crate::theme::{self, Icon};

use super::widgets;

const LINE_SIZE: f32 = 24.0;
/// The space under a line, and the size of its translation, as shares of
/// the line size: 17 and 15 at the side sheet's 24.
const LINE_GAP: f32 = 17.0 / LINE_SIZE;
const ECHO_SIZE: f32 = 15.0 / LINE_SIZE;
/// How long a line takes to light up or fade.
const LIGHT_UP_SECONDS: f32 = 0.28;

/// How brightly a line that is not being sung shows, by how many lines it
/// is from the one that is: the words recede from the line in hand.
fn recede(distance: usize) -> f32 {
    match distance {
        0 | 1 => 0.46,
        2 => 0.36,
        _ => 0.28,
    }
}

fn blend(from: egui::Color32, to: egui::Color32, t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    egui::Color32::from(egui::Rgba::from(from) * (1.0 - t) + egui::Rgba::from(to) * t)
}

pub fn side_panel(app: &mut App, ui: &mut egui::Ui) {
    let house = app.palette;
    app.palette = super::sheet_palette(app, ui.ctx());
    let palette = app.palette;
    let mut frame = super::sheet(
        ui.ctx(),
        &palette,
        Margin {
            left: 12,
            right: 3,
            top: 10,
            bottom: 12,
        },
    );
    frame.outer_margin.left = 0;
    let panel = egui::Panel::right("lyrics-panel")
        .resizable(true)
        .default_size(app.settings.lyrics_width)
        .size_range(340.0..=(ui.available_width() - 420.0).clamp(340.0, 640.0))
        .show_separator_line(false)
        .frame(frame);
    let response = panel.show(ui, |ui| {
        if !app.show_queue_panel {
            // the outermost right pane keeps clear of the caption buttons.
            ui.add_space((super::caption_height(ui.ctx()) - 14.0).max(0.0));
        }
        let wrap = !app.lyrics_following && ui.available_width() < 410.0;
        super::sheet_head(ui, &palette, "Lyrics", |ui| {
            let (rest, hover) = (palette.secondary, palette.text);
            if theme::icon_button(ui, Icon::X, 17.0, rest, hover, "Close").clicked() {
                app.actions.push(Action::ToggleLyricsPanel);
            }
            if !wrap {
                ui.add_space(4.0);
                ui.spacing_mut().item_spacing.x = 6.0;
                toggles(app, ui);
            }
        });
        if wrap {
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                toggles(app, ui);
            });
        }
        ui.add_space(10.0);
        let rect = ui.available_rect_before_wrap();
        if !app.stage_open {
            ui.horizontal_top(|ui| {
                ui.add_space(2.0);
                ui.vertical(|ui| contents(app, ui, LINE_SIZE));
            });
        }
        let head = rect.with_max_y(rect.top() + 30.0);
        widgets::paint_melt(ui.painter(), head, palette.window, widgets::Melt::Up);
        // the words dissolve before they reach the player.
        let mut foot = rect;
        foot.min.y = rect.bottom() - super::collection::PLAYER_CLEARANCE - 30.0;
        foot.max.y = rect.bottom() - 40.0;
        widgets::paint_melt(ui.painter(), foot, palette.window, widgets::Melt::Down);
        foot.min.y = foot.max.y;
        foot.max.y = rect.bottom();
        ui.painter().rect_filled(foot, 0, palette.window);
    });
    let rect = response.response.rect;
    let current_width = rect.width();
    if (app.settings.lyrics_width - current_width).abs() > 1.0 {
        app.settings.lyrics_width = current_width;
        app.actions.push(Action::SettingsChanged);
    }
    app.palette = house;
}

/// Translate, Romanize, and Follow, read left to right in that order in
/// either a left-to-right or a right-to-left row: the side panel's header
/// and the stage share them. The accent fill of a pill is the toggle's on
/// state; while the answer is on its way, a spinner stands in for the label
/// of each toggle that is waiting on it. Follow shows only once the reader
/// has scrolled away from the song.
pub(super) fn toggles(app: &mut App, ui: &mut egui::Ui) {
    if !matches!(&app.lyrics, Loadable::Loaded(Some(lyrics)) if !lyrics.instrumental) {
        return;
    }
    let palette = app.palette;
    let busy = matches!(app.translation, Loadable::Loading);
    // a toggle that changed nothing says why.
    let answer = app.current_translation();
    let nothing = |lines: &[Option<String>]| lines.iter().flatten().all(|line| line.is_empty());
    let translate_tip = if answer.is_some_and(|answer| nothing(&answer.translated)) {
        let language = crate::settings::language_label(&app.settings.lyrics_language);
        format!("These words already seem to be in {language}.")
    } else {
        "Show each line in your language.".to_string()
    };
    let romanize_tip = if answer.is_some_and(|answer| nothing(&answer.romanized)) {
        "These words are already in Latin letters."
    } else {
        "Write the lines in Latin letters, to sing along."
    };
    let mut order = [0, 1, 2];
    if ui.layout().prefer_right_to_left() {
        order.reverse();
    }
    for pill in order {
        match pill {
            0 => {
                let on = app.settings.lyrics_show_translation;
                if theme::pill_toggle(ui, &palette, "Translate", on, busy && on)
                    .on_hover_text(&translate_tip)
                    .clicked()
                {
                    app.settings.lyrics_show_translation = !on;
                    app.actions.push(Action::SettingsChanged);
                    app.request_translation();
                }
            }
            1 => {
                let on = app.settings.lyrics_romanize;
                if theme::pill_toggle(ui, &palette, "Romanize", on, busy && on)
                    .on_hover_text(romanize_tip)
                    .clicked()
                {
                    app.settings.lyrics_romanize = !on;
                    app.actions.push(Action::SettingsChanged);
                    app.request_translation();
                }
            }
            _ => {
                if !app.lyrics_following
                    && theme::pill_button(ui, &palette, "Follow", false).clicked()
                {
                    app.lyrics_following = true;
                    app.lyrics_line_shown = None;
                }
            }
        }
    }
}

/// The words themselves, at `line_size`: the side panel and the stage share it.
pub(super) fn contents(app: &mut App, ui: &mut egui::Ui, line_size: f32) {
    let palette = app.palette;
    let Some(now) = app.now_playing() else {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Mic,
            "Nothing playing",
            "Play something and its words show up here.",
        );
        return;
    };
    let lyrics = match &app.lyrics {
        Loadable::NotLoaded | Loadable::Loading => {
            widgets::loading_row(ui, &palette);
            return;
        }
        Loadable::Failed(error) => {
            let message = format!("Couldn't fetch the lyrics: {error}");
            ui.add_space(8.0);
            theme::text(ui, message, theme::regular(13.0), palette.secondary);
            ui.add_space(8.0);
            if theme::pill_button(ui, &palette, "Try again", false).clicked() {
                app.request_lyrics();
            }
            return;
        }
        Loadable::Loaded(None) => {
            widgets::empty_state(
                ui,
                &palette,
                Icon::Mic,
                "No lyrics",
                "No lyrics found for this one.",
            );
            return;
        }
        Loadable::Loaded(Some(lyrics)) if lyrics.instrumental => {
            widgets::empty_state(
                ui,
                &palette,
                Icon::Music,
                "Instrumental",
                "No words to follow on this one.",
            );
            return;
        }
        Loadable::Loaded(Some(lyrics)) => lyrics.clone(),
    };

    let translation = app.current_translation().cloned();
    let active = lyrics.active_line(now.position_ms);
    let follow = app.lyrics_following && app.lyrics_line_shown != Some(active);
    // Every line is set bold, so nothing reflows as the song moves on. The
    // line being sung is full ink; the rest recede the further they are
    // from it, the same before and after they have been sung. Words with no
    // timing have no line in hand, and all read evenly.
    // Whether the words are rewritten in Latin letters or echoed in the
    // reader's language. When that was asked for and the request failed,
    // one quiet line says so, with a way to ask again.
    let romanize = app.settings.lyrics_romanize;
    let translate = app.settings.lyrics_show_translation;
    if (romanize || translate) && matches!(app.translation, Loadable::Failed(_)) {
        ui.horizontal(|ui| {
            theme::subtle(ui, &palette, "Translation is unavailable right now.");
            if theme::pill_button(ui, &palette, "Try again", false).clicked() {
                app.retry_translation();
            }
        });
    }
    // What each line shows: the romanized line stands in for the original
    // when there is one; when there is not, the original shows, silently.
    let texts: Vec<&str> = lyrics
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let romanized = if romanize {
                translation
                    .as_ref()
                    .and_then(|translation| translation.romanized.get(index))
                    .and_then(Option::as_deref)
                    .filter(|romanized| !romanized.is_empty())
            } else {
                None
            };
            romanized.unwrap_or(line.text.as_str())
        })
        .collect();
    // Words written right to left hang from the right edge, the way they
    // are read; the column follows whichever way most of its lines run.
    let worded = texts.iter().filter(|text| !text.is_empty()).count();
    let rtl = texts
        .iter()
        .filter(|text| crate::bidi::is_rtl(text))
        .count()
        * 2
        > worded;
    let align = if rtl { Align::Max } else { Align::Min };
    // the scroll area consumes the wheel delta before returning.
    let scrolling = ui.input(|input| input.smooth_scroll_delta.y != 0.0);
    let scroll = egui::ScrollArea::vertical()
        .id_salt(("lyrics-scroll", line_size as u32))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // the scroll bar keeps a lane of its own.
            ui.set_max_width(ui.available_width() - 18.0);
            ui.with_layout(Layout::top_down(align), |ui| {
                // Before the first line there is nothing to highlight, so the
                // panel sits at the top rather than wherever it was left.
                if follow && lyrics.synced && active.is_none() {
                    let top = ui.cursor().min;
                    ui.scroll_to_rect(
                        egui::Rect::from_min_size(top, egui::vec2(1.0, 1.0)),
                        Some(Align::Min),
                    );
                }
                ui.add_space(12.0);
                // The translation under a line is its quiet echo, the same
                // colour whether the line is being sung or not; the accent
                // belongs to the main line alone.
                let quiet_translation = palette.secondary;
                for (index, line) in lyrics.lines.iter().enumerate() {
                    let is_active = active == Some(index);
                    let lit = ui.ctx().animate_bool_with_time(
                        egui::Id::new("lyric-line").with(index),
                        is_active,
                        LIGHT_UP_SECONDS,
                    );
                    let rest = if lyrics.synced {
                        recede(active.map_or(2, |active| active.abs_diff(index)))
                    } else {
                        0.86
                    };
                    let color = blend(palette.text.gamma_multiply(rest), palette.text, lit);
                    let font = theme::bold(line_size);
                    // A timed line with no words is the band playing on.
                    let text = if line.text.is_empty() && lyrics.synced {
                        "\u{266a}"
                    } else {
                        texts[index]
                    };
                    let sense = if lyrics.synced {
                        Sense::click()
                    } else {
                        Sense::hover()
                    };
                    let response = if crate::bidi::is_rtl(text) {
                        let galley = crate::bidi::layout(
                            ui.painter(),
                            text,
                            font,
                            color,
                            ui.available_width(),
                            usize::MAX,
                            None,
                        );
                        ui.add(egui::Label::new(galley).sense(sense))
                    } else {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(text)
                                    .font(font)
                                    .extra_letter_spacing(theme::tracking(line_size))
                                    .color(color),
                            )
                            .sense(sense),
                        )
                    };
                    let rect = response.rect;
                    if lyrics.synced {
                        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                        if response.clicked()
                            && let Some(at_ms) = line.at_ms
                        {
                            app.actions.push(Action::Seek(at_ms));
                            app.lyrics_following = true;
                        }
                    }
                    if is_active && follow {
                        ui.scroll_to_rect(rect, Some(Align::Center));
                    }
                    if translate
                        && let Some(Some(translated)) = translation
                            .as_ref()
                            .and_then(|translation| translation.translated.get(index))
                        && !translated.is_empty()
                    {
                        // The echo line is decoration: it takes no clicks, and
                        // the scroll still follows the main line above it.
                        ui.add_space(2.0);
                        let echo = crate::bidi::layout(
                            ui.painter(),
                            translated,
                            theme::medium((line_size * ECHO_SIZE).round()),
                            quiet_translation,
                            ui.available_width(),
                            usize::MAX,
                            None,
                        );
                        ui.add(egui::Label::new(echo).wrap());
                        ui.add_space(2.0);
                    }
                    ui.add_space(line_size * LINE_GAP);
                }
                // Words without timing can only be followed by the clock: sit
                // at the part of the text the song is probably at.
                if app.lyrics_following && !lyrics.synced && now.duration_ms > 0 {
                    let fraction =
                        (f64::from(now.position_ms) / f64::from(now.duration_ms)).clamp(0.0, 1.0);
                    let content = ui.min_rect();
                    let y = content.top() + content.height() * fraction as f32;
                    ui.scroll_to_rect(
                        egui::Rect::from_min_max(
                            egui::pos2(content.left(), y),
                            egui::pos2(content.right(), y + 1.0),
                        ),
                        Some(Align::Center),
                    );
                }
                ui.add_space(super::collection::PLAYER_CLEARANCE + 40.0);
            });
        });
    if scrolling
        && scroll.content_size.y > scroll.inner_rect.height()
        && ui.rect_contains_pointer(scroll.inner_rect)
    {
        app.lyrics_following = false;
    }
    app.lyrics_line_shown = Some(active);
}
