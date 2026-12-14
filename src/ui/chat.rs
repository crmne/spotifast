use super::theme::{self, Icon};
use super::widgets;
use crate::app::App;
use crate::i18n::gettext;

pub fn page(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    ui.add_space(8.0);
    theme::text(
        ui,
        gettext(app.locale, "Chat"),
        theme::bold(28.0),
        palette.text,
    );
    widgets::empty_state(
        ui,
        &palette,
        Icon::Sparkles,
        &gettext(app.locale, "Chat"),
        &gettext(app.locale, "Ask for something to listen to."),
    );
}
