use super::theme::{self, Icon};
use crate::app::App;
use crate::i18n::gettext;
use crate::model::Action;

pub fn page(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    ui.add_space(8.0);
    theme::text(ui, gettext(locale, "Chat"), theme::bold(28.0), palette.text);
    ui.add_space(12.0);

    let running = app.chat.is_running();
    ui.horizontal(|ui| {
        let field = ui.add_enabled(
            !running,
            egui::TextEdit::singleline(&mut app.chat.input)
                .hint_text(gettext(locale, "Ask for something to listen to."))
                .desired_width((ui.available_width() - 110.0).max(80.0)),
        );
        let entered = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        if running {
            if theme::soft_button(
                ui,
                &palette,
                Some(Icon::Square),
                &gettext(locale, "Stop"),
                false,
            )
            .clicked()
            {
                app.actions.push(Action::ChatCancel);
            }
        } else if (theme::soft_button(
            ui,
            &palette,
            Some(Icon::Sparkles),
            &gettext(locale, "Send"),
            false,
        )
        .clicked()
            || entered)
            && !app.chat.input.trim().is_empty()
        {
            let message = std::mem::take(&mut app.chat.input);
            app.actions
                .push(Action::ChatSend(message.trim().to_owned()));
        }
    });
    ui.add_space(12.0);
    if let Some(error) = &app.chat.error {
        wrapped(ui, error, palette.danger);
    }
    for message in &app.chat.messages {
        if message.text.is_empty() {
            continue;
        }
        let color = if message.from_user {
            palette.secondary
        } else {
            palette.text
        };
        wrapped(ui, &message.text, color);
        ui.add_space(8.0);
    }
}

/// Text on as many rows as it takes, in reading order for either direction.
fn wrapped(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    let galley = crate::bidi::layout(
        ui.painter(),
        text,
        theme::regular(14.0),
        color,
        ui.available_width(),
        usize::MAX,
        None,
    );
    ui.add(egui::Label::new(galley));
}
