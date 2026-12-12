//! The Plugins page: install them, read what they may do, order who is
//! asked first, and remove them.

use egui::{Align, CornerRadius, Frame, Layout, Margin, Sense, Stroke, Vec2};

use crate::app::App;
use crate::model::Action;
use crate::plugins::manager::Plugin;
use crate::theme::{self, Icon, Palette};

const URL_DRAFT_ID: &str = "plugin-url-draft";

struct ProviderKind {
    id: &'static str,
    title: &'static str,
    description: &'static str,
    icon: Icon,
}

/// the provider kinds, in the order the page shows them.
const KINDS: &[ProviderKind] = &[
    ProviderKind {
        id: "lyrics",
        title: "Lyrics",
        description: "Extra sources run only when Spotify and LRCLIB have no match.",
        icon: Icon::Mic,
    },
    ProviderKind {
        id: "translate",
        title: "Translation",
        description: "Providers add a translated line beneath the original.",
        icon: Icon::Globe,
    },
    ProviderKind {
        id: "romanize",
        title: "Romanization",
        description: "Providers rewrite non-Latin scripts so they are easier to sing.",
        icon: Icon::Sparkles,
    },
];

fn section(
    ui: &mut egui::Ui,
    palette: &Palette,
    title: &str,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    ui.add_space(22.0);
    theme::title(ui, title, 20.0, palette.text);
    ui.add_space(10.0);
    Frame::new()
        .fill(palette.surface)
        .stroke(Stroke::new(1.0, palette.hairline()))
        .corner_radius(CornerRadius::same(theme::RADIUS_PANE))
        .inner_margin(Margin::symmetric(20, 16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width().min(820.0));
            add_contents(ui);
        });
    ui.add_space(12.0);
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    ui.add_space(4.0);
    theme::title(ui, "Plugins", 38.0, palette.text);
    theme::subtle(
        ui,
        &palette,
        "Add only what you need. Nothing installs automatically, and every provider runs inside Woofer's sandbox.",
    );

    install_controls(app, ui, &palette);

    // cloned so the rows can act on the app while reading it.
    let plugins = app.plugins.clone();
    section(ui, &palette, "Provider order", |ui| {
        for (index, kind) in KINDS.iter().enumerate() {
            provider_section(app, ui, &palette, &plugins, kind);
            if index + 1 < KINDS.len() {
                ui.add_space(12.0);
                ui.separator();
                ui.add_space(12.0);
            }
        }
    });
}

/// One kind's section: its chain, in the order the user set, then any
/// installed provider of the kind outside the chain, with a seat waiting
/// at the back.
fn provider_section(
    app: &mut App,
    ui: &mut egui::Ui,
    palette: &Palette,
    plugins: &[Plugin],
    kind: &ProviderKind,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(theme::RADIUS),
            palette.surface_hover,
        );
        theme::paint_icon(ui, kind.icon, rect, 18.0, palette.secondary);
        ui.vertical(|ui| {
            theme::text(ui, kind.title, theme::semibold(14.0), palette.text);
            theme::text(
                ui,
                kind.description,
                theme::regular(12.5),
                palette.secondary,
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            chip(ui, palette, "built-in fallback");
        });
    });
    ui.add_space(12.0);
    let resolved = crate::plugins::manager::chain_plugins(
        plugins,
        app.settings.provider_chains.for_kind(kind.id),
        kind.id,
    );
    if resolved.is_empty() {
        theme::text(
            ui,
            "No plugin installed. Woofer will use its built-in source.",
            theme::regular(12.5),
            palette.dim,
        );
    }
    let last = resolved.len().saturating_sub(1);
    for (index, plugin) in resolved.iter().enumerate() {
        plugin_row(
            app,
            ui,
            palette,
            plugin,
            kind.id,
            RowControls {
                can_move_up: index > 0,
                can_move_down: index < last,
                outside_chain: false,
            },
        );
    }
    let wanted = crate::plugins::PluginManifest::provider_capability(kind.id);
    for plugin in plugins {
        if !resolved.iter().any(|held| held.id == plugin.id)
            && plugin.capabilities.contains(&wanted)
        {
            plugin_row(
                app,
                ui,
                palette,
                plugin,
                kind.id,
                RowControls {
                    can_move_up: false,
                    can_move_down: false,
                    outside_chain: true,
                },
            );
        }
    }
    ui.add_space(2.0);
}

/// The URL field and its pill. The draft lives in egui's memory, so the
/// page holds no state of its own; Enter installs just like the pill.
fn install_controls(app: &mut App, ui: &mut egui::Ui, palette: &Palette) {
    section(ui, palette, "Add a plugin", |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
            ui.painter().rect_filled(
                rect,
                CornerRadius::same(theme::RADIUS),
                palette
                    .accent
                    .gamma_multiply(if palette.dark { 0.16 } else { 0.10 }),
            );
            theme::paint_icon(ui, Icon::BadgeCheck, rect, 18.0, palette.accent);
            ui.vertical(|ui| {
                theme::text(ui, "Reviewed catalog", theme::semibold(14.0), palette.text);
                theme::text(
                    ui,
                    "See each plugin's publisher, permissions, and source before installing.",
                    theme::regular(12.5),
                    palette.secondary,
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::pill_button(ui, palette, "Open catalog", true).clicked() {
                    app.actions
                        .push(Action::OpenUrl("https://usewoofer.com/plugins".into()));
                }
            });
        });
        ui.add_space(14.0);
        ui.separator();
        ui.add_space(12.0);
        theme::text(ui, "Manual install", theme::semibold(13.0), palette.text);
        ui.add_space(4.0);
        theme::text(
            ui,
            "For development or a module you have reviewed yourself.",
            theme::regular(12.5),
            palette.secondary,
        );
        ui.add_space(10.0);
        let draft_id = egui::Id::new(URL_DRAFT_ID);
        let mut url = ui
            .data(|data| data.get_temp::<String>(draft_id))
            .unwrap_or_default();
        let mut requested: Option<String> = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let response = Frame::new()
                .fill(palette.surface)
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut url)
                            .hint_text(
                                egui::RichText::new("https://…/plugin.wasm").color(palette.dim),
                            )
                            .font(theme::regular(13.0))
                            .frame(egui::Frame::NONE)
                            .desired_width((ui.available_width() - 150.0).max(160.0)),
                    )
                })
                .inner;
            let pressed_enter =
                response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            if pressed_enter || theme::pill_button(ui, palette, "Install from URL", false).clicked()
            {
                let url = url.trim().to_string();
                if !url.is_empty() {
                    requested = Some(url);
                }
            }
        });
        if let Some(url) = requested {
            app.actions.push(Action::InstallPluginUrl(url));
            ui.data_mut(|data| data.insert_temp(draft_id, String::new()));
        } else {
            ui.data_mut(|data| data.insert_temp(draft_id, url));
        }
        ui.add_space(4.0);
        theme::subtle(
            ui,
            palette,
            "You can also drag a .wasm file onto the window.",
        );
    });
}

/// How one row's controls read: seated in the chain it moves up or down;
/// outside it, there is only the seat at the back to take.
struct RowControls {
    can_move_up: bool,
    can_move_down: bool,
    outside_chain: bool,
}

/// One provider's row. The row acts on the kind of the section it sits
/// in, not the plugin's first claim.
fn plugin_row(
    app: &mut App,
    ui: &mut egui::Ui,
    palette: &Palette,
    plugin: &Plugin,
    kind: &str,
    controls: RowControls,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.vertical(|ui| {
            ui.set_width(ui.available_width() - 240.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                theme::text(ui, plugin.name.clone(), theme::semibold(14.0), palette.text);
                theme::text(
                    ui,
                    format!("v{}", plugin.version),
                    theme::regular(12.5),
                    palette.dim,
                );
                if app.disabled_plugins.contains(&plugin.id) {
                    chip(ui, palette, "disabled this session");
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                theme::text(
                    ui,
                    plugin.publisher.clone(),
                    theme::regular(12.5),
                    palette.secondary,
                );
                for capability in &plugin.capabilities {
                    chip(ui, palette, capability_label(capability));
                }
            });
        });
        // The control area lays out right-to-left: add the rightmost item first.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if controls.outside_chain {
                if theme::icon_button(
                    ui,
                    Icon::Plus,
                    16.0,
                    palette.secondary,
                    palette.text,
                    "Ask this one last",
                )
                .clicked()
                {
                    add_to_chain(app, kind, &plugin.id);
                }
            } else {
                if theme::icon_button(
                    ui,
                    Icon::Trash,
                    16.0,
                    palette.secondary,
                    palette.text,
                    "Remove",
                )
                .clicked()
                {
                    uninstall(app, &plugin.id);
                }
                if controls.can_move_down
                    && theme::icon_button(
                        ui,
                        Icon::ChevronDown,
                        16.0,
                        palette.secondary,
                        palette.text,
                        "Ask this one later",
                    )
                    .clicked()
                {
                    move_in_chain(app, kind, &plugin.id, false);
                }
                if controls.can_move_up
                    && theme::icon_button(
                        ui,
                        Icon::ChevronUp,
                        16.0,
                        palette.secondary,
                        palette.text,
                        "Ask this one first",
                    )
                    .clicked()
                {
                    move_in_chain(app, kind, &plugin.id, true);
                }
            }
            if !plugin.homepage.is_empty()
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
    ui.add_space(10.0);
}

/// Swaps a provider with its neighbour in its kind's chain. The order
/// lives in the settings, so the ordinary persistence carries it to disk.
fn move_in_chain(app: &mut App, kind: &str, id: &str, up: bool) {
    let chain = app.settings.provider_chains.for_kind_mut(kind);
    let Some(index) = chain.iter().position(|held| held == id) else {
        return;
    };
    let target = if up {
        index.checked_sub(1)
    } else {
        Some(index + 1).filter(|target| *target < chain.len())
    };
    if let Some(target) = target {
        chain.swap(index, target);
        app.mark_settings_dirty();
    }
}

/// Gives a provider the back of its kind's chain: it answers after
/// everyone the user has already ordered.
fn add_to_chain(app: &mut App, kind: &str, id: &str) {
    let chain = app.settings.provider_chains.for_kind_mut(kind);
    if !chain.iter().any(|held| held == id) {
        chain.push(id.to_string());
        app.mark_settings_dirty();
    }
}

/// An uninstall is the file and its seat: the plugin leaves every chain
/// it sat in before its files go.
fn uninstall(app: &mut App, id: &str) {
    app.settings.provider_chains.drop_id(id);
    app.mark_settings_dirty();
    app.remove_plugin(id);
}

/// The copy of a capability chip: the prefix names the provider kind, which
/// means nothing to a reader, so it is stripped.
fn capability_label(capability: &str) -> &str {
    capability
        .strip_prefix(crate::plugins::PROVIDER_CAPABILITY)
        .unwrap_or(capability)
}

/// A small quiet pill, for what a plugin may do.
fn chip(ui: &mut egui::Ui, palette: &Palette, label: &str) {
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_string(), theme::regular(11.5), palette.secondary);
    let (rect, _) = ui.allocate_exact_size(galley.size() + Vec2::new(12.0, 6.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, rect.height() / 2.0, palette.surface_hover);
    ui.painter().galley(
        rect.center() - galley.size() / 2.0,
        galley,
        palette.secondary,
    );
}
