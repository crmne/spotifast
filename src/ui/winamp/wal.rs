//! Winamp Modern (`.wal`) skin renderer inside the borderless mini-player window.

use std::sync::Arc;
use std::time::Instant;

use egui::{
    Align2, Color32, FontId, Id, Rect, Sense, TextureHandle, TextureOptions, Ui, ViewportCommand,
    pos2, vec2,
};

use crate::app::{App, NowPlaying};
use crate::eq::{self, EqSettings, RANGE_DB};
use crate::model::{Action, RowContext};
use crate::player::RepeatMode;
use crate::skin::Bitmap;
use crate::skin::wal::{TextAlign, Wal, WalEqualizer, WalNode, WalPlaylist};
use crate::theme;
use crate::vis;

use super::super::widgets::wheel_notches;
use super::{options_menu, unit};

#[derive(Clone, Copy)]
struct Fit {
    wanted: egui::Vec2,
    at: f64,
}

fn fit_view(ctx: &egui::Context, wanted: egui::Vec2) {
    let current = ctx.viewport_rect().size();
    if (current - wanted).abs().max_elem() < 1.0 {
        return;
    }
    let id = Id::unique("wal-fit");
    let last: Option<Fit> = ctx.data(|data| data.get_temp(id));
    let now = ctx.input(|input| input.time);
    if last.is_some_and(|last| last.wanted == wanted && now - last.at < 1.0) {
        return;
    }
    ctx.data_mut(|data| data.insert_temp(id, Fit { wanted, at: now }));
    ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(wanted));
    ctx.send_viewport_cmd(ViewportCommand::MaxInnerSize(wanted));
    ctx.send_viewport_cmd(ViewportCommand::InnerSize(wanted));
}

fn font_id_for<'a>(
    ctx: &egui::Context,
    skin_ptr: usize,
    wal: &'a Wal,
    requested: Option<&str>,
    size: f32,
) -> (FontId, Option<&'a crate::skin::wal::WalFont>) {
    let resolved_id = requested
        .filter(|id| wal.fonts.contains_key(*id))
        .or(wal.default_font.as_deref());
    let Some(font_id) = resolved_id else {
        return (FontId::proportional(size), None);
    };
    let Some(wal_font) = wal.fonts.get(font_id) else {
        return (FontId::proportional(size), None);
    };
    let family_name = format!("wal-font-{skin_ptr}-{font_id}");
    let cache_key = Id::unique(("wal-font-loaded", skin_ptr, font_id));
    let loaded = ctx.data(|d| d.get_temp::<bool>(cache_key)).unwrap_or(false);
    if !loaded {
        let mut data = egui::FontData::from_owned(wal_font.bytes.to_vec());
        data.tweak.hinting = Some(true);
        let family = egui::FontFamily::Name(Arc::from(family_name.as_str()));

        let mut defs = ctx.fonts(|fonts| fonts.definitions().clone());
        defs.font_data.insert(family_name.clone(), Arc::new(data));
        let mut chain = vec![family_name.clone()];
        if let Some(prop) = defs.families.get(&egui::FontFamily::Proportional) {
            chain.extend(prop.iter().cloned());
        }
        defs.families.insert(family, chain);
        ctx.set_fonts(defs);
        ctx.data_mut(|d| d.insert_temp(cache_key, true));
    }
    (
        FontId::new(size, egui::FontFamily::Name(Arc::from(family_name))),
        Some(wal_font),
    )
}

fn texture_for(ctx: &egui::Context, skin_ptr: usize, id: &str, bmp: &Bitmap) -> TextureHandle {
    let key = Id::unique(("wal-tex", skin_ptr, id));
    if let Some(handle) = ctx.data(|data| data.get_temp::<TextureHandle>(key)) {
        return handle;
    }
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [bmp.width as usize, bmp.height as usize],
        &bmp.rgba,
    );
    let handle = ctx.load_texture(
        format!("wal-{skin_ptr}-{id}"),
        image,
        TextureOptions::NEAREST,
    );
    ctx.data_mut(|data| data.insert_temp(key, handle.clone()));
    handle
}

pub fn show(app: &mut App, ui: &mut Ui, wal: &Arc<Wal>) {
    let ctx = ui.ctx().clone();
    let unit = unit(app, &ctx);
    let eq_open = app.settings.eq_open;
    let playlist_open = app.settings.playlist_open;
    let deck_size = vec2(wal.width as f32, wal.height as f32) * unit;
    let (eq_w, eq_h) = if eq_open {
        match &wal.equalizer {
            Some(eq) => (eq.width as f32 * unit, eq.height as f32 * unit),
            None => (0.0, 0.0),
        }
    } else {
        (0.0, 0.0)
    };
    let (pl_w, pl_h) = if playlist_open {
        match &wal.playlist {
            Some(pl) => (pl.width as f32 * unit, pl.height as f32 * unit),
            None => (deck_size.x, 220.0 * unit),
        }
    } else {
        (0.0, 0.0)
    };
    let total_w = deck_size.x.max(eq_w).max(pl_w);
    let total_size = vec2(total_w, deck_size.y + eq_h + pl_h);
    fit_view(&ctx, total_size);

    let skin_ptr = Arc::as_ptr(wal) as usize;
    let now = app.now_playing();
    let playing = now.as_ref().is_some_and(|n| n.playing);
    let shuffle = now
        .as_ref()
        .map_or_else(|| app.playing_context_shuffle(), |n| n.shuffle);
    let repeat = now.as_ref().map(|n| n.repeat).unwrap_or_default();
    let duration_ms = now.as_ref().map_or(0, |n| n.duration_ms);
    let position_ms = now.as_ref().map_or(0, |n| n.position_ms);
    let volume_percent = app
        .volume_preview
        .map(|f| (f.clamp(0.0, 1.0) * 100.0).round() as u8)
        .unwrap_or_else(|| {
            now.as_ref()
                .map(|n| n.volume_percent)
                .unwrap_or_else(|| crate::app::volume_to_percent(app.local.volume))
        });
    let volume = app
        .volume_preview
        .map(|f| f.clamp(0.0, 1.0))
        .unwrap_or_else(|| (f32::from(volume_percent) / 100.0).clamp(0.0, 1.0));
    let time_s = ui.input(|i| i.time);

    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(Color32::TRANSPARENT))
        .show(ui, |ui| {
            let origin = ui.max_rect().min;
            let full_rect = Rect::from_min_size(origin, deck_size);
            let bg_response = ui.interact(
                full_rect,
                Id::unique(("wal-drag", skin_ptr)),
                Sense::click_and_drag(),
            );
            let mut interacted = false;

            for (index, node) in wal.nodes.iter().enumerate() {
                match node {
                    WalNode::Layer { x, y, w, h, image } => {
                        if let Some(bmp) = wal.bitmaps.get(image) {
                            let tex = texture_for(&ctx, skin_ptr, image, bmp);
                            let bw = w.unwrap_or(bmp.width) as f32;
                            let bh = h.unwrap_or(bmp.height) as f32;
                            let rect = Rect::from_min_size(
                                origin + vec2(*x as f32, *y as f32) * unit,
                                vec2(bw, bh) * unit,
                            );
                            ui.painter().image(
                                tex.id(),
                                rect,
                                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                    }
                    WalNode::AnimatedLayer {
                        x,
                        y,
                        w,
                        h,
                        image,
                        autoplay,
                        speed_ms,
                        id,
                    } => {
                        if let Some(bmp) = wal.bitmaps.get(image) {
                            let fw = if *w > 0 { *w } else { bmp.width }.min(bmp.width).max(1);
                            let fh = if *h > 0 { *h } else { bmp.height }.min(bmp.height).max(1);
                            let horizontal = bmp.width / fw >= bmp.height / fh;
                            let frames = if horizontal {
                                (bmp.width / fw).max(1)
                            } else {
                                (bmp.height / fh).max(1)
                            };
                            let is_volume_knob = id.contains("volume");
                            let rect = Rect::from_min_size(
                                origin + vec2(*x as f32, *y as f32) * unit,
                                vec2(fw as f32, fh as f32) * unit,
                            );
                            let frame = if is_volume_knob {
                                let resp = ui.interact(
                                    rect,
                                    Id::unique(("wal-vol-knob", skin_ptr, index)),
                                    Sense::click_and_drag(),
                                );
                                if resp.hovered()
                                    || resp.dragged()
                                    || resp.is_pointer_button_down_on()
                                {
                                    interacted = true;
                                }
                                let mut shown_vol = volume;
                                if resp.dragged() {
                                    interacted = true;
                                    let delta =
                                        (-resp.drag_delta().y + resp.drag_delta().x) * 0.006;
                                    let next_frac = (shown_vol + delta).clamp(0.0, 1.0);
                                    shown_vol = next_frac;
                                    app.volume_preview = Some(next_frac);
                                    app.actions.push(Action::PreviewVolume(
                                        (next_frac * 100.0).round() as u8,
                                    ));
                                }
                                if resp.drag_stopped() {
                                    interacted = true;
                                    if let Some(frac) = app.volume_preview.take() {
                                        shown_vol = frac.clamp(0.0, 1.0);
                                        app.actions.push(Action::SetVolume(
                                            (shown_vol * 100.0).round() as u8,
                                        ));
                                    }
                                }
                                let notches = wheel_notches(ui, &resp);
                                if notches != 0 {
                                    interacted = true;
                                    let next = (i32::from(volume_percent) + notches * 5)
                                        .clamp(0, 100)
                                        as u8;
                                    shown_vol = f32::from(next) / 100.0;
                                    app.volume_preview = None;
                                    app.actions.push(Action::SetVolume(next));
                                }
                                ((shown_vol * (frames.saturating_sub(1)) as f32).round() as u32)
                                    .min(frames - 1)
                            } else if *autoplay && frames > 1 {
                                let ms = (time_s * 1000.0) as u64;
                                theme::repaint_after(
                                    &ctx,
                                    std::time::Duration::from_millis(u64::from(*speed_ms)),
                                );
                                ((ms / u64::from(*speed_ms)) % u64::from(frames)) as u32
                            } else {
                                continue;
                            };
                            let tex = texture_for(&ctx, skin_ptr, image, bmp);
                            let uv = if horizontal {
                                let u0 = (frame * fw) as f32 / bmp.width as f32;
                                let u1 = ((frame + 1) * fw) as f32 / bmp.width as f32;
                                Rect::from_min_max(
                                    pos2(u0, 0.0),
                                    pos2(u1, fh as f32 / bmp.height as f32),
                                )
                            } else {
                                let v0 = (frame * fh) as f32 / bmp.height as f32;
                                let v1 = ((frame + 1) * fh) as f32 / bmp.height as f32;
                                Rect::from_min_max(
                                    pos2(0.0, v0),
                                    pos2(fw as f32 / bmp.width as f32, v1),
                                )
                            };
                            ui.painter().image(tex.id(), rect, uv, Color32::WHITE);
                        }
                    }
                    WalNode::Button {
                        id,
                        x,
                        y,
                        w,
                        h,
                        action,
                        param,
                        image,
                        hover_image,
                        down_image,
                        active_image,
                        tooltip,
                        toggle,
                    } => {
                        let base_bmp = image.as_ref().and_then(|k| wal.bitmaps.get(k));
                        let bw = w.unwrap_or_else(|| base_bmp.map_or(16, |b| b.width)) as f32;
                        let bh = h.unwrap_or_else(|| base_bmp.map_or(16, |b| b.height)) as f32;
                        let rect = Rect::from_min_size(
                            origin + vec2(*x as f32, *y as f32) * unit,
                            vec2(bw, bh) * unit,
                        );
                        let resp = ui.interact(
                            rect,
                            Id::unique(("wal-btn", skin_ptr, index)),
                            Sense::click(),
                        );
                        if resp.hovered() || resp.clicked() || resp.is_pointer_button_down_on() {
                            interacted = true;
                        }
                        let is_active = button_active(
                            action,
                            param,
                            id,
                            playing,
                            shuffle,
                            repeat,
                            eq_open,
                            playlist_open,
                            *toggle,
                        );
                        let chosen = if resp.is_pointer_button_down_on() {
                            down_image
                                .as_ref()
                                .or(hover_image.as_ref())
                                .or(image.as_ref())
                        } else if resp.hovered() {
                            hover_image.as_ref().or(image.as_ref())
                        } else if is_active {
                            active_image.as_ref().or(image.as_ref())
                        } else {
                            image.as_ref()
                        };
                        if let Some(img_id) = chosen
                            && let Some(bmp) = wal.bitmaps.get(img_id)
                        {
                            let tex = texture_for(&ctx, skin_ptr, img_id, bmp);
                            ui.painter().image(
                                tex.id(),
                                rect,
                                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                        if resp.clicked() {
                            dispatch_button(app, &ctx, action, param, id, playing);
                        }
                        if !tooltip.is_empty() {
                            resp.on_hover_text(tooltip);
                        }
                    }
                    WalNode::Slider {
                        id,
                        x,
                        y,
                        w,
                        h,
                        action,
                        param,
                        thumb,
                        hover_thumb,
                        down_thumb,
                        vertical,
                    } => {
                        let settings: EqSettings = crate::app::eq_settings(&app.settings);
                        let thumb_bmp = thumb.as_ref().and_then(|k| wal.bitmaps.get(k));
                        let (tw, th) =
                            thumb_bmp.map_or((8.0, 8.0), |b| (b.width as f32, b.height as f32));
                        let hit_w = (*w as f32).max(tw);
                        let hit_h = (*h as f32).max(th);
                        let rect = Rect::from_min_size(
                            origin + vec2(*x as f32, *y as f32) * unit,
                            vec2(hit_w, hit_h) * unit,
                        );
                        let slider_id = Id::unique(("wal-slider", skin_ptr, index));
                        let resp = ui.interact(rect, slider_id, Sense::click_and_drag());
                        if resp.hovered() || resp.dragged() || resp.clicked() {
                            interacted = true;
                        }
                        let is_seek = action == "SEEK" || id.contains("seek");
                        let is_vol = action == "VOLUME" || id.contains("vol");
                        let is_pan = action == "PAN" || id.contains("balance");
                        let eq_target = eq_band_from_slider(action, param, id);
                        let value = if is_seek {
                            if duration_ms > 0 {
                                (position_ms as f32 / duration_ms as f32).clamp(0.0, 1.0)
                            } else {
                                0.0
                            }
                        } else if is_vol {
                            volume
                        } else if let Some(target) = eq_target {
                            match target {
                                None => eq_fraction(settings.preamp_db),
                                Some(b) => eq_fraction(settings.bands_db[b]),
                            }
                        } else if is_pan {
                            ((app.settings.balance + 1.0) * 0.5).clamp(0.0, 1.0)
                        } else {
                            0.5
                        };
                        let pointer_frac = resp.interact_pointer_pos().map(|pos| {
                            if *vertical {
                                (1.0 - (pos.y - rect.top()) / rect.height().max(1.0))
                                    .clamp(0.0, 1.0)
                            } else {
                                ((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0)
                            }
                        });
                        let live_drag = is_vol || is_pan || eq_target.is_some();
                        if (resp.clicked() || resp.drag_stopped() || (live_drag && resp.dragged()))
                            && let Some(frac) = pointer_frac
                        {
                            if is_seek && duration_ms > 0 {
                                app.actions
                                    .push(Action::Seek((frac * duration_ms as f32).round() as u32));
                            } else if is_vol {
                                let pct = (frac * 100.0).round() as u8;
                                if resp.dragged() && !resp.drag_stopped() {
                                    app.volume_preview = Some(frac);
                                    app.actions.push(Action::PreviewVolume(pct));
                                } else {
                                    app.volume_preview = None;
                                    app.actions.push(Action::SetVolume(pct));
                                }
                            } else if let Some(target) = eq_target {
                                let next_db = eq_decibels(frac);
                                match target {
                                    None => app.actions.push(Action::SetEqPreamp(next_db)),
                                    Some(b) => app.actions.push(Action::SetEqBand(b, next_db)),
                                }
                            } else if is_pan {
                                app.actions
                                    .push(Action::SetBalance((frac * 2.0 - 1.0).clamp(-1.0, 1.0)));
                            }
                        }
                        let notches = wheel_notches(ui, &resp);
                        if notches != 0 {
                            if is_vol {
                                let next =
                                    (i32::from(volume_percent) + notches * 5).clamp(0, 100) as u8;
                                app.volume_preview = None;
                                app.actions.push(Action::SetVolume(next));
                            } else if let Some(target) = eq_target {
                                let cur_db = match target {
                                    None => settings.preamp_db,
                                    Some(b) => settings.bands_db[b],
                                };
                                let next_db =
                                    (cur_db + notches as f32 * 1.5).clamp(-RANGE_DB, RANGE_DB);
                                match target {
                                    None => app.actions.push(Action::SetEqPreamp(next_db)),
                                    Some(b) => app.actions.push(Action::SetEqBand(b, next_db)),
                                }
                            }
                        }
                        let shown = if resp.dragged() {
                            pointer_frac.unwrap_or(value)
                        } else {
                            value
                        };
                        let chosen = if resp.is_pointer_button_down_on() {
                            down_thumb
                                .as_ref()
                                .or(hover_thumb.as_ref())
                                .or(thumb.as_ref())
                        } else if resp.hovered() {
                            hover_thumb.as_ref().or(thumb.as_ref())
                        } else {
                            thumb.as_ref()
                        };
                        if let Some(img_id) = chosen
                            && let Some(bmp) = wal.bitmaps.get(img_id)
                        {
                            let tex = texture_for(&ctx, skin_ptr, img_id, bmp);
                            let thumb_rect = if *vertical {
                                let travel = (rect.height() - th * unit).max(0.0);
                                let top = rect.top() + (1.0 - shown) * travel;
                                Rect::from_min_size(
                                    pos2(rect.center().x - tw * unit / 2.0, top),
                                    vec2(tw, th) * unit,
                                )
                            } else {
                                let travel = (rect.width() - tw * unit).max(0.0);
                                let left = rect.left() + shown * travel;
                                Rect::from_min_size(
                                    pos2(left, rect.center().y - th * unit / 2.0),
                                    vec2(tw, th) * unit,
                                )
                            };
                            ui.painter().image(
                                tex.id(),
                                thumb_rect,
                                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                    }
                    WalNode::Text {
                        x,
                        y,
                        w,
                        h,
                        display,
                        font: skin_font,
                        color,
                        font_size,
                        align,
                        ticker,
                    } => {
                        let text = format_display(display, now.as_ref(), position_ms, duration_ms);
                        if text.is_empty() {
                            continue;
                        }
                        let rect = Rect::from_min_size(
                            origin + vec2(*x as f32, *y as f32) * unit,
                            vec2(*w as f32, *h as f32) * unit,
                        );
                        let color = Color32::from_rgb(color[0], color[1], color[2]);
                        let (font, wal_font) = font_id_for(
                            &ctx,
                            skin_ptr,
                            wal,
                            skin_font.as_deref(),
                            (*font_size * 0.85 * unit).clamp(7.0, 28.0),
                        );
                        let text = match wal_font {
                            Some(wf) => wf.prepare_text(&text),
                            None => text,
                        };
                        let painter = ui.painter().with_clip_rect(rect);
                        let galley = crate::bidi::layout_line(&painter, text, font, color);
                        let y_pos = rect.center().y - galley.size().y / 2.0;
                        if *ticker && galley.size().x > rect.width() {
                            let gap = 28.0 * unit;
                            let span = galley.size().x + gap;
                            let offset = ((time_s * 24.0 * unit as f64) % span as f64) as f32;
                            painter.galley(
                                pos2(rect.left() - offset, y_pos),
                                galley.clone(),
                                color,
                            );
                            painter.galley(pos2(rect.left() - offset + span, y_pos), galley, color);
                            theme::repaint_after(&ctx, std::time::Duration::from_millis(50));
                        } else {
                            let x_pos = match align {
                                TextAlign::Left => rect.left(),
                                TextAlign::Center => rect.center().x - galley.size().x / 2.0,
                                TextAlign::Right => rect.right() - galley.size().x,
                            };
                            painter.galley(pos2(x_pos, y_pos), galley, color);
                        }
                    }
                    WalNode::EqBar { .. } => {}
                    WalNode::Vis {
                        x,
                        y,
                        w,
                        h,
                        band_color,
                        peak_color,
                    } => {
                        if app.settings.vis == crate::settings::VisMode::Off {
                            continue;
                        }
                        let rect = Rect::from_min_size(
                            origin + vec2(*x as f32, *y as f32) * unit,
                            vec2(*w as f32, *h as f32) * unit,
                        );
                        let sounding = app.visualizer_sounding(now.as_ref());
                        let samples = if sounding {
                            app.winamp
                                .tap
                                .window(vis::FFT_SAMPLES, app.visualizer_lag())
                        } else {
                            Vec::new()
                        };
                        let bars = app.winamp.analyser.step(&samples, Instant::now());
                        let band_c = Color32::from_rgb(band_color[0], band_color[1], band_color[2]);
                        let peak_c = Color32::from_rgb(peak_color[0], peak_color[1], peak_color[2]);
                        let count = bars.len().clamp(1, vis::BARS);
                        let step = rect.width() / count as f32;
                        let bar_w = (step - unit.max(1.0)).max(1.0);
                        for (i, bar) in bars.iter().take(count).enumerate() {
                            let h_px = ((bar.height as f32 / 15.0).clamp(0.0, 1.0) * rect.height())
                                .round();
                            if h_px > 0.5 {
                                let r = Rect::from_min_max(
                                    pos2(rect.left() + i as f32 * step, rect.bottom() - h_px),
                                    pos2(rect.left() + i as f32 * step + bar_w, rect.bottom()),
                                );
                                ui.painter().rect_filled(r, 0.0, band_c);
                            }
                            if let Some(peak) = bar.peak {
                                let p_px =
                                    ((peak as f32 / 16.0).clamp(0.0, 1.0) * rect.height()).round();
                                if p_px > 0.5 {
                                    let py = (rect.bottom() - p_px).max(rect.top());
                                    let cap = Rect::from_min_size(
                                        pos2(rect.left() + i as f32 * step, py),
                                        vec2(bar_w, unit.max(1.0)),
                                    );
                                    ui.painter().rect_filled(cap, 0.0, peak_c);
                                }
                            }
                        }
                        if sounding || !app.winamp.analyser.settled() {
                            theme::visualiser_frame(&ctx, app.visualiser_fps());
                        }
                    }
                }
            }

            if !interacted && bg_response.drag_started_by(egui::PointerButton::Primary) {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }
            fastframe_ui::Menu::new().show_context(&bg_response, |menu| {
                options_menu(app, menu.ui(), unit);
            });

            if eq_open && let Some(eq_panel) = &wal.equalizer {
                let eq_x = origin.x + ((total_w - eq_w) * 0.5).max(0.0);
                let eq_origin = pos2(eq_x, origin.y + deck_size.y);
                draw_skin_equalizer(app, ui, &ctx, wal, eq_panel, skin_ptr, eq_origin, unit);
            }

            if playlist_open {
                let pl_origin = pos2(origin.x, origin.y + deck_size.y + eq_h);
                if let Some(pl) = &wal.playlist {
                    draw_skin_playlist(
                        app,
                        ui,
                        &ctx,
                        wal,
                        pl,
                        skin_ptr,
                        pl_origin,
                        unit,
                        now.as_ref(),
                    );
                } else {
                    let pl_rect = Rect::from_min_size(pl_origin, vec2(deck_size.x, pl_h));
                    draw_playlist_drawer(app, ui, pl_rect, unit, now.as_ref());
                }
            }
        });
}

fn eq_fraction(gain_db: f32) -> f32 {
    ((gain_db + RANGE_DB) / (2.0 * RANGE_DB)).clamp(0.0, 1.0)
}

fn eq_decibels(fraction: f32) -> f32 {
    (fraction.clamp(0.0, 1.0) * 2.0 * RANGE_DB - RANGE_DB).clamp(-RANGE_DB, RANGE_DB)
}

fn eq_band_from_slider(action: &str, param: &str, id: &str) -> Option<Option<usize>> {
    if action == "EQ_PREAMP" || id == "preamp" || id == "eq0" {
        return Some(None);
    }
    if action == "EQ_BAND"
        && let Ok(n) = param.trim().parse::<usize>()
        && (1..=10).contains(&n)
    {
        return Some(Some(n - 1));
    }
    if let Some(n) = id
        .strip_prefix("eq")
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&n| (1..=10).contains(&n))
    {
        return Some(Some(n - 1));
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn draw_skin_equalizer(
    app: &mut App,
    ui: &mut Ui,
    ctx: &egui::Context,
    wal: &Wal,
    panel: &WalEqualizer,
    skin_ptr: usize,
    origin: egui::Pos2,
    unit: f32,
) {
    let settings: EqSettings = crate::app::eq_settings(&app.settings);

    // 1. Background and static layers in XML order.
    for node in &panel.nodes {
        if let WalNode::Layer { x, y, w, h, image } = node
            && let Some(bmp) = wal.bitmaps.get(image)
        {
            let tex = texture_for(ctx, skin_ptr, image, bmp);
            let bw = w.unwrap_or(bmp.width) as f32;
            let bh = h.unwrap_or(bmp.height) as f32;
            let rect = Rect::from_min_size(
                origin + vec2(*x as f32, *y as f32) * unit,
                vec2(bw, bh) * unit,
            );
            ui.painter().image(
                tex.id(),
                rect,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
    }

    // 2. Interactive EQ bars, sliders, and buttons.
    for (index, node) in panel.nodes.iter().enumerate() {
        match node {
            WalNode::EqBar {
                x,
                y,
                w,
                h,
                image,
                band,
            } => {
                if let Some(bmp) = wal.bitmaps.get(image) {
                    let bw = w.unwrap_or(bmp.width) as f32;
                    let bh = h.unwrap_or(bmp.height) as f32;
                    let rect = Rect::from_min_size(
                        origin + vec2(*x as f32, *y as f32) * unit,
                        vec2(bw, bh) * unit,
                    );
                    let resp = ui.interact(
                        rect.expand2(vec2(2.0 * unit, 2.0 * unit)),
                        Id::unique(("wal-eq-bar", skin_ptr, index)),
                        Sense::click_and_drag(),
                    );
                    let db = match band {
                        None => settings.preamp_db,
                        Some(b) => settings.bands_db[*b],
                    };
                    let mut frac = eq_fraction(db);
                    if (resp.clicked() || resp.dragged())
                        && let Some(pos) = resp.interact_pointer_pos()
                    {
                        frac =
                            (1.0 - (pos.y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0);
                        let next_db = eq_decibels(frac);
                        match band {
                            None => app.actions.push(Action::SetEqPreamp(next_db)),
                            Some(b) => app.actions.push(Action::SetEqBand(*b, next_db)),
                        }
                    }
                    let notches = wheel_notches(ui, &resp);
                    if notches != 0 {
                        let next_db = (db + notches as f32 * 1.5).clamp(-RANGE_DB, RANGE_DB);
                        match band {
                            None => app.actions.push(Action::SetEqPreamp(next_db)),
                            Some(b) => app.actions.push(Action::SetEqBand(*b, next_db)),
                        }
                    }
                    if frac > 0.01 {
                        let fill_h = (rect.height() * frac).max(1.0);
                        let fill_rect =
                            Rect::from_min_max(pos2(rect.left(), rect.bottom() - fill_h), rect.max);
                        let uv = Rect::from_min_max(pos2(0.0, 1.0 - frac), pos2(1.0, 1.0));
                        let tex = texture_for(ctx, skin_ptr, image, bmp);
                        let tint = if settings.on {
                            Color32::WHITE
                        } else {
                            Color32::from_gray(120)
                        };
                        ui.painter().image(tex.id(), fill_rect, uv, tint);
                    }
                }
            }
            WalNode::Slider {
                id,
                x,
                y,
                w,
                h,
                action,
                param,
                thumb,
                hover_thumb,
                down_thumb,
                vertical,
            } => {
                let thumb_bmp = thumb.as_ref().and_then(|k| wal.bitmaps.get(k));
                let (tw, th) = thumb_bmp.map_or((8.0, 8.0), |b| (b.width as f32, b.height as f32));
                let hit_w = (*w as f32).max(tw);
                let hit_h = (*h as f32).max(th);
                let rect = Rect::from_min_size(
                    origin + vec2(*x as f32, *y as f32) * unit,
                    vec2(hit_w, hit_h) * unit,
                );
                let resp = ui.interact(
                    rect,
                    Id::unique(("wal-eq-slider", skin_ptr, index)),
                    Sense::click_and_drag(),
                );
                let is_pan = action == "PAN" || id.contains("balance");
                let eq_target = eq_band_from_slider(action, param, id);
                let value = match eq_target {
                    Some(None) => eq_fraction(settings.preamp_db),
                    Some(Some(b)) => eq_fraction(settings.bands_db[b]),
                    None if is_pan => ((app.settings.balance + 1.0) * 0.5).clamp(0.0, 1.0),
                    None => 0.5,
                };
                let pointer_frac = resp.interact_pointer_pos().map(|pos| {
                    if *vertical {
                        (1.0 - (pos.y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0)
                    } else {
                        ((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0)
                    }
                });
                if (resp.clicked() || resp.dragged())
                    && let Some(frac) = pointer_frac
                {
                    if let Some(target) = eq_target {
                        let next_db = eq_decibels(frac);
                        match target {
                            None => app.actions.push(Action::SetEqPreamp(next_db)),
                            Some(b) => app.actions.push(Action::SetEqBand(b, next_db)),
                        }
                    } else if is_pan {
                        app.actions
                            .push(Action::SetBalance((frac * 2.0 - 1.0).clamp(-1.0, 1.0)));
                    }
                }
                if let Some(target) = eq_target {
                    let notches = wheel_notches(ui, &resp);
                    if notches != 0 {
                        let cur_db = match target {
                            None => settings.preamp_db,
                            Some(b) => settings.bands_db[b],
                        };
                        let next_db = (cur_db + notches as f32 * 1.5).clamp(-RANGE_DB, RANGE_DB);
                        match target {
                            None => app.actions.push(Action::SetEqPreamp(next_db)),
                            Some(b) => app.actions.push(Action::SetEqBand(b, next_db)),
                        }
                    }
                }
                let shown = if resp.dragged() {
                    pointer_frac.unwrap_or(value)
                } else {
                    value
                };
                let chosen = if resp.is_pointer_button_down_on() {
                    down_thumb
                        .as_ref()
                        .or(hover_thumb.as_ref())
                        .or(thumb.as_ref())
                } else if resp.hovered() {
                    hover_thumb.as_ref().or(thumb.as_ref())
                } else {
                    thumb.as_ref()
                };
                if let Some(img_id) = chosen
                    && let Some(bmp) = wal.bitmaps.get(img_id)
                {
                    let tex = texture_for(ctx, skin_ptr, img_id, bmp);
                    let thumb_rect = if *vertical {
                        let travel = (rect.height() - th * unit).max(0.0);
                        let top = rect.top() + (1.0 - shown) * travel;
                        Rect::from_min_size(
                            pos2(rect.center().x - tw * unit / 2.0, top),
                            vec2(tw, th) * unit,
                        )
                    } else {
                        let travel = (rect.width() - tw * unit).max(0.0);
                        let left = rect.left() + shown * travel;
                        Rect::from_min_size(
                            pos2(left, rect.center().y - th * unit / 2.0),
                            vec2(tw, th) * unit,
                        )
                    };
                    ui.painter().image(
                        tex.id(),
                        thumb_rect,
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
            }
            WalNode::Button {
                id,
                x,
                y,
                w,
                h,
                action,
                param,
                image,
                hover_image,
                down_image,
                active_image,
                tooltip,
                ..
            } => {
                let base_bmp = image.as_ref().and_then(|k| wal.bitmaps.get(k));
                let bw = w.unwrap_or_else(|| base_bmp.map_or(16, |b| b.width)) as f32;
                let bh = h.unwrap_or_else(|| base_bmp.map_or(16, |b| b.height)) as f32;
                let rect = Rect::from_min_size(
                    origin + vec2(*x as f32, *y as f32) * unit,
                    vec2(bw, bh) * unit,
                );
                let resp = ui.interact(
                    rect,
                    Id::unique(("wal-eq-btn", skin_ptr, index)),
                    Sense::click(),
                );
                let is_eq_on = action == "EQ_TOGGLE" || id == "eq-on" || id == "eq_power";
                let is_eq_auto = action == "EQ_AUTO" || id == "eq-auto" || id == "eq_auto";
                let is_presets = (action == "MENU"
                    && param.to_ascii_lowercase().contains("preset"))
                    || id.contains("preset");
                let chosen = if resp.is_pointer_button_down_on() {
                    down_image
                        .as_ref()
                        .or(hover_image.as_ref())
                        .or(image.as_ref())
                } else if resp.hovered() {
                    hover_image.as_ref().or(image.as_ref())
                } else if is_eq_on && settings.on {
                    active_image.as_ref().or(image.as_ref())
                } else {
                    image.as_ref()
                };
                if let Some(img_id) = chosen
                    && let Some(bmp) = wal.bitmaps.get(img_id)
                {
                    let tex = texture_for(ctx, skin_ptr, img_id, bmp);
                    ui.painter().image(
                        tex.id(),
                        rect,
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
                if is_presets {
                    egui::Popup::menu(&resp).show(|ui| {
                        for (preset_idx, preset) in eq::PRESETS.iter().enumerate() {
                            if ui.button(preset.name).clicked() {
                                app.actions.push(Action::ApplyEqPreset(preset_idx));
                                ui.close();
                            }
                        }
                    });
                } else if resp.clicked() {
                    if is_eq_on {
                        app.actions.push(Action::ToggleEq);
                    } else if is_eq_auto {
                        app.actions.push(Action::ApplyEqPreset(0));
                    } else if action == "CLOSE" || id == "eq" || id.contains("close") {
                        app.actions.push(Action::ToggleWinampEq);
                    }
                }
                if !tooltip.is_empty() {
                    resp.on_hover_text(tooltip);
                }
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_skin_playlist(
    app: &mut App,
    ui: &mut Ui,
    ctx: &egui::Context,
    wal: &Wal,
    pl: &WalPlaylist,
    skin_ptr: usize,
    origin: egui::Pos2,
    unit: f32,
    now: Option<&NowPlaying>,
) {
    // 1. Draw the skin's own playlist frame layers in XML order (background, edges, corners).
    for node in &pl.nodes {
        if let WalNode::Layer { x, y, w, h, image } = node
            && let Some(bmp) = wal.bitmaps.get(image)
        {
            let tex = texture_for(ctx, skin_ptr, image, bmp);
            let bw = w.unwrap_or(bmp.width) as f32;
            let bh = h.unwrap_or(bmp.height) as f32;
            let rect = Rect::from_min_size(
                origin + vec2(*x as f32, *y as f32) * unit,
                vec2(bw, bh) * unit,
            );
            ui.painter().image(
                tex.id(),
                rect,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
    }

    // 2. Build track rows (currently playing + queued tracks).
    let mut rows: Vec<(String, String, u32, Option<usize>)> = Vec::new();
    if let Some(now) = now {
        let label = if now.subtitle.is_empty() {
            now.title.clone()
        } else {
            format!("{} - {}", now.subtitle, now.title)
        };
        rows.push((label, now.uri.clone(), now.duration_ms, None));
    }
    if let Some(queue) = app.queue.get() {
        for (q_idx, item) in queue.queue.iter().enumerate() {
            let uri = item.uri().to_string();
            let artist = item.subtitle();
            let label = if artist.is_empty() {
                item.name().to_string()
            } else {
                format!("{artist} - {}", item.name())
            };
            rows.push((label, uri, item.duration_ms(), Some(q_idx)));
        }
    }

    // 3. Draw the track list inside the skin's exact standardframe content rectangle
    //    using the skin's own `wasabi.list.*` / `pledit.*` colors.
    let (cx, cy, cw, ch) = pl.content;
    let list_rect = Rect::from_min_size(
        origin + vec2(cx as f32, cy as f32) * unit,
        vec2(cw as f32, ch as f32) * unit,
    );
    let bg = Color32::from_rgb(pl.colors.bg[0], pl.colors.bg[1], pl.colors.bg[2]);
    let text_c = Color32::from_rgb(pl.colors.text[0], pl.colors.text[1], pl.colors.text[2]);
    let current_c = Color32::from_rgb(
        pl.colors.current[0],
        pl.colors.current[1],
        pl.colors.current[2],
    );
    let sel_bg = Color32::from_rgb(
        pl.colors.selected_bg[0],
        pl.colors.selected_bg[1],
        pl.colors.selected_bg[2],
    );
    let sel_text = Color32::from_rgb(
        pl.colors.selected_text[0],
        pl.colors.selected_text[1],
        pl.colors.selected_text[2],
    );

    ui.painter().rect_filled(list_rect, 0.0, bg);
    let mut list_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(list_rect.shrink(2.0 * unit))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    list_ui.set_clip_rect(list_rect);
    let (row_font, row_wal_font) =
        font_id_for(ctx, skin_ptr, wal, None, (10.5 * unit).clamp(8.5, 16.0));
    let row_h = 16.0 * unit;
    egui::ScrollArea::vertical()
        .id_salt(("wal-skin-playlist-scroll", skin_ptr))
        .auto_shrink([false, false])
        .show(&mut list_ui, |ui| {
            for (idx, (label, uri, dur_ms, queued_idx)) in rows.iter().enumerate() {
                let (row_rect, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
                let is_current = queued_idx.is_none();
                if is_current || resp.hovered() {
                    ui.painter().rect_filled(row_rect, 0.0, sel_bg);
                }
                let color = if is_current {
                    current_c
                } else if resp.hovered() {
                    sel_text
                } else {
                    text_c
                };
                let secs = dur_ms / 1000;
                let dur_text = format!("{}:{:02}", secs / 60, secs % 60);
                let time_w = 32.0 * unit;
                let title_clip = Rect::from_min_max(
                    row_rect.min,
                    pos2(row_rect.right() - time_w, row_rect.bottom()),
                );
                let row_text = format!("{}. {label}", idx + 1);
                let row_text = match row_wal_font {
                    Some(wf) => wf.prepare_text(&row_text),
                    None => row_text,
                };
                let title_painter = ui.painter().with_clip_rect(title_clip);
                crate::bidi::paint_line(
                    &title_painter,
                    row_rect.left() + 3.0 * unit,
                    title_clip.right() - 2.0 * unit,
                    row_rect.center().y,
                    &row_text,
                    row_font.clone(),
                    color,
                );
                ui.painter().text(
                    pos2(row_rect.right() - 3.0 * unit, row_rect.center().y),
                    Align2::RIGHT_CENTER,
                    dur_text,
                    row_font.clone(),
                    color,
                );
                if resp.double_clicked()
                    && let Some(q_idx) = queued_idx
                {
                    app.actions.push(Action::PlayFromRow {
                        context: RowContext::Queue,
                        uri: uri.clone(),
                        index: *q_idx as u32,
                    });
                }
            }
        });

    // 4. Draw the skin's own playlist buttons and title/info text on top of the frame.
    let total_secs: u64 = rows
        .iter()
        .map(|(_, _, dur, _)| u64::from(*dur) / 1000)
        .sum();
    let pe_info = format!(
        "{} ITEMS  {:02}:{:02}",
        rows.len(),
        total_secs / 60,
        total_secs % 60
    );

    for (index, node) in pl.nodes.iter().enumerate() {
        match node {
            WalNode::Button {
                id,
                x,
                y,
                w,
                h,
                action,
                image,
                hover_image,
                down_image,
                tooltip,
                ..
            } => {
                let base_bmp = image.as_ref().and_then(|k| wal.bitmaps.get(k));
                let bw = w.unwrap_or_else(|| base_bmp.map_or(14, |b| b.width)) as f32;
                let bh = h.unwrap_or_else(|| base_bmp.map_or(14, |b| b.height)) as f32;
                let rect = Rect::from_min_size(
                    origin + vec2(*x as f32, *y as f32) * unit,
                    vec2(bw, bh) * unit,
                );
                let resp = ui.interact(
                    rect,
                    Id::unique(("wal-pl-btn", skin_ptr, index)),
                    Sense::click(),
                );
                let chosen = if resp.is_pointer_button_down_on() {
                    down_image
                        .as_ref()
                        .or(hover_image.as_ref())
                        .or(image.as_ref())
                } else if resp.hovered() {
                    hover_image.as_ref().or(image.as_ref())
                } else {
                    image.as_ref()
                };
                if let Some(img_id) = chosen
                    && let Some(bmp) = wal.bitmaps.get(img_id)
                {
                    let tex = texture_for(ctx, skin_ptr, img_id, bmp);
                    ui.painter().image(
                        tex.id(),
                        rect,
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
                if resp.clicked() && (action == "CLOSE" || id.contains("close")) {
                    app.actions.push(Action::ToggleWinampPlaylist);
                }
                if !tooltip.is_empty() {
                    resp.on_hover_text(tooltip);
                }
            }
            WalNode::Text {
                x,
                y,
                w,
                h,
                display,
                font: skin_font,
                color,
                font_size,
                align,
                ..
            } => {
                let text = match display.as_str() {
                    "componentname" => "PLAYLIST".to_string(),
                    "pe_info" => pe_info.clone(),
                    _ => continue,
                };
                let rect = Rect::from_min_size(
                    origin + vec2(*x as f32, *y as f32) * unit,
                    vec2(*w as f32, *h as f32) * unit,
                );
                let color = Color32::from_rgb(color[0], color[1], color[2]);
                let (font, wf) = font_id_for(
                    ctx,
                    skin_ptr,
                    wal,
                    skin_font.as_deref(),
                    (*font_size * 0.85 * unit).clamp(7.0, 24.0),
                );
                let text = match wf {
                    Some(wf) => wf.prepare_text(&text),
                    None => text,
                };
                let (pos, align2) = match align {
                    TextAlign::Left => (pos2(rect.left(), rect.center().y), Align2::LEFT_CENTER),
                    TextAlign::Center => (rect.center(), Align2::CENTER_CENTER),
                    TextAlign::Right => (pos2(rect.right(), rect.center().y), Align2::RIGHT_CENTER),
                };
                ui.painter()
                    .with_clip_rect(rect)
                    .text(pos, align2, text, font, color);
            }
            _ => {}
        }
    }
}

fn draw_playlist_drawer(
    app: &mut App,
    ui: &mut Ui,
    rect: Rect,
    unit: f32,
    now: Option<&NowPlaying>,
) {
    let painter = ui.painter();
    let outer_radius = egui::CornerRadius::same(6);
    // Metallic bezel + dark LCD interior matching the Pioneer car-stereo look.
    painter.rect_filled(rect, outer_radius, Color32::from_rgb(0x9a, 0x9e, 0xa4));
    let inner = rect.shrink(5.0 * unit);
    painter.rect_filled(
        inner,
        egui::CornerRadius::same(4),
        Color32::from_rgb(0x0b, 0x0d, 0x10),
    );
    painter.rect_stroke(
        inner,
        egui::CornerRadius::same(4),
        egui::Stroke::new(1.0, Color32::from_rgb(0x3a, 0x42, 0x4d)),
        egui::StrokeKind::Inside,
    );

    let header_h = 22.0 * unit;
    let header_rect = Rect::from_min_size(inner.min, vec2(inner.width(), header_h));
    painter.rect_filled(
        header_rect,
        egui::CornerRadius {
            nw: 4,
            ne: 4,
            sw: 0,
            se: 0,
        },
        Color32::from_rgb(0x18, 0x1c, 0x22),
    );
    painter.text(
        pos2(header_rect.left() + 8.0 * unit, header_rect.center().y),
        Align2::LEFT_CENTER,
        "PLAYLIST",
        FontId::proportional((10.5 * unit).clamp(9.0, 16.0)),
        Color32::from_rgb(0x67, 0x9a, 0xc5),
    );
    let close_rect = Rect::from_min_size(
        pos2(header_rect.right() - 22.0 * unit, header_rect.top()),
        vec2(22.0 * unit, header_h),
    );
    let close_resp = ui.interact(close_rect, Id::unique("wal-pl-close"), Sense::click());
    painter.text(
        close_rect.center(),
        Align2::CENTER_CENTER,
        "×",
        FontId::proportional((13.0 * unit).clamp(11.0, 18.0)),
        if close_resp.hovered() {
            Color32::WHITE
        } else {
            Color32::from_rgb(0xa0, 0xa8, 0xb4)
        },
    );
    if close_resp.clicked() {
        app.actions.push(Action::ToggleWinampPlaylist);
    }

    // Build track rows: currently playing + queued tracks.
    let mut rows: Vec<(String, String, u32, Option<usize>)> = Vec::new();
    if let Some(now) = now {
        let label = if now.subtitle.is_empty() {
            now.title.clone()
        } else {
            format!("{} - {}", now.subtitle, now.title)
        };
        rows.push((label, now.uri.clone(), now.duration_ms, None));
    }
    if let Some(queue) = app.queue.get() {
        for (q_idx, item) in queue.queue.iter().enumerate() {
            let uri = item.uri().to_string();
            let artist = item.subtitle();
            let label = if artist.is_empty() {
                item.name().to_string()
            } else {
                format!("{artist} - {}", item.name())
            };
            rows.push((label, uri, item.duration_ms(), Some(q_idx)));
        }
    }

    let list_rect = Rect::from_min_max(
        pos2(inner.left() + 4.0 * unit, header_rect.bottom() + 2.0 * unit),
        pos2(inner.right() - 4.0 * unit, inner.bottom() - 4.0 * unit),
    );
    let mut list_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(list_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    list_ui.set_clip_rect(list_rect);
    let row_font = FontId::proportional((11.0 * unit).clamp(9.0, 16.0));
    let row_h = 18.0 * unit;
    egui::ScrollArea::vertical()
        .id_salt("wal-playlist-scroll")
        .auto_shrink([false, false])
        .show(&mut list_ui, |ui| {
            for (idx, (label, uri, dur_ms, queued_idx)) in rows.iter().enumerate() {
                let (row_rect, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
                let is_current = queued_idx.is_none();
                if is_current {
                    ui.painter()
                        .rect_filled(row_rect, 2.0, Color32::from_rgb(0x12, 0x26, 0x4a));
                } else if resp.hovered() {
                    ui.painter()
                        .rect_filled(row_rect, 2.0, Color32::from_rgb(0x1c, 0x24, 0x30));
                }
                let text_color = if is_current {
                    Color32::WHITE
                } else {
                    Color32::from_rgb(0x85, 0xc0, 0x62)
                };
                let secs = dur_ms / 1000;
                let dur_text = format!("{}:{:02}", secs / 60, secs % 60);
                let time_w = 34.0 * unit;
                let title_clip = Rect::from_min_max(
                    row_rect.min,
                    pos2(row_rect.right() - time_w, row_rect.bottom()),
                );
                let title_painter = ui.painter().with_clip_rect(title_clip);
                let row_text = format!("{}. {label}", idx + 1);
                crate::bidi::paint_line(
                    &title_painter,
                    row_rect.left() + 4.0 * unit,
                    title_clip.right() - 2.0 * unit,
                    row_rect.center().y,
                    &row_text,
                    row_font.clone(),
                    text_color,
                );
                ui.painter().text(
                    pos2(row_rect.right() - 4.0 * unit, row_rect.center().y),
                    Align2::RIGHT_CENTER,
                    dur_text,
                    row_font.clone(),
                    text_color,
                );
                if resp.double_clicked()
                    && let Some(q_idx) = queued_idx
                {
                    app.actions.push(Action::PlayFromRow {
                        context: RowContext::Queue,
                        uri: uri.clone(),
                        index: *q_idx as u32,
                    });
                }
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn button_active(
    action: &str,
    param: &str,
    id: &str,
    playing: bool,
    shuffle: bool,
    repeat: RepeatMode,
    eq_open: bool,
    playlist_open: bool,
    toggle: bool,
) -> bool {
    let param_lower = param.to_ascii_lowercase();
    if action == "SHUFFLE" || id.contains("shuffle") {
        shuffle
    } else if action == "REPEAT" || id.contains("repeat") {
        repeat != RepeatMode::Off
    } else if id == "eq"
        || (action == "TOGGLE" && (param_lower.contains("eq") || param_lower.contains("egal")))
    {
        eq_open
    } else if id == "pl" || (action == "TOGGLE" && param_lower.contains("pl")) {
        playlist_open
    } else if toggle && (action == "PLAY" || id == "play") {
        playing
    } else {
        false
    }
}

fn dispatch_button(
    app: &mut App,
    ctx: &egui::Context,
    action: &str,
    param: &str,
    id: &str,
    playing: bool,
) {
    let param_lower = param.to_ascii_lowercase();
    match action {
        "PLAY" => {
            if !playing {
                app.actions.push(Action::TogglePlay);
            }
        }
        "PAUSE" => {
            app.actions.push(Action::TogglePlay);
        }
        "STOP" => {
            if playing {
                app.actions.push(Action::TogglePlay);
            }
            app.actions.push(Action::Seek(0));
        }
        "PREV" => app.actions.push(Action::Previous),
        "NEXT" => app.actions.push(Action::Next),
        "SHUFFLE" => app.actions.push(Action::ToggleShuffle),
        "REPEAT" => app.actions.push(Action::CycleRepeat),
        "EQ_TOGGLE" => app.actions.push(Action::ToggleEq),
        "EQ_AUTO" => app.actions.push(Action::ApplyEqPreset(0)),
        "EJECT" | "CLOSE" => app.actions.push(Action::ToggleWinampWindow),
        "MINIMIZE" => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
        "TOGGLE" if param_lower.contains("pl") => app.actions.push(Action::ToggleWinampPlaylist),
        "TOGGLE" if param_lower.contains("eq") || param_lower.contains("egal") => {
            app.actions.push(Action::ToggleWinampEq);
        }
        _ => {
            if id == "pl" {
                app.actions.push(Action::ToggleWinampPlaylist);
            } else if id == "eq" {
                app.actions.push(Action::ToggleWinampEq);
            } else if id == "play" {
                if !playing {
                    app.actions.push(Action::TogglePlay);
                }
            } else if id == "pause" {
                app.actions.push(Action::TogglePlay);
            } else if id == "stop" {
                if playing {
                    app.actions.push(Action::TogglePlay);
                }
                app.actions.push(Action::Seek(0));
            } else if id.contains("prev") || id == "back" {
                app.actions.push(Action::Previous);
            } else if id.contains("next") || id == "forward" {
                app.actions.push(Action::Next);
            } else if id.contains("shuffle") {
                app.actions.push(Action::ToggleShuffle);
            } else if id.contains("repeat") {
                app.actions.push(Action::CycleRepeat);
            } else if id.contains("close") || id.contains("eject") {
                app.actions.push(Action::ToggleWinampWindow);
            } else if id.contains("min") {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
            }
        }
    }
}

fn format_display(
    display: &str,
    now: Option<&NowPlaying>,
    position_ms: u32,
    duration_ms: u32,
) -> String {
    match display {
        "songname" => match now {
            Some(now) if !now.subtitle.is_empty() => format!("{} - {}", now.subtitle, now.title),
            Some(now) => now.title.clone(),
            None => "Spotifast".into(),
        },
        "time" => {
            let secs = position_ms / 1000;
            format!("{:02}:{:02}", secs / 60, secs % 60)
        }
        "songlength" => {
            let secs = duration_ms / 1000;
            format!("{:02}:{:02}", secs / 60, secs % 60)
        }
        "songbitrate" => "320 KBPS".into(),
        "songsamplerate" => "44.1 KHZ".into(),
        _ => String::new(),
    }
}
