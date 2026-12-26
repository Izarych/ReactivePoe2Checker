use crate::config::{Currency, Theme, TradeMode};
use crate::listings::Price;
use eframe::egui::{self, Color32 as Color, FontFamily, RichText, Stroke, Ui};

pub const TEXT: Color = Color::from_rgb(240, 240, 244);
pub const MUTED: Color = Color::from_rgb(160, 165, 182);
pub const GOLD: Color = Color::from_rgb(246, 202, 125);

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color,
    pub card: Color,
    pub edge: Color,
    pub active: Color,
    pub accent: Color,
}

impl Theme {
    pub fn palette(self) -> Palette {
        let rgb = Color::from_rgb;
        match self {
            Self::Obsidian => Palette {
                bg: rgb(17, 18, 22),
                card: rgb(29, 30, 36),
                edge: rgb(52, 53, 61),
                active: rgb(53, 44, 32),
                accent: GOLD,
            },
            Self::Jade => Palette {
                bg: rgb(12, 21, 26),
                card: rgb(20, 33, 40),
                edge: rgb(40, 62, 70),
                active: rgb(20, 57, 57),
                accent: rgb(84, 226, 194),
            },
            Self::Amethyst => Palette {
                bg: rgb(20, 17, 30),
                card: rgb(33, 29, 46),
                edge: rgb(61, 52, 78),
                active: rgb(61, 46, 89),
                accent: rgb(197, 165, 255),
            },
        }
    }

    pub fn apply(self, ctx: &egui::Context) {
        let p = self.palette();
        let mut v = egui::Visuals::dark();
        v.override_text_color = Some(TEXT);
        v.panel_fill = p.bg;
        v.window_fill = p.card;
        v.extreme_bg_color = p.bg;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1_f32, p.edge);
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.active,
            &mut v.widgets.hovered,
            &mut v.widgets.open,
        ] {
            w.corner_radius = 6.into();
            w.bg_stroke = Stroke::new(1_f32, p.edge);
            w.fg_stroke = Stroke::new(1_f32, TEXT);
            w.bg_fill = p.card;
            w.weak_bg_fill = p.card;
        }
        v.widgets.hovered.weak_bg_fill = p.edge;
        v.widgets.hovered.bg_stroke.color = p.accent;
        v.widgets.active.weak_bg_fill = p.active;
        v.selection.bg_fill = p.active;
        v.selection.stroke.color = p.accent;
        v.hyperlink_color = p.accent;
        ctx.set_visuals(v);
    }
}

pub fn fonts(ctx: &egui::Context) {
    let mut defs = egui::FontDefinitions::default();
    let dir = std::path::PathBuf::from(
        std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()),
    )
    .join("Fonts");
    let mut bold = defs.families[&FontFamily::Proportional].clone();
    for (name, family) in [
        (
            "segoeui.ttf",
            defs.families.get_mut(&FontFamily::Proportional).unwrap(),
        ),
        ("seguisb.ttf", &mut bold),
    ] {
        if let Ok(bytes) = std::fs::read(dir.join(name)) {
            defs.font_data
                .insert(name.into(), egui::FontData::from_owned(bytes).into());
            family.insert(0, name.into());
        }
    }
    defs.families
        .insert(FontFamily::Name("semibold".into()), bold);
    ctx.set_fonts(defs);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8., 7.);
        s.spacing.button_padding = egui::vec2(10., 6.);
        s.spacing.interact_size.y = 25.;
        s.spacing.combo_height = 360.;
        s.text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(14.));
        s.text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(14.));
    });
}

pub fn bold(text: impl Into<String>, size: f32, color: Color) -> RichText {
    RichText::new(text)
        .family(FontFamily::Name("semibold".into()))
        .size(size)
        .color(color)
}

pub fn hint(text: impl Into<String>) -> RichText {
    RichText::new(text).size(12.).color(MUTED)
}

pub fn card(p: Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1_f32, p.edge))
        .inner_margin(12)
        .corner_radius(10)
}

pub fn button(ui: &mut Ui, p: Palette, label: &str, width: f32) -> bool {
    ui.add_sized(
        [width, 35.],
        egui::Button::new(bold(label, 15., p.bg))
            .fill(p.accent)
            .corner_radius(7),
    )
    .clicked()
}

pub fn currency(ui: &mut Ui, choice: &mut Currency, width: f32, want: Option<&str>) -> bool {
    let old = want.map_or(*choice, |id| crate::trade::payment(id, *choice));
    let mut selected = old;
    egui::ComboBox::from_id_salt("price-currency")
        .width(width)
        .truncate()
        .selected_text(selected.trade().1)
        .show_ui(ui, |ui| {
            for option in Currency::ALL {
                if want.is_none_or(|id| crate::trade::payment(id, option) == option) {
                    ui.selectable_value(&mut selected, option, option.trade().1);
                }
            }
        });
    if selected != old {
        *choice = selected;
    }
    selected != old
}

pub fn trade_mode(ui: &mut Ui, choice: &mut TradeMode, width: f32) -> bool {
    let old = *choice;
    egui::ComboBox::from_id_salt("trade-mode")
        .width(width)
        .truncate()
        .selected_text(choice.label())
        .show_ui(ui, |ui| {
            for mode in TradeMode::ALL {
                ui.selectable_value(choice, mode, mode.label());
            }
        });
    old != *choice
}

pub fn amount(value: f64) -> String {
    let digits = if value > 0. && value < 0.1 { 6 } else { 2 };
    format!("{value:.digits$}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .into()
}

/// One horizontal strip of square icons, in the same order as the Trade IDs.
pub struct CurrencyIcons {
    texture: egui::TextureHandle,
    labels: Vec<(&'static str, &'static str)>,
}

impl CurrencyIcons {
    pub fn new(ctx: &egui::Context) -> Self {
        let labels: Vec<(&str, &str)> =
            serde_json::from_str(include_str!("../assets/currencies.json")).unwrap();
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [40 * labels.len(), 40],
            include_bytes!("../assets/currencies.rgba"),
        );
        Self {
            texture: ctx.load_texture("currencies", image, egui::TextureOptions::LINEAR),
            labels,
        }
    }

    pub fn price(&self, ui: &mut Ui, price: &Price, color: Color) {
        const SIZE: f32 = 17.;
        let text = if price.stock.is_some() {
            amount(price.amount)
        } else {
            price.amount.to_string()
        };
        let value = bold(text, 16., color);
        let currency = price.currency.as_str();
        let index = self.labels.binary_search_by_key(&currency, |&(id, _)| id);
        if let Ok(index) = index {
            let width = 1. / self.labels.len() as f32;
            let uv = egui::Rect::from_min_size(
                egui::pos2(index as f32 * width, 0.),
                egui::vec2(width, 1.),
            );
            let (cell, response) =
                ui.allocate_exact_size(egui::Vec2::splat(SIZE), egui::Sense::hover());
            // Centre the artwork on the digits, slightly below the font's line centre.
            let rect = cell.translate(egui::vec2(0., 1.5));
            ui.painter()
                .image(self.texture.id(), rect, uv, Color::WHITE);
            response
                .union(ui.add(egui::Label::new(value).truncate()))
                .on_hover_ui(|ui| {
                    ui.label(format!("{} {}", price.amount, self.labels[index].1));
                    if price.stock.is_some()
                        && let Some((lot, _)) = price.description.first()
                    {
                        ui.label(lot);
                    }
                    if currency != "exalted"
                        && let Some(total) = price.exalted
                    {
                        ui.label(format!("≈ {total:.2} Exalted Orb"));
                    }
                });
        } else {
            // Trade can introduce new currencies between releases.
            ui.add(
                egui::Label::new(bold(format!("{} {currency}", price.amount), 14., color))
                    .truncate(),
            )
            .on_hover_text(format!("{} {currency}", price.amount));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_cover_all_individual_trade_currencies() {
        let icons = CurrencyIcons::new(&egui::Context::default());
        assert!(icons.labels.windows(2).all(|pair| pair[0].0 < pair[1].0));
        for currency in Currency::ALL {
            if !matches!(currency, Currency::Equivalent | Currency::ExaltedDivine) {
                assert!(icons.labels.contains(&currency.trade()));
            }
        }
    }
}
