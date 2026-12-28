//! The HLRN look, shared with hlrn_autostart and hlrn_bluetooth.
use eframe::egui::{self, Color32, RichText};

// HLRN brandbook: black, blood red, concrete, dirty white. RED and DIM are lighter than the
// originals (#721919, #77716F) wherever they colour text, to stay readable.
pub const BLACK: Color32 = Color32::from_rgb(9, 9, 9);
pub const BLOOD: Color32 = Color32::from_rgb(114, 25, 25);
pub const RED: Color32 = Color32::from_rgb(214, 62, 58);
pub const TEXT: Color32 = Color32::from_rgb(208, 199, 189);
pub const DIM: Color32 = Color32::from_rgb(152, 145, 141);

/// Concrete at the given strength: the layers of the see-through design.
pub fn veil(alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(208, 199, 189, alpha)
}

pub fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(egui::FontId::new(size, egui::FontFamily::Name("bold".into()))).color(TEXT)
}

pub fn mono(text: &str, size: f32, color: Color32) -> RichText {
    RichText::new(text).font(egui::FontId::new(size, egui::FontFamily::Name("mono-bold".into()))).color(color)
}

pub const ICON: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icon.rgba"));

pub fn icon() -> egui::IconData {
    egui::IconData { rgba: ICON.to_vec(), width: 64, height: 64 }
}

/// Worn-paper texture: specks and cracks, drawn once from a fixed seed.
pub fn grunge() -> egui::ColorImage {
    const N: usize = 512;
    let mut seed = 0x4853_4C52u32;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed >> 8) as f32 / (1 << 24) as f32
    };
    let mut a = vec![0u8; N * N];
    for _ in 0..9000 {
        let i = (rnd() * (N * N) as f32) as usize % (N * N);
        a[i] = (8.0 + rnd() * 34.0) as u8;
    }
    for _ in 0..7 {
        let (mut x, mut y, mut dir) = (rnd() * N as f32, rnd() * N as f32, rnd() * 6.28);
        for _ in 0..(150.0 + rnd() * 260.0) as usize {
            dir += (rnd() - 0.5) * 0.9;
            x = (x + dir.cos()).rem_euclid(N as f32);
            y = (y + dir.sin()).rem_euclid(N as f32);
            if rnd() > 0.25 {
                a[(y as usize % N) * N + x as usize % N] = (12.0 + rnd() * 30.0) as u8;
            }
        }
    }
    egui::ColorImage::new([N, N], a.into_iter().map(veil).collect())
}

pub struct Art {
    pub logo: egui::TextureHandle,
    pub grunge: egui::TextureHandle,
}

impl Art {
    pub fn new(ctx: &egui::Context) -> Self {
        let logo = egui::ColorImage::from_rgba_unmultiplied([64, 64], ICON);
        let tile = egui::TextureOptions { wrap_mode: egui::TextureWrapMode::Repeat, ..egui::TextureOptions::LINEAR };
        Self { logo: ctx.load_texture("logo", logo, egui::TextureOptions::LINEAR), grunge: ctx.load_texture("grunge", grunge(), tile) }
    }
}

pub fn setup_style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    let mut fonts = egui::FontDefinitions::default();
    let fallback = fonts.families[&egui::FontFamily::Proportional].clone();
    let dir = std::env::var("SystemRoot").unwrap_or_default();
    let mut load = |file: &str, key: &str| -> Vec<String> {
        let mut family = fallback.clone();
        if let Ok(bytes) = std::fs::read(format!(r"{dir}\Fonts\{file}")) {
            let mut data = egui::FontData::from_owned(bytes);
            if key == "bahnschrift" {
                data.tweak.y_offset_factor = 0.08; // its letters sit too high
            }
            fonts.font_data.insert(key.into(), data.into());
            family.insert(0, key.into());
        }
        family
    };
    // Bahnschrift is the industrial face closest to the brandbook; it ships with Windows 10 and 11.
    let regular = load("bahnschrift.ttf", "bahnschrift");
    let semibold = regular.clone();
    let mono = load("consolab.ttf", "consolas-bold");
    fonts.families.insert(egui::FontFamily::Proportional, regular);
    fonts.families.insert(egui::FontFamily::Name("bold".into()), semibold);
    fonts.families.insert(egui::FontFamily::Name("mono-bold".into()), mono);
    ctx.set_fonts(fonts);
    ctx.all_styles_mut(|s| {
        for (kind, size) in [(egui::TextStyle::Body, 14.5), (egui::TextStyle::Button, 14.0), (egui::TextStyle::Small, 12.0), (egui::TextStyle::Heading, 24.0)] {
            s.text_styles.insert(kind, egui::FontId::proportional(size));
        }
        s.spacing.item_spacing = egui::vec2(8.0, 7.0);
        s.spacing.button_padding = egui::vec2(13.0, 6.0);
        s.spacing.scroll = egui::style::ScrollStyle::floating();
        s.interaction.selectable_labels = false;
        let v = &mut s.visuals;
        v.panel_fill = Color32::TRANSPARENT;
        v.window_fill = Color32::from_rgb(18, 16, 16);
        v.window_stroke = egui::Stroke::new(1.0, BLOOD);
        v.window_corner_radius = egui::CornerRadius::same(2);
        v.extreme_bg_color = Color32::from_black_alpha(90);
        v.selection.bg_fill = BLOOD;
        v.selection.stroke = egui::Stroke::new(1.0, Color32::from_rgb(240, 232, 224));
        v.weak_text_color = Some(DIM);
        let w = &mut v.widgets;
        for (style, fill, text) in [(&mut w.noninteractive, 0, TEXT), (&mut w.inactive, 18, TEXT), (&mut w.hovered, 38, Color32::WHITE), (&mut w.active, 56, Color32::WHITE), (&mut w.open, 38, Color32::WHITE)] {
            style.corner_radius = egui::CornerRadius::same(2);
            style.bg_fill = veil(fill);
            style.weak_bg_fill = veil(fill);
            style.bg_stroke = egui::Stroke::NONE;
            style.fg_stroke = egui::Stroke::new(1.2, text);
            style.expansion = 0.0;
        }
        w.noninteractive.bg_stroke = egui::Stroke::new(1.0, veil(22));
    });
}

pub fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new().fill(veil(10)).stroke(egui::Stroke::new(1.0, veil(26))).corner_radius(2).inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        add(ui);
    });
}

pub fn close_button(ui: &mut egui::Ui) -> bool {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(34.0, 28.0), egui::Sense::click());
    let p = ui.painter();
    if r.hovered() {
        p.rect_filled(rect, 2.0, Color32::from_rgb(160, 32, 32));
    }
    let (c, line, d) = (rect.center(), egui::Stroke::new(1.3, TEXT), 4.5);
    p.line_segment([c - egui::vec2(d, d), c + egui::vec2(d, d)], line);
    p.line_segment([c + egui::vec2(-d, d), c + egui::vec2(d, -d)], line);
    r.clicked()
}
