//! The Guess the song page: a snippet of a Liked Song plays and its name is
//! picked from four. The rules are in [`crate::guess`].

use egui::{Align2, Sense, pos2, vec2};

use crate::app::App;
use crate::guess::{Difficulty, MIN_POOL, Phase, ROUNDS};
use crate::i18n::gettext;
use crate::model::Action;
use crate::theme::{self, Icon};

use super::widgets;

const OPTION_HEIGHT: f32 = 52.0;

pub fn page(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    ui.add_space(12.0);
    theme::text(
        ui,
        gettext(locale, "Guess the song").to_string(),
        theme::bold(30.0),
        palette.text,
    );
    ui.add_space(4.0);
    theme::text(
        ui,
        gettext(
            locale,
            "A few seconds of a song from your Liked Songs play. Pick its name from the answers.",
        )
        .to_string(),
        theme::regular(13.5),
        palette.secondary,
    );
    ui.add_space(20.0);

    match app.guess.phase.clone() {
        Phase::Idle | Phase::Done => {
            if app.guess.phase == Phase::Done {
                theme::text(
                    ui,
                    gettext(locale, "Game over: {score} of {total}")
                        .replace("{score}", &app.guess.score.to_string())
                        .replace("{total}", &ROUNDS.to_string()),
                    theme::semibold(22.0),
                    palette.text,
                );
                ui.add_space(14.0);
            }
            let songs = app.guess_pool().len();
            if songs < MIN_POOL {
                let loading = app.library.liked.loading;
                widgets::empty_state(
                    ui,
                    &palette,
                    Icon::Music,
                    &gettext(locale, "Not enough songs yet"),
                    &if loading {
                        gettext(locale, "Your Liked Songs are loading.").to_string()
                    } else {
                        gettext(
                            locale,
                            "The game needs at least six songs in your Liked Songs.",
                        )
                        .to_string()
                    },
                );
                return;
            }
            theme::text(
                ui,
                gettext(locale, "Songs to play with: {count}")
                    .replace("{count}", &songs.to_string()),
                theme::regular(14.0),
                palette.secondary,
            );
            ui.add_space(12.0);
            let pick = gettext(locale, "Pick from answers").to_string();
            let type_in = gettext(locale, "Type the name").to_string();
            let modes = [(false, pick.as_str()), (true, type_in.as_str())];
            if let Some(chosen) = widgets::chips(ui, &palette, &modes, app.guess.typed) {
                app.guess.typed = chosen;
            }
            ui.add_space(8.0);
            if !app.guess.typed {
                let easy = gettext(locale, "Easy").to_string();
                let medium = gettext(locale, "Medium").to_string();
                let hard = gettext(locale, "Hard").to_string();
                let levels = [
                    (Difficulty::Easy, easy.as_str()),
                    (Difficulty::Medium, medium.as_str()),
                    (Difficulty::Hard, hard.as_str()),
                ];
                if let Some(chosen) = widgets::chips(ui, &palette, &levels, app.guess.difficulty) {
                    app.guess.difficulty = chosen;
                    // A level brings its own length back.
                    app.guess.custom_snippet_ms = None;
                }
                ui.add_space(6.0);
                theme::text(
                    ui,
                    match app.guess.difficulty {
                        Difficulty::Easy => gettext(locale, "Four answers."),
                        Difficulty::Medium => {
                            gettext(locale, "Four answers, some by the same artist.")
                        }
                        Difficulty::Hard => {
                            gettext(locale, "Six answers, most by the same artist.")
                        }
                    }
                    .to_string(),
                    theme::regular(13.0),
                    palette.dim,
                );
                ui.add_space(8.0);
            }
            let mut seconds = app.guess.snippet_ms() as f32 / 1000.0;
            ui.horizontal(|ui| {
                theme::text(
                    ui,
                    gettext(locale, "How much plays:").to_string(),
                    theme::regular(14.0),
                    palette.secondary,
                );
                ui.spacing_mut().slider_width = 200.0;
                if ui
                    .add(
                        egui::Slider::new(&mut seconds, 1.0..=20.0)
                            .step_by(0.5)
                            .suffix(" s"),
                    )
                    .changed()
                {
                    app.guess.custom_snippet_ms = Some((seconds * 1000.0) as u32);
                }
            });
            ui.add_space(14.0);
            let label = if app.guess.phase == Phase::Done {
                gettext(locale, "Play again")
            } else {
                gettext(locale, "Start game")
            };
            if theme::soft_button(ui, &palette, Some(Icon::Play), &label, false).clicked() {
                app.actions.push(Action::GuessStart);
            }
        }
        phase => {
            let Some(question) = app.guess.question.clone() else {
                return;
            };
            theme::text(
                ui,
                gettext(locale, "Round {round} of {total}")
                    .replace("{round}", &app.guess.round.to_string())
                    .replace("{total}", &ROUNDS.to_string()),
                theme::semibold(18.0),
                palette.text,
            );
            ui.add_space(2.0);
            theme::text(
                ui,
                gettext(locale, "Score: {score}").replace("{score}", &app.guess.score.to_string()),
                theme::regular(14.0),
                palette.secondary,
            );
            ui.add_space(16.0);
            let answered = match phase {
                Phase::Answered(picked) => Some(picked),
                _ => None,
            };
            if answered.is_none() {
                if theme::soft_button(
                    ui,
                    &palette,
                    Some(Icon::Play),
                    &gettext(locale, "Play again"),
                    false,
                )
                .clicked()
                {
                    app.actions.push(Action::GuessReplay);
                }
                ui.add_space(12.0);
            }
            let width = ui.available_width().min(560.0);
            if app.guess.typed && answered.is_none() {
                typed_answer(ui, app, width);
            }
            for (index, option) in question.options.iter().enumerate() {
                let (rect, response) =
                    ui.allocate_exact_size(vec2(width, OPTION_HEIGHT), Sense::click());
                let (fill, text) = match answered {
                    Some(_) if index == question.correct => (palette.accent, palette.on_accent),
                    Some(picked) if index == picked => (palette.danger, palette.on_accent),
                    Some(_) => (palette.surface, palette.dim),
                    None if response.hovered() => (palette.surface_hover, palette.text),
                    None => (palette.surface, palette.text),
                };
                ui.painter().rect_filled(rect, 10.0, fill);
                let clipped = ui.painter().with_clip_rect(rect.shrink2(vec2(14.0, 0.0)));
                clipped.text(
                    pos2(rect.left() + 14.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    option,
                    theme::medium(14.5),
                    text,
                );
                if answered.is_none() {
                    if response.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if response.clicked() {
                        app.actions.push(Action::GuessAnswer(index));
                    }
                }
                ui.add_space(8.0);
            }
            if let Some(picked) = answered {
                ui.add_space(6.0);
                let right = app.guess.last_right.unwrap_or(picked == question.correct);
                theme::text(
                    ui,
                    if right {
                        gettext(locale, "Right!").to_string()
                    } else {
                        gettext(locale, "Not quite.").to_string()
                    },
                    theme::semibold(18.0),
                    if right {
                        palette.accent
                    } else {
                        palette.danger
                    },
                );
                if app.guess.typed {
                    ui.add_space(4.0);
                    theme::text(
                        ui,
                        gettext(locale, "It was: {song}").replace("{song}", &question.song.label()),
                        theme::regular(14.0),
                        palette.secondary,
                    );
                }
                ui.add_space(10.0);
                let label = if app.guess.round >= ROUNDS {
                    gettext(locale, "Finish")
                } else {
                    gettext(locale, "Next song")
                };
                if theme::soft_button(ui, &palette, Some(Icon::Play), &label, false).clicked() {
                    app.actions.push(Action::GuessNext);
                }
            }
        }
    }
    ui.add_space(24.0);
}

/// The box for typing the song's name, with a button to check it and one to
/// give the round up.
fn typed_answer(ui: &mut egui::Ui, app: &mut App, width: f32) {
    let palette = app.palette;
    let locale = app.locale;
    let text_id = egui::Id::new("guess-text");
    let focus_id = egui::Id::new("guess-focused-round");
    let select_id = egui::Id::new("guess-selected");
    let mut text = ui
        .data(|data| data.get_temp::<String>(text_id))
        .unwrap_or_default();
    // The suggestion the arrow keys are on, if any; typing resets it.
    let before = text.clone();
    let mut selected = ui
        .data(|data| data.get_temp::<Option<usize>>(select_id))
        .flatten();
    let count = if text.trim().is_empty() {
        0
    } else {
        app.guess_suggestions.len()
    };
    if count > 0 {
        let (down, up) = ui.input_mut(|input| {
            (
                input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
            )
        });
        if down {
            selected = Some(selected.map_or(0, |index| (index + 1).min(count - 1)));
        } else if up {
            selected = selected.and_then(|index| index.checked_sub(1));
        }
    }
    let response = ui.add(
        egui::TextEdit::singleline(&mut text)
            .hint_text(gettext(locale, "The song's name").to_string())
            .desired_width(width),
    );
    // The box is ready to type in when a round starts.
    let round = app.guess.round;
    if ui.data(|data| data.get_temp::<usize>(focus_id)) != Some(round) {
        response.request_focus();
        ui.data_mut(|data| data.insert_temp(focus_id, round));
    }
    if text != before {
        selected = None;
    }
    app.guess_suggest(&text, ui.ctx());
    let entered = response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
    // Songs whose names match what is typed; one picked is the answer.
    let mut picked: Option<String> = None;
    if !text.trim().is_empty() {
        for (index, (title, artists)) in app.guess_suggestions.clone().into_iter().enumerate() {
            let (rect, hit) = ui.allocate_exact_size(vec2(width, 38.0), Sense::click());
            if hit.hovered() || selected == Some(index) {
                ui.painter().rect_filled(rect, 8.0, palette.surface_hover);
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let line = if artists.is_empty() {
                title.clone()
            } else {
                format!("{title} - {artists}")
            };
            ui.painter()
                .with_clip_rect(rect.shrink2(vec2(10.0, 0.0)))
                .text(
                    pos2(rect.left() + 10.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    line,
                    theme::medium(14.0),
                    palette.secondary,
                );
            if hit.clicked() || (entered && selected == Some(index)) {
                picked = Some(title);
            }
        }
    }
    ui.add_space(10.0);
    let mut submit = entered;
    ui.horizontal(|ui| {
        if theme::soft_button(ui, &palette, None, &gettext(locale, "Check"), false).clicked() {
            submit = true;
        }
        if theme::soft_button(ui, &palette, None, &gettext(locale, "I don't know"), false).clicked()
        {
            text.clear();
            app.actions.push(Action::GuessGiveUp);
        }
    });
    if let Some(title) = picked {
        text.clear();
        app.actions.push(Action::GuessType(title));
    } else if submit && !text.trim().is_empty() {
        app.actions
            .push(Action::GuessType(std::mem::take(&mut text)));
    }
    ui.data_mut(|data| {
        data.insert_temp(text_id, text);
        data.insert_temp(select_id, selected);
    });
    ui.add_space(8.0);
}
