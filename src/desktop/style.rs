//! Shared type ramp, controls and colors. All geometry is in logical points.

use eframe::egui::{
    self, Align2, Color32 as Color, FontData, FontDefinitions, FontFamily, FontId, Painter, Pos2,
    Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2,
};
use lucide_icons::Icon;

pub const BG: Color = Color::from_rgb(15, 18, 24);
pub const PANEL: Color = Color::from_rgb(22, 26, 33);
pub const PLOT: Color = Color::from_rgb(14, 18, 24);
pub const FIELD: Color = Color::from_rgb(32, 38, 47);
pub const HOT: Color = Color::from_rgb(43, 51, 62);
pub const LINE: Color = Color::from_rgb(49, 56, 67);
pub const GRID: Color = Color::from_rgb(38, 45, 54);
pub const MAIN: Color = Color::from_rgb(238, 243, 250);
pub const TEXT: Color = Color::from_rgb(188, 198, 212);
pub const MUTED: Color = Color::from_rgb(143, 156, 173);
pub const DARK: Color = Color::from_rgb(12, 31, 30);
pub const MINT: Color = Color::from_rgb(87, 230, 191);
pub const LILAC: Color = Color::from_rgb(179, 157, 255);
pub const AMBER: Color = Color::from_rgb(255, 196, 108);
pub const RED: Color = Color::from_rgb(255, 119, 122);
pub const PAIR: [Color; 2] = [MINT, LILAC];

const BOLD: &str = "Inter SemiBold";
const MONO: &str = "JetBrains Mono";
const NUMBER: &str = "JetBrains Bold";
const ICON: &str = "Lucide";
const JP: &str = "BIZ UDP";

pub fn setup(ctx: &egui::Context) {
    let mut def = FontDefinitions::default();
    let faces: [(&str, &'static [u8]); 6] = [
        (
            "Inter",
            include_bytes!("../../assets/fonts/Inter-Medium.ttf"),
        ),
        (
            BOLD,
            include_bytes!("../../assets/fonts/Inter-SemiBold.ttf"),
        ),
        (
            MONO,
            include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf"),
        ),
        (
            NUMBER,
            include_bytes!("../../assets/fonts/JetBrainsMono-Bold.ttf"),
        ),
        (
            JP,
            include_bytes!("../../assets/fonts/BIZUDPGothic-Regular.ttf"),
        ),
        (ICON, lucide_icons::LUCIDE_FONT_BYTES),
    ];
    for (name, bytes) in faces {
        def.font_data
            .insert(name.into(), FontData::from_static(bytes).into());
    }
    let fallback = def.families[&FontFamily::Proportional].clone();
    for (family, name) in [
        (FontFamily::Proportional, "Inter"),
        (FontFamily::Monospace, MONO),
        (FontFamily::Name(BOLD.into()), BOLD),
        (FontFamily::Name(NUMBER.into()), NUMBER),
        (FontFamily::Name(ICON.into()), ICON),
    ] {
        let mut list = vec![name.to_owned(), JP.into()];
        list.extend(fallback.clone());
        def.families.insert(family, list);
    }
    ctx.set_fonts(def);
    ctx.set_theme(egui::Theme::Dark);
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = PANEL;
    visuals.window_fill = PANEL;
    visuals.extreme_bg_color = BG;
    visuals.window_stroke = Stroke::new(1., LINE);
    visuals.override_text_color = Some(MAIN);
    visuals.selection.bg_fill = MINT.gamma_multiply(0.28);
    visuals.selection.stroke = Stroke::new(1., MINT);
    visuals.hyperlink_color = MINT;
    visuals.widgets.inactive.weak_bg_fill = FIELD;
    visuals.widgets.hovered.weak_bg_fill = HOT;
    visuals.widgets.active.bg_fill = MINT;
    ctx.set_visuals(visuals);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = vec2(8., 8.);
        s.spacing.interact_size.y = 30.;
        s.spacing.button_padding = vec2(11., 5.);
        s.spacing.combo_width = 112.;
        s.text_styles.insert(egui::TextStyle::Body, font(14.));
        s.text_styles.insert(egui::TextStyle::Button, font(14.));
        s.text_styles.insert(egui::TextStyle::Heading, bold(20.));
        s.interaction.tooltip_delay = 0.45;
        s.animation_time = 0.12;
    });
}

pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD.into()))
}
pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}
pub fn number(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(NUMBER.into()))
}

pub fn icon(p: &Painter, at: Pos2, symbol: Icon, size: f32, color: Color) {
    p.text(
        at,
        Align2::CENTER_CENTER,
        char::from(symbol),
        FontId::new(size, FontFamily::Name(ICON.into())),
        color,
    );
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w.max(0.), h.max(0.)))
}

pub fn line(p: &Painter, a: Pos2, b: Pos2, c: Color) {
    p.line_segment([a, b], Stroke::new(1., c));
}

pub fn border(p: &Painter, r: Rect, radius: f32, c: Color) {
    p.rect_stroke(r, radius, Stroke::new(1., c), StrokeKind::Inside);
}

pub fn elide(p: &Painter, r: Rect, label: &str, face: FontId, color: Color) {
    let clean: String = label
        .chars()
        .filter(|c| !c.is_control())
        .take(260)
        .collect();
    let mut galley = p.layout_no_wrap(clean.clone(), face.clone(), color);
    if galley.size().x > r.width() {
        let mut lo = 0;
        let mut hi = clean.chars().count();
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            let value: String = clean.chars().take(mid).chain(['…']).collect();
            if p.layout_no_wrap(value, face.clone(), color).size().x <= r.width() {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        galley = p.layout_no_wrap(clean.chars().take(lo).chain(['…']).collect(), face, color);
    }
    p.with_clip_rect(r).galley(
        pos2(r.left(), r.center().y - galley.size().y / 2.),
        galley,
        color,
    );
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Bare,
    Field,
    Primary,
    Active,
    Danger,
}

/// Explicit geometry for dense meter workspaces, with standard focus and
/// AccessKit labels even when only an icon fits.
#[derive(Default)]
pub struct Button<'a> {
    label: &'a str,
    glyph: Option<Icon>,
    help: &'a str,
    tone: Tone,
    compact: bool,
    disabled: bool,
}

impl<'a> Button<'a> {
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            ..Default::default()
        }
    }
    pub fn icon(mut self, value: Icon) -> Self {
        self.glyph = Some(value);
        self
    }
    pub fn tip(mut self, value: &'a str) -> Self {
        self.help = value;
        self
    }
    pub fn tone(mut self, value: Tone) -> Self {
        self.tone = value;
        self
    }
    pub fn compact(mut self, value: bool) -> Self {
        self.compact = value;
        self
    }
    pub fn disabled(mut self, value: bool) -> Self {
        self.disabled = value;
        self
    }
    pub fn show(self, ui: &Ui, rect: Rect, id: impl std::hash::Hash + std::fmt::Debug) -> Response {
        let sense = if self.disabled {
            Sense::hover()
        } else {
            Sense::click()
        };
        let mut response = ui.interact(rect, ui.scope_id().with(id), sense);
        response.widget_info(|| WidgetInfo::labeled(Role::Button, !self.disabled, self.label));
        if !self.disabled {
            response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        let p = ui.painter();
        let over = response.hovered() && !self.disabled;
        let (bg, mut fg) = match self.tone {
            Tone::Primary => (MINT, DARK),
            Tone::Field => (FIELD, MAIN),
            Tone::Active => (Color::from_rgb(28, 57, 55), MINT),
            Tone::Danger => (Color::from_rgb(67, 39, 46), RED),
            Tone::Bare => (Color::TRANSPARENT, TEXT),
        };
        if self.disabled {
            fg = Color::from_rgb(101, 113, 129);
        }
        let fill = if self.disabled && self.tone == Tone::Primary {
            FIELD
        } else if response.is_pointer_button_down_on() && !self.disabled {
            if self.tone == Tone::Primary {
                MINT.gamma_multiply(0.85)
            } else {
                LINE
            }
        } else if over {
            if self.tone == Tone::Primary {
                Color::from_rgb(126, 244, 212)
            } else {
                HOT
            }
        } else {
            bg
        };
        p.rect_filled(rect, 6., fill);
        if self.tone == Tone::Field {
            border(p, rect, 6., LINE);
        }
        if response.has_focus() {
            border(p, rect.expand(2.), 8., MINT);
        }
        let face = if self.tone == Tone::Primary {
            bold(13.)
        } else {
            font(13.)
        };
        let glyph_size = if self.compact { 17. } else { 16. };
        let text = if self.compact { "" } else { self.label };
        let text_width = p.layout_no_wrap(text.to_owned(), face.clone(), fg).size().x;
        let icon_space = if self.glyph.is_some() {
            glyph_size + if text.is_empty() { 0. } else { 7. }
        } else {
            0.
        };
        let mut x = (rect.center().x - 0.5 * (text_width + icon_space)).max(rect.left() + 3.);
        if let Some(symbol) = self.glyph {
            icon(
                p,
                pos2(x + glyph_size * 0.5, rect.center().y),
                symbol,
                glyph_size,
                fg,
            );
            x += icon_space;
        }
        if !text.is_empty() {
            let max = rect.right() - x - 3.;
            elide(
                p,
                super::style::rect(x, rect.top(), max, rect.height()),
                text,
                face,
                fg,
            );
        }
        if !self.help.is_empty() || self.compact {
            response = response.on_hover_text(if self.help.is_empty() {
                self.label
            } else {
                self.help
            });
        }
        response
    }
}

pub fn time(seconds: f64) -> String {
    let ms = (seconds.max(0.) * 1000.).round() as u64;
    format!("{:02}:{:02}.{:03}", ms / 60000, (ms / 1000) % 60, ms % 1000)
}

pub fn frequency(f: f32) -> String {
    if f >= 1000. {
        format!("{:.2} kHz", f / 1000.)
    } else {
        format!("{f:.1} Hz")
    }
}

pub fn note(hz: f32) -> String {
    if !hz.is_finite() || hz < 1. {
        return String::new();
    }
    let n = 69. + 12. * (hz / 440.).log2();
    let semitone = n.round() as i32;
    let name = [
        "C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B",
    ][semitone.rem_euclid(12) as usize];
    format!(
        "{name}{} {:+.0}¢",
        semitone.div_euclid(12) - 1,
        (n - n.round()) * 100.
    )
}

pub fn db(value: f32) -> String {
    if value <= -159.99 {
        "−∞".into()
    } else {
        format!("{value:.1}")
    }
}

pub fn optional(value: Option<f32>) -> String {
    value.map_or("—".into(), |x| format!("{x:.1}"))
}
