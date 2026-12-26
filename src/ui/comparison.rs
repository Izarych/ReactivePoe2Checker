use super::{
    filters::{self, Section},
    offer_details, table_text,
};
use crate::{
    item::{Item, Stat},
    listings::{self, Price, Results},
    theme::{CurrencyIcons, MUTED, Palette, TEXT, amount, bold, hint},
};
use eframe::egui::{self, Align, Color32, Layout, Rect, Sense, Ui, vec2};

const PAGE: usize = 4;
const HIGHER: Color32 = Color32::from_rgb(124, 228, 177);
const LOWER: Color32 = Color32::from_rgb(255, 164, 129);

#[derive(Default)]
pub(super) struct Comparison {
    selected: usize,
}

pub(super) enum Action {
    None,
    Back,
    Trade,
}

fn cells(rect: Rect, count: usize) -> (Rect, Rect, impl Iterator<Item = Rect>) {
    let width = ((rect.width() - 196.) / count as f32).clamp(54., 88.);
    let left = rect.right() - width * count as f32;
    let mine = rect.with_min_x(left - 58.).with_max_x(left);
    let columns = (0..count).map(move |i| {
        let x = left + width * i as f32;
        rect.with_min_x(x).with_max_x(x + width)
    });
    (rect.with_max_x(mine.left()), mine, columns)
}

fn label(stat: &Stat) -> &str {
    if stat.is_skill() {
        return stat
            .label
            .strip_prefix("Grants Skill: Level ")
            .and_then(|s| s.split_once(' '))
            .map_or(&stat.label, |(_, name)| name);
    }
    if Section::of(stat) == Section::Base {
        return filters::base_name(stat);
    }
    let text = stat
        .label
        .trim_start_matches(|c: char| c.is_ascii_digit() || "+-%., ".contains(c));
    let text = text.strip_prefix("to ").unwrap_or(text);
    let text = text.strip_suffix(" (implicit)").unwrap_or(text);
    match text {
        "increased Mana Regeneration Rate" => "Mana Regeneration",
        "increased Light Radius" => "Light Radius",
        "increased Rarity of Items found" => "Item Rarity",
        "total Elemental Resistance" => "Σ Elemental Res.",
        "total to Attributes" => "Σ Attributes",
        _ => text,
    }
}

fn stat_row(
    ui: &mut Ui,
    p: Palette,
    stat: &Stat,
    mine: f64,
    active: bool,
    prices: &[Price],
    selected: usize,
) {
    let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), 25.), Sense::hover());
    let (name, own, columns) = cells(row, prices.len());
    let suffix = if stat.label.contains('%') { "%" } else { "" };
    let value = |v| format!("{}{suffix}", amount(v));
    let tint = if active { p.accent } else { TEXT };
    if response.hovered() {
        ui.painter().rect_filled(row, 2., p.card);
    }
    if active {
        ui.painter()
            .vline(row.left() + 1., row.y_range(), (2., p.accent));
    }
    ui.painter().rect_filled(own, 0., p.card);
    table_text(
        ui,
        name.shrink2(vec2(6., 0.)),
        label(stat),
        Align::Min,
        tint,
    );
    table_text(ui, own, &value(mine), Align::Center, tint);
    response.on_hover_ui(|ui| {
        ui.label(&stat.label);
        if stat.exact_source
            && let Some(source) = stat.source()
        {
            ui.label(hint(format!("Только {}", source.name())));
        }
        if crate::item::values(&stat.label).len() == 2 {
            ui.label(hint("В таблице показано среднее двух значений."));
        }
    });
    for (i, (rect, price)) in columns.zip(prices).enumerate() {
        if i == selected {
            ui.painter().rect_filled(rect, 0., p.active);
        }
        if let Some(v) = price.value(stat) {
            let color = if v > mine + 0.0001 {
                HIGHER
            } else if v < mine - 0.0001 {
                LOWER
            } else {
                TEXT
            };
            table_text(ui, rect, &value(v), Align::Center, color);
        } else {
            table_text(ui, rect, "—", Align::Center, MUTED);
        }
    }
    ui.painter().hline(
        row.x_range(),
        row.bottom(),
        (1., p.edge.gamma_multiply(0.65)),
    );
}

impl Comparison {
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        p: Palette,
        item: &Item,
        rows: &Results,
        icons: &CurrencyIcons,
    ) -> Action {
        let mut action = Action::None;
        let count = rows.prices.len();
        if count == 0 {
            return Action::Back;
        }
        self.selected = self.selected.min(count - 1);
        let mut start = self.selected / PAGE * PAGE;
        ui.horizontal(|ui| {
            if ui.button("← К фильтрам").clicked() {
                action = Action::Back;
            }
            ui.add(
                egui::Label::new(bold(item.heading(), 18., filters::color(&item.rarity)))
                    .truncate(),
            )
            .on_hover_text(&item.original);
        });
        ui.horizontal(|ui| {
            ui.label(bold("Сравнение", 16., TEXT));
            ui.label(hint(format!(
                "{}–{} из {count}",
                start + 1,
                (start + PAGE).min(count)
            )));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(start + PAGE < count, egui::Button::new("→"))
                    .clicked()
                {
                    start += PAGE;
                    self.selected = start;
                }
                if ui.add_enabled(start > 0, egui::Button::new("←")).clicked() {
                    start -= PAGE;
                    self.selected = start;
                }
                ui.label(hint("Объявления"));
            });
        });
        let prices = &rows.prices[start..(start + PAGE).min(count)];
        let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.), Sense::hover());
        ui.painter().rect_filled(header, 5., p.edge);
        let (name, own, columns) = cells(header, prices.len());
        table_text(ui, name.shrink2(vec2(6., 0.)), "Предмет", Align::Min, TEXT);
        table_text(ui, own, "Мой", Align::Center, p.accent);
        for (i, (rect, price)) in columns.zip(prices).enumerate() {
            let selected = self.selected == start + i;
            if selected || ui.rect_contains_pointer(rect) {
                ui.painter()
                    .rect_filled(rect, 4., if selected { p.accent } else { p.active });
            }
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(rect.shrink2(vec2(3., 0.)))
                    .layout(Layout::left_to_right(Align::Center)),
                |ui| {
                    ui.shrink_clip_rect(rect);
                    ui.style_mut().interaction.selectable_labels = false;
                    ui.spacing_mut().item_spacing.x = 3.;
                    icons.price(ui, price, if selected { Color32::BLACK } else { TEXT });
                },
            );
            if ui
                .interact(rect, ui.id().with(("offer", i)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_ui(|ui| {
                    ui.label(format!(
                        "{} {} · {}",
                        price.amount,
                        price.currency,
                        price.account.as_deref().unwrap_or("—")
                    ));
                    offer_details(ui, price);
                })
                .clicked()
            {
                self.selected = start + i;
            }
        }
        let now = chrono::Utc::now();
        egui::ScrollArea::vertical()
            .id_salt(("comparison", &rows.id))
            .max_height((ui.available_height() - 103.).max(60.))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.;
                for section in [
                    Section::Base,
                    Section::Implicit,
                    Section::Rune,
                    Section::Mods,
                    Section::Totals,
                ] {
                    let mut first = true;
                    for (index, stat) in item
                        .details
                        .iter()
                        .chain(&item.stats)
                        .enumerate()
                        .filter(|(_, s)| Section::of(s) == section)
                    {
                        let Some(mut v) = stat.value else { continue };
                        let mut active = stat.selected;
                        if section == Section::Mods && index >= item.details.len() {
                            // Unlocked special and regular rolls share one Trade value.
                            let i = index - item.details.len();
                            let same =
                                |s: &&Stat| s.trade_id() == stat.trade_id() && s.value.is_some();
                            if item.stats[..i].iter().any(|s| same(&s)) {
                                continue;
                            }
                            for part in item.stats[i + 1..].iter().filter(same) {
                                v += part.value.unwrap();
                                active |= part.selected;
                            }
                        }
                        if first {
                            ui.add_space(4.);
                            ui.label(bold(section.title(), 13., MUTED));
                            first = false;
                        }
                        stat_row(ui, p, stat, v, active, prices, self.selected - start);
                    }
                }
                let (time, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 25.), Sense::hover());
                let (name, _, columns) = cells(time, prices.len());
                table_text(
                    ui,
                    name.shrink2(vec2(6., 0.)),
                    "Выставлено",
                    Align::Min,
                    MUTED,
                );
                for (rect, price) in columns.zip(prices) {
                    if let Some(indexed) = price.indexed {
                        let (age, delay) = listings::age(indexed, now);
                        ui.ctx().request_repaint_after(delay);
                        let age = age.trim_end_matches(" назад");
                        let short = if age == "Только что" {
                            "сейчас".into()
                        } else {
                            age.split_whitespace().take(2).collect::<Vec<_>>().join(" ")
                        };
                        table_text(ui, rect, &short, Align::Center, MUTED);
                    }
                }
            });
        ui.horizontal(|ui| {
            ui.colored_label(HIGHER, "Выше");
            ui.colored_label(LOWER, "Ниже");
            ui.label(hint("— нет данных · нажмите цену для выбора"));
        });
        let price = &rows.prices[self.selected];
        egui::Frame::new()
            .fill(p.active)
            .corner_radius(6)
            .inner_margin(7)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    icons.price(ui, price, p.accent);
                    let width = ui.available_width() - 118.;
                    ui.allocate_ui_with_layout(
                        vec2(width, 40.),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(width);
                            ui.spacing_mut().item_spacing.y = 0.;
                            let seller = price.account.as_deref().unwrap_or("—");
                            let r = ui
                                .add(
                                    egui::Label::new(bold(seller, 14., TEXT))
                                        .truncate()
                                        .sense(Sense::click()),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_ui(|ui| {
                                    ui.label(seller);
                                    ui.label(hint("Нажмите, чтобы скопировать аккаунт"));
                                    offer_details(ui, price);
                                });
                            if r.clicked()
                                && let Some(name) = &price.account
                            {
                                ui.ctx().copy_text(name.clone());
                            }
                            ui.add(egui::Label::new(hint(&price.details.base)).truncate());
                        },
                    );
                    if ui.button("PoE Trade ↗").clicked() {
                        action = Action::Trade;
                    }
                });
            });
        action
    }
}
