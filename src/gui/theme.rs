//! Colours, fonts and the few custom widgets of the GUI.
//!
//! One dark, neutral theme: grey surfaces and a calm blue accent. Red is reserved
//! for deleting and errors, amber for warnings.

use eframe::egui::{
    self, pos2, vec2, Color32, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin,
    Response, RichText, Rounding, Sense, Stroke, TextStyle, Ui, WidgetInfo, WidgetType,
};

pub const BG: Color32 = Color32::from_rgb(22, 24, 28);
pub const SIDEBAR: Color32 = Color32::from_rgb(17, 19, 22);
pub const CARD: Color32 = Color32::from_rgb(30, 33, 38);
pub const HOVER: Color32 = Color32::from_rgb(39, 43, 50);
pub const BORDER: Color32 = Color32::from_rgb(46, 50, 58);
pub const CONTROL_BORDER: Color32 = Color32::from_rgb(98, 105, 118);
pub const TEXT: Color32 = Color32::from_rgb(228, 231, 236);
pub const MUTED: Color32 = Color32::from_rgb(150, 157, 170);
pub const ACCENT: Color32 = Color32::from_rgb(70, 104, 146);
pub const ERROR: Color32 = Color32::from_rgb(222, 118, 110);
pub const WARN: Color32 = Color32::from_rgb(222, 170, 76);

const SEMIBOLD: &str = "semibold";

/// Use the fonts Windows already has, so nothing is added to the .exe. egui's
/// own fonts stay as the fallback (and supply the icons).
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let dir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("Fonts");
    let mut semibold = fonts.families[&FontFamily::Proportional].clone();
    for (file, name) in [("segoeui.ttf", "ui"), ("seguisb.ttf", SEMIBOLD), ("consola.ttf", "mono")] {
        let Ok(bytes) = std::fs::read(dir.join(file)) else {
            continue;
        };
        fonts.font_data.insert(name.into(), FontData::from_owned(bytes));
        let family = match name {
            "ui" => fonts.families.get_mut(&FontFamily::Proportional),
            "mono" => fonts.families.get_mut(&FontFamily::Monospace),
            _ => Some(&mut semibold),
        };
        if let Some(list) = family {
            list.insert(0, name.into());
        }
    }
    fonts.families.insert(FontFamily::Name(SEMIBOLD.into()), semibold);
    fonts
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());

    let mut style = (*ctx.style()).clone();
    for (text_style, size) in [
        (TextStyle::Small, 12.0),
        (TextStyle::Body, 14.0),
        (TextStyle::Button, 14.0),
    ] {
        style.text_styles.insert(text_style, FontId::proportional(size));
    }
    style.text_styles.insert(TextStyle::Monospace, FontId::monospace(12.5));
    style.spacing.item_spacing = vec2(8.0, 6.0);
    style.spacing.button_padding = vec2(12.0, 6.0);
    style.spacing.interact_size.y = 30.0;

    let v = &mut style.visuals;
    *v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.window_stroke = Stroke::new(1.0_f32, BORDER);
    v.window_rounding = Rounding::same(6.0);
    v.extreme_bg_color = SIDEBAR;
    v.hyperlink_color = Color32::from_rgb(120, 170, 230);
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = Stroke::new(1.0_f32, TEXT);
    v.widgets.noninteractive.fg_stroke.color = TEXT;
    v.widgets.noninteractive.bg_stroke.color = BORDER;
    for (w, fill, border) in [
        (&mut v.widgets.inactive, CARD, BORDER),
        (&mut v.widgets.hovered, HOVER, CONTROL_BORDER),
        (&mut v.widgets.active, BORDER, CONTROL_BORDER),
        (&mut v.widgets.open, HOVER, CONTROL_BORDER),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0_f32, border);
        w.fg_stroke = Stroke::new(1.0_f32, TEXT);
        w.rounding = Rounding::same(4.0);
        w.expansion = 0.0;
    }
    ctx.set_style(style);
}

pub fn strong(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text)
        .font(FontId::new(size, FontFamily::Name(SEMIBOLD.into())))
        .color(TEXT)
}

pub fn small(text: impl Into<String>) -> RichText {
    RichText::new(text).size(12.5).color(MUTED)
}

pub fn card() -> Frame {
    Frame::none()
        .fill(CARD)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .rounding(Rounding::same(6.0))
        .inner_margin(Margin::symmetric(14.0, 8.0))
}

/// A flat outlined button for the main actions; only the caption is coloured.
pub fn action(text: &str, color: Color32) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).color(color)).min_size(vec2(96.0, 30.0))
}

/// A secondary action drawn as plain text that lights up under the pointer.
/// `current` marks the active choice of a switch.
pub fn link(ui: &mut Ui, text: impl Into<egui::WidgetText>, current: bool) -> Response {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(0.0, 2.0);
        ui.spacing_mut().interact_size.y = 22.0;
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.fg_stroke.color = if current { TEXT } else { MUTED };
        ui.add(egui::Button::new(text).frame(false))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
    })
    .inner
}

/// Tri-state checkbox without a caption; `label` is for screen readers.
pub fn checkbox(ui: &mut Ui, checked: bool, partial: bool, label: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, enabled, checked, label));
    let on = checked || partial;
    let border = if resp.hovered() || resp.has_focus() { TEXT } else { CONTROL_BORDER };
    let (fill, border) = if on { (ACCENT, ACCENT) } else { (SIDEBAR, border) };
    let p = ui.painter();
    p.rect(rect, Rounding::same(3.0), fill, Stroke::new(1.0_f32, border));
    let mark = Stroke::new(2.0_f32, Color32::WHITE);
    let c = rect.center();
    if checked {
        p.line_segment([pos2(c.x - 4.5, c.y), pos2(c.x - 1.2, c.y + 3.4)], mark);
        p.line_segment([pos2(c.x - 1.2, c.y + 3.4), pos2(c.x + 4.8, c.y - 3.4)], mark);
    } else if partial {
        p.line_segment([pos2(c.x - 4.0, c.y), pos2(c.x + 4.0, c.y)], mark);
    }
    resp
}

/// A checkbox with a clickable caption; true when clicked.
pub fn labelled_checkbox(ui: &mut Ui, checked: bool, label: &str) -> bool {
    ui.horizontal(|ui| {
        let caption = egui::Label::new(label).selectable(false).sense(Sense::click());
        checkbox(ui, checked, false, label).clicked() | ui.add(caption).clicked()
    })
    .inner
}

/// The expand arrow left of a checkbox: points right when folded, down when open.
pub fn chevron(ui: &mut Ui, open: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
    let c = rect.center();
    let points = if open {
        [vec2(-4.0, -2.0), vec2(0.0, 2.0), vec2(4.0, -2.0)]
    } else {
        [vec2(-2.0, -4.0), vec2(2.0, 0.0), vec2(-2.0, 4.0)]
    };
    let stroke = Stroke::new(1.5_f32, MUTED);
    ui.painter().line_segment([c + points[0], c + points[1]], stroke);
    ui.painter().line_segment([c + points[1], c + points[2]], stroke);
}

/// One sidebar entry: icon, caption and an optional counter on the right.
pub fn nav_item(
    ui: &mut Ui,
    icon: &str,
    label: &str,
    badge: Option<(String, Color32)>,
    selected: bool,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, enabled, selected, label));
    let p = ui.painter();
    if selected || resp.hovered() || resp.has_focus() {
        p.rect_filled(rect, Rounding::same(4.0), if selected { HOVER } else { CARD });
    }
    if selected {
        let bar = egui::Rect::from_min_size(
            pos2(rect.left(), rect.top() + 8.0),
            vec2(3.0, rect.height() - 16.0),
        );
        p.rect_filled(bar, Rounding::same(2.0), ACCENT);
    }
    let color = if selected { TEXT } else { MUTED };
    let y = rect.center().y;
    // Centre the drawn shape itself: the glyphs sit at different heights in the font.
    let icon = p.layout_no_wrap(icon.to_owned(), FontId::proportional(15.0), color);
    let offset = icon.mesh_bounds.center().to_vec2();
    p.galley(pos2(rect.left() + 22.0, y) - offset, icon, color);
    p.text(pos2(rect.left() + 40.0, y), egui::Align2::LEFT_CENTER, label, FontId::proportional(14.0), color);
    if let Some((text, color)) = badge {
        p.text(pos2(rect.right() - 10.0, y), egui::Align2::RIGHT_CENTER, text, FontId::proportional(12.5), color);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// The app icon scaled down smoothly for the sidebar.
pub fn logo(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon.png")).ok()?;
    let (w, h) = (icon.width as usize, icon.height as usize);
    let step = (w / 64).max(1);
    let (nw, nh) = (w / step, h / step);
    let mut rgba = Vec::with_capacity(nw * nh * 4);
    for y in 0..nh {
        for x in 0..nw {
            for channel in 0..4 {
                let mut sum = 0usize;
                for dy in 0..step {
                    for dx in 0..step {
                        sum += icon.rgba[((y * step + dy) * w + x * step + dx) * 4 + channel] as usize;
                    }
                }
                rgba.push((sum / (step * step)) as u8);
            }
        }
    }
    let image = egui::ColorImage::from_rgba_unmultiplied([nw, nh], &rgba);
    Some(ctx.load_texture("logo", image, egui::TextureOptions::LINEAR))
}
