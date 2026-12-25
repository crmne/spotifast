//! installed modules and the providers each lyrics feature asks, in order.

use egui::{Align, Layout, Ui};

use super::widgets::{self, section};
use crate::app::App;
use crate::model::Action;
use crate::plugins::{
    SettingKind,
    manager::{self, Plugin},
};
use crate::theme::{self, Icon};

const KINDS: [(&str, &str, Icon, &str); 3] = [
    ("lyrics", "Lyrics", Icon::Mic, "After Spotify and LRCLIB"),
    (
        "translate",
        "Translation",
        Icon::Globe,
        "Before the built-in translator",
    ),
    (
        "romanize",
        "Romanization",
        Icon::Sparkles,
        "Before the built-in romanizer",
    ),
];

pub fn show(app: &mut App, ui: &mut Ui) {
    let palette = app.palette;
    let actions = |ui: &mut Ui| {
        if theme::ink_pill(ui, &palette, Icon::ExternalLink, "Browse catalog").clicked() {
            app.actions
                .push(Action::OpenUrl("https://www.usewoofer.com/catalog".into()));
        }
        if theme::icon_pill(ui, &palette, Icon::Plus, "Manual install", false, false).clicked() {
            ui.data_mut(|data| {
                let id = egui::Id::new("manual-install");
                data.insert_temp(id, !data.get_temp::<bool>(id).unwrap_or(false));
            });
        }
    };
    if ui.available_width() >= 470.0 {
        ui.horizontal(|ui| {
            theme::page_title(ui, &palette, "Plugins");
            ui.with_layout(Layout::right_to_left(Align::Center), actions);
        });
    } else {
        theme::page_title(ui, &palette, "Plugins");
        ui.add_space(8.0);
        ui.horizontal_wrapped(actions);
    }
    if ui
        .data(|data| data.get_temp::<bool>(egui::Id::new("manual-install")))
        .unwrap_or(false)
    {
        manual_install(app, ui);
    }

    let plugins = app.plugins.clone();
    if !plugins.is_empty() {
        section(ui, &palette, "Installed", |ui| {
            for (index, plugin) in plugins.iter().enumerate() {
                if index > 0 {
                    divider(ui);
                }
                ui.push_id(&plugin.sha256, |ui| installed(app, ui, plugin));
            }
        });
    }

    section(ui, &palette, "Provider order", |ui| {
        for (index, (kind, title, icon, description)) in KINDS.into_iter().enumerate() {
            if index > 0 {
                divider(ui);
            }
            let resolved =
                manager::chain_plugins(&plugins, app.settings.provider_chains.for_kind(kind), kind);
            ui.horizontal(|ui| {
                theme::icon(ui, icon, 19.0, palette.secondary);
                theme::text(ui, title, theme::semibold(15.0), palette.text);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if resolved.is_empty() {
                        theme::subtle(ui, &palette, "Built-in");
                    } else {
                        theme::subtle(ui, &palette, description);
                    }
                });
            });
            let mut order: Vec<_> = resolved.iter().map(|p| p.id.clone()).collect();
            let mut changed = false;
            for plugin in resolved
                .iter()
                .copied()
                .chain(plugins.iter().filter(|plugin| {
                    !resolved.contains(plugin) && plugin.provider_kinds().contains(&kind)
                }))
            {
                let index = order.iter().position(|id| id == &plugin.id);
                ui.push_id((kind, &plugin.id), |ui| {
                    ui.horizontal(|ui| {
                        let mut enabled = index.is_some();
                        let label = index.map_or_else(|| "–".into(), |i| (i + 1).to_string());
                        theme::text(ui, label, theme::medium(13.0), palette.dim);
                        ui.scope(|ui| {
                            ui.set_max_width((ui.available_width() - 140.0).max(50.0));
                            theme::text(ui, &plugin.name, theme::regular(14.0), palette.text);
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::switch(ui, &palette, &mut enabled)
                                .on_hover_text(format!(
                                    "Use {} for {}",
                                    plugin.name,
                                    title.to_lowercase()
                                ))
                                .changed()
                            {
                                if let Some(i) = index {
                                    order.remove(i);
                                } else {
                                    order.push(plugin.id.clone());
                                }
                                changed = true;
                            } else if let Some(i) = index {
                                for (icon, target, tip) in [
                                    (Icon::ChevronDown, i + 1, "Move down"),
                                    (Icon::ChevronUp, i.wrapping_sub(1), "Move up"),
                                ] {
                                    if target < order.len()
                                        && theme::icon_button(
                                            ui,
                                            icon,
                                            16.0,
                                            palette.secondary,
                                            palette.text,
                                            tip,
                                        )
                                        .clicked()
                                    {
                                        order.swap(i, target);
                                        changed = true;
                                    }
                                }
                            }
                        });
                    });
                });
            }
            if changed {
                *app.settings.provider_chains.for_kind_mut(kind) = order;
                app.providers_changed();
            }
        }
        ui.add_space(8.0);
    });
    ui.add_space(8.0);
    let help = if plugins.is_empty() {
        "All three features work without plugins. You can also drop a .wasm file here to review it."
    } else {
        "Woofer tries enabled providers in order until one answers."
    };
    ui.add(egui::Label::new(egui::RichText::new(help).color(palette.secondary)).wrap());
}

fn divider(ui: &mut Ui) {
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(8.0);
}

fn manual_install(app: &mut App, ui: &mut Ui) {
    let palette = app.palette;
    let id = ui.id().with("plugin-url");
    let mut url = ui
        .data(|data| data.get_temp::<String>(id))
        .unwrap_or_default();
    ui.add_space(12.0);
    ui.label("Drop a .wasm file onto this window or paste its direct HTTPS link.");
    ui.horizontal(|ui| {
        let input = ui.add(
            egui::TextEdit::singleline(&mut url)
                .hint_text("https://example.com/plugin.wasm")
                .desired_width((ui.available_width() - 124.0).max(80.0)),
        );
        let enter = input.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        if (theme::pill_button(ui, &palette, "Review", false).clicked() || enter)
            && !url.trim().is_empty()
        {
            app.actions
                .push(Action::InstallPluginUrl(url.trim().to_owned()));
        }
    });
    ui.data_mut(|data| data.insert_temp(id, url));
}

fn installed(app: &mut App, ui: &mut Ui, plugin: &Plugin) {
    let palette = app.palette;
    let draft = ui.id().with("draft");
    let mut removed = false;
    ui.horizontal(|ui| {
        if ui.available_width() >= 340.0 {
            let kinds = plugin.provider_kinds();
            let icon = KINDS
                .iter()
                .find(|(kind, ..)| kinds.contains(kind))
                .map_or(Icon::Puzzle, |entry| entry.2);
            let (tile, _) = ui.allocate_exact_size(egui::Vec2::splat(38.0), egui::Sense::hover());
            ui.painter()
                .rect_filled(tile, 9, palette.accent.gamma_multiply(0.10));
            theme::paint_icon(ui, icon, tile, 20.0, palette.accent);
            ui.add_space(4.0);
        }
        ui.vertical(|ui| {
            ui.set_width((ui.available_width() - 100.0).max(80.0));
            theme::text(ui, &plugin.name, theme::semibold(15.0), palette.text);
            theme::subtle(
                ui,
                &palette,
                &format!("{}  ·  v{}", plugin.publisher, plugin.version),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::icon_button(
                ui,
                Icon::Trash,
                16.0,
                palette.secondary,
                palette.danger,
                "Uninstall plugin",
            )
            .clicked()
            {
                removed = true;
                ui.data_mut(|data| data.remove::<crate::plugins::Options>(draft));
                app.remove_plugin(&plugin.id);
            }
            if plugin.homepage.starts_with("https://")
                && theme::icon_button(
                    ui,
                    Icon::ExternalLink,
                    16.0,
                    palette.secondary,
                    palette.text,
                    "Open homepage",
                )
                .clicked()
            {
                app.actions.push(Action::OpenUrl(plugin.homepage.clone()));
            }
        });
    });
    if app.disabled_plugins.contains(&plugin.id) {
        theme::text(
            ui,
            "Disabled after repeated failures. Reinstall or restart to retry.",
            theme::medium(13.0),
            palette.warning,
        );
    }
    let access = if plugin.domains.is_empty() {
        "No network access".into()
    } else {
        plugin.domains.join(", ")
    };
    ui.horizontal_wrapped(|ui| {
        theme::icon(ui, Icon::Lock, 14.0, palette.secondary);
        ui.add(
            egui::Label::new(
                egui::RichText::new(access)
                    .color(palette.secondary)
                    .font(theme::regular(13.0)),
            )
            .wrap(),
        );
    });
    if removed || plugin.settings.is_empty() {
        return;
    }
    ui.collapsing("Settings", |ui| {
        let saved = app.settings.provider_chains.options.get(&plugin.sha256);
        let mut values = ui
            .data(|data| data.get_temp::<crate::plugins::Options>(draft))
            .unwrap_or_else(|| plugin.manifest().options(saved));
        for setting in &plugin.settings {
            let value = values
                .entry(setting.key.clone())
                .or_insert_with(|| setting.default_value());
            widgets::setting_row(ui, &palette, &setting.label, &setting.description, |ui| {
                match setting.kind {
                    SettingKind::Toggle => {
                        let mut on = value == "true";
                        if widgets::switch(ui, &palette, &mut on).changed() {
                            *value = on.to_string();
                        }
                    }
                    SettingKind::Choice => {
                        egui::ComboBox::from_id_salt(&setting.key)
                            .selected_text(value.as_str())
                            .show_ui(ui, |ui| {
                                for choice in &setting.options {
                                    ui.selectable_value(value, choice.clone(), choice);
                                }
                            });
                    }
                    SettingKind::Text | SettingKind::Secret => {
                        ui.add(
                            egui::TextEdit::singleline(value)
                                .password(setting.kind == SettingKind::Secret),
                        );
                    }
                }
            });
        }
        if plugin
            .settings
            .iter()
            .any(|setting| setting.kind == SettingKind::Secret)
        {
            ui.label("Keys are masked here and saved as plain text in your local settings.");
        }
        if theme::pill_button(ui, &palette, "Save settings", true).clicked() {
            app.settings
                .provider_chains
                .options
                .insert(plugin.sha256.clone(), values.clone());
            app.providers_changed();
            app.toast("Plugin settings saved");
        }
        ui.data_mut(|data| data.insert_temp(draft, values));
    });
}
