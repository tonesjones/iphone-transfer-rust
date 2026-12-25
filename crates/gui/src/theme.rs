//! Colors, fonts, and drawn icons.

use eframe::egui::{self, Color32, FontFamily, FontId, Painter, Pos2, Rect, Stroke, Theme};

/// Band colors. White text is readable on all of them.
pub const BLUE: Color32 = Color32::from_rgb(23, 71, 158);
pub const BLUE_FILL: Color32 = Color32::from_rgb(43, 102, 204);
pub const GREEN: Color32 = Color32::from_rgb(12, 107, 69);
pub const RED: Color32 = Color32::from_rgb(168, 40, 30);
pub const BROWN: Color32 = Color32::from_rgb(133, 77, 0);
/// Text on the band's white button.
pub const INK: Color32 = Color32::from_rgb(27, 27, 27);

/// Colors below the band, for the Windows light and dark modes.
pub struct Palette {
    pub body: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub line: Color32,
    pub hover: Color32,
    pub accent: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub bad: Color32,
}

const LIGHT: Palette = Palette {
    body: Color32::WHITE,
    text: INK,
    muted: Color32::from_rgb(91, 91, 91),
    line: Color32::from_rgb(220, 220, 220),
    hover: Color32::from_rgb(242, 244, 248),
    accent: BLUE,
    ok: GREEN,
    warn: BROWN,
    bad: RED,
};

const DARK: Palette = Palette {
    body: Color32::from_rgb(23, 25, 29),
    text: Color32::from_rgb(244, 244, 244),
    muted: Color32::from_rgb(180, 184, 191),
    line: Color32::from_rgb(54, 58, 65),
    hover: Color32::from_rgb(35, 38, 44),
    accent: Color32::from_rgb(143, 183, 255),
    ok: Color32::from_rgb(111, 211, 164),
    warn: Color32::from_rgb(246, 189, 82),
    bad: Color32::from_rgb(255, 157, 146),
};

fn palette_of(theme: Theme) -> &'static Palette {
    match theme {
        Theme::Light => &LIGHT,
        Theme::Dark => &DARK,
    }
}

pub fn palette(ctx: &egui::Context) -> &'static Palette {
    palette_of(ctx.theme())
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn light(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("light".into()))
}

/// Read Segoe UI from Windows. Each missing file falls back to egui's bundled fonts.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let windows = std::path::PathBuf::from(
        std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()),
    );
    let mut load = |name: &str, file: &str| {
        let bytes = std::fs::read(windows.join("Fonts").join(file)).ok()?;
        fonts
            .font_data
            .insert(name.into(), egui::FontData::from_owned(bytes).into());
        Some(name.to_string())
    };
    let regular = load("Segoe UI", "segoeui.ttf");
    let weights = [
        ("light", load("Segoe UI Light", "segoeuil.ttf")),
        ("semibold", load("Segoe UI Semibold", "seguisb.ttf")),
        ("bold", load("Segoe UI Bold", "segoeuib.ttf")),
    ];
    let base = fonts.families.entry(FontFamily::Proportional).or_default();
    if let Some(regular) = regular {
        base.insert(0, regular);
    }
    let base = base.clone();
    for (family, font) in weights {
        let mut list = base.clone();
        list.splice(0..0, font);
        fonts.families.insert(FontFamily::Name(family.into()), list);
    }
    ctx.set_fonts(fonts);
}

pub fn install(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.set_theme(egui::ThemePreference::System);
    for theme in [Theme::Light, Theme::Dark] {
        let colors = palette_of(theme);
        ctx.style_mut_of(theme, |style| {
            let visuals = &mut style.visuals;
            visuals.panel_fill = colors.body;
            visuals.window_fill = colors.body;
            visuals.override_text_color = Some(colors.text);
            visuals.hyperlink_color = colors.accent;
            visuals.selection.bg_fill = colors.accent.gamma_multiply(0.4);
            visuals.selection.stroke = Stroke::new(2.0, colors.accent);
            visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, colors.line);
            for (widget, fill) in [
                (&mut visuals.widgets.inactive, colors.body),
                (&mut visuals.widgets.hovered, colors.hover),
                (&mut visuals.widgets.active, colors.hover),
            ] {
                widget.weak_bg_fill = fill;
                widget.bg_stroke = Stroke::new(1.0, colors.muted);
                widget.corner_radius = 7.into();
                widget.expansion = 0.0;
            }
            style.spacing.item_spacing = egui::vec2(10.0, 5.0);
            style.spacing.button_padding = egui::vec2(14.0, 7.0);
            style.spacing.scroll.floating = true;
            for (text_style, size) in [
                (egui::TextStyle::Body, 14.0),
                (egui::TextStyle::Button, 14.0),
                (egui::TextStyle::Small, 12.5),
                (egui::TextStyle::Monospace, 12.5),
            ] {
                let family = if text_style == egui::TextStyle::Monospace {
                    FontFamily::Monospace
                } else {
                    FontFamily::Proportional
                };
                style
                    .text_styles
                    .insert(text_style, FontId::new(size, family));
            }
        });
    }
}

#[derive(Clone, Copy)]
pub enum Icon {
    Cloud,
    CloudUpload,
    Computer,
    Folder,
    Phone,
    Download,
    Check,
    Warning,
    Arrow,
}

/// Draw a line icon, designed on a 24-unit grid, into a square `rect`.
pub fn icon(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let unit = rect.width() / 24.0;
    let stroke = Stroke::new((1.7 * unit).max(1.3), color);
    let at = |&(x, y): &(f32, f32)| rect.min + egui::vec2(x, y) * unit;
    let line = |points: &[(f32, f32)]| {
        painter.line(points.iter().map(at).collect(), stroke);
    };
    let outline = |points: &[(f32, f32)]| {
        painter.add(egui::Shape::closed_line(
            points.iter().map(at).collect(),
            stroke,
        ));
    };
    let frame = |left: f32, top: f32, right: f32, bottom: f32| {
        painter.rect_stroke(
            Rect::from_min_max(at(&(left, top)), at(&(right, bottom))),
            2.0 * unit,
            stroke,
            egui::StrokeKind::Middle,
        );
    };
    match icon {
        Icon::Cloud => outline(&cloud(0.0)),
        Icon::CloudUpload => {
            line(&cloud(-1.0));
            line(&[(12.0, 21.0), (12.0, 12.4)]);
            line(&[(8.8, 15.4), (12.0, 12.2), (15.2, 15.4)]);
        }
        Icon::Computer => {
            frame(3.0, 4.5, 21.0, 16.5);
            line(&[(12.0, 16.5), (12.0, 20.0)]);
            line(&[(8.5, 20.0), (15.5, 20.0)]);
        }
        Icon::Folder => outline(&[
            (3.0, 19.0),
            (3.0, 5.5),
            (9.0, 5.5),
            (11.2, 8.0),
            (21.0, 8.0),
            (21.0, 19.0),
        ]),
        Icon::Phone => {
            frame(7.0, 2.8, 17.0, 21.2);
            line(&[(10.6, 18.3), (13.4, 18.3)]);
        }
        Icon::Download => {
            line(&[(12.0, 4.0), (12.0, 15.6)]);
            line(&[(7.2, 11.0), (12.0, 15.8), (16.8, 11.0)]);
            line(&[(5.0, 20.0), (19.0, 20.0)]);
        }
        Icon::Check => line(&[(5.0, 12.8), (9.6, 17.4), (19.4, 7.0)]),
        Icon::Warning => {
            outline(&[(12.0, 4.0), (21.2, 20.0), (2.8, 20.0)]);
            line(&[(12.0, 10.0), (12.0, 14.6)]);
            painter.circle_filled(at(&(12.0, 17.2)), 1.1 * unit, color);
        }
        Icon::Arrow => {
            line(&[(4.0, 12.0), (19.5, 12.0)]);
            line(&[(13.5, 6.0), (19.5, 12.0), (13.5, 18.0)]);
        }
    }
}

/// A cloud's edge from its bottom left to its bottom right, moved down by `shift`.
fn cloud(shift: f32) -> Vec<(f32, f32)> {
    // Center, radius, and start and end angles in degrees, clockwise from the right.
    [
        ((7.0, 14.0), 4.5, 90.0, 262.0),
        ((12.0, 11.7), 6.0, 201.0, 349.0),
        ((17.1, 14.5), 4.0, 282.0, 444.0),
    ]
    .into_iter()
    .flat_map(|((x, y), radius, from, to)| {
        (0..=12).map(move |step| {
            let angle = f32::to_radians(from + (to - from) * step as f32 / 12.0);
            (x + radius * angle.cos(), y + radius * angle.sin() + shift)
        })
    })
    .collect()
}

/// The band's large round mark.
#[derive(Clone, Copy)]
pub enum Mark {
    Clock,
    Check,
    Alert,
}

pub fn mark(painter: &Painter, center: Pos2, radius: f32, mark: Mark, band: Color32) {
    let at = |x: f32, y: f32| center + egui::vec2(x, y) * radius;
    match mark {
        Mark::Clock => {
            let stroke = Stroke::new(radius * 0.1, Color32::WHITE);
            painter.circle_stroke(center, radius * 0.94, stroke);
            let hands = vec![at(0.0, -0.5), at(0.0, 0.0), at(0.34, 0.24)];
            painter.line(hands, stroke);
        }
        Mark::Check => {
            painter.circle_filled(center, radius, Color32::WHITE);
            let points = vec![at(-0.42, 0.04), at(-0.12, 0.34), at(0.45, -0.3)];
            painter.line(points, Stroke::new(radius * 0.17, band));
        }
        Mark::Alert => {
            painter.circle_filled(center, radius, Color32::WHITE);
            let bar =
                Rect::from_center_size(at(0.0, -0.16), egui::vec2(radius * 0.19, radius * 0.72));
            painter.rect_filled(bar, radius * 0.095, band);
            painter.circle_filled(at(0.0, 0.46), radius * 0.115, band);
        }
    }
}
