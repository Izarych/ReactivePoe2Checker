use crate::{
    item::{ILVL, Item, QUALITY, Stat, TOTAL_RES},
    theme::{GOLD, MUTED, Palette, TEXT, bold, hint},
    trade::Filters,
};
use eframe::egui::{self, Color32, RichText, Ui, vec2};

pub(super) fn color(rarity: &str) -> Color32 {
    match rarity {
        "Unique" => Color32::from_rgb(242, 154, 87),
        "Rare" => GOLD,
        "Magic" => Color32::from_rgb(164, 176, 255),
        _ => TEXT,
    }
}

fn chip(ui: &mut Ui, p: Palette, label: &str, width: f32, active: bool) -> egui::Response {
    let (fill, text, edge) = if active {
        (p.active, p.accent, p.accent.gamma_multiply(0.65))
    } else {
        (p.bg, TEXT, p.edge)
    };
    ui.add_sized(
        [width, 25.],
        egui::Button::new(bold(label, 13., text))
            .truncate()
            .fill(fill)
            .stroke(egui::Stroke::new(1_f32, edge)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn step(stat: &mut Stat, delta: f64) {
    let floor = if stat.id == QUALITY { 0. } else { 1. };
    let value = (stat.min.or(stat.value).unwrap_or(floor) + delta).clamp(floor, 100.);
    stat.min = Some(value);
    if stat.id == QUALITY && stat.max.unwrap_or_default() == 0. {
        stat.max = (value == 0.).then_some(0.);
    } else if let Some(max) = &mut stat.max {
        *max = max.max(value);
    }
    stat.selected = true;
}

pub(super) fn value_label(stat: &Stat) -> String {
    match (stat.min, stat.max) {
        (Some(0.), Some(0.)) if stat.id == QUALITY && !stat.selected => "0".into(),
        (Some(a), Some(b)) if a == b => format!("={a}"),
        (Some(a), Some(b)) => format!("{a}–{b}"),
        (None, Some(b)) => format!("≤{b}"),
        (Some(a), _) if stat.selected => format!("≥{a}"),
        (Some(a), _) => a.to_string(),
        _ => String::new(),
    }
}

fn stepper(ui: &mut Ui, stat: &mut Stat, p: Palette) -> bool {
    let quality = stat.id == QUALITY;
    let (name, suffix, width, button_width, tip) = if quality {
        ("Кач.", "%", 88., 20., "минимальное качество")
    } else {
        ("iLvl", "", 79., 23., "минимальный iLvl")
    };
    let mut changed = false;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 2.;
        if chip(ui, p, "−", button_width, false)
            .on_hover_text(format!("Уменьшить {tip}"))
            .clicked()
        {
            step(stat, -1.);
            changed = true;
        }
        let label = format!("{name} {}{suffix}", value_label(stat));
        let button = chip(ui, p, &label, width, stat.selected).on_hover_text(format!(
            "{}\nКлик — включить или снять фильтр\nПравая кнопка — выбрать значение или диапазон",
            stat.label
        ));
        if button.clicked() {
            stat.selected = !stat.selected;
            changed = true;
        }
        changed |= range_menu(&button, stat);
        if chip(ui, p, "+", button_width, false)
            .on_hover_text(format!("Увеличить {tip}"))
            .clicked()
        {
            step(stat, 1.);
            changed = true;
        }
    });
    changed
}

pub(super) fn item(ui: &mut Ui, item: &mut Item, filters: &mut Filters, p: Palette) -> bool {
    let mut changed = false;
    let can_choose = matches!(item.rarity.as_str(), "Magic" | "Rare" | "Normal");
    let level = item.details.iter().position(|s| s.id == ILVL);
    ui.spacing_mut().item_spacing = vec2(5., 4.);
    ui.spacing_mut().button_padding = vec2(5., 2.);
    if item.category.is_some() || item.title != item.base || can_choose || level.is_some() {
        ui.horizontal(|ui| {
            let width = ui.available_width()
                - if level.is_some() { 134. } else { 0. }
                - if can_choose { 89. } else { 0. };
            if item.category.is_some() {
                let name = if filters.whole_class {
                    "Весь класс"
                } else {
                    &item.base
                };
                let base = chip(ui, p, name, width, !filters.whole_class);
                let tip = if filters.whole_class {
                    format!("Искать только {}", item.base)
                } else {
                    format!("{}\nНажмите для поиска по всему классу", item.base)
                };
                if base.on_hover_text(tip).clicked() {
                    filters.whole_class = !filters.whole_class;
                    changed = true;
                }
            } else {
                ui.add_sized([width, 25.], egui::Label::new(hint(&item.base)).truncate());
            }
            if can_choose {
                let current = filters.rarity(item);
                let selection = egui::ComboBox::from_id_salt("rarity")
                    .width(84.)
                    .selected_text(bold(current, 14., color(current)))
                    .show_ui(ui, |ui| {
                        for rarity in ["Rare", "Magic", "Normal", "Any"] {
                            let text = RichText::new(rarity).color(color(rarity));
                            if ui.selectable_label(current == rarity, text).clicked()
                                && current != rarity
                            {
                                return Some(rarity);
                            }
                        }
                        None
                    });
                selection.response.on_hover_text(
                    "Редкость на Trade. При выборе Magic или Normal снимаются фильтры модификаторов.",
                );
                if let Some(rarity) = selection.inner.flatten() {
                    filters.set_rarity(item, rarity);
                    changed = true;
                }
            }
            if let Some(i) = level {
                changed |= stepper(ui, &mut item.details[i], p);
            }
        });
    }

    if item.details.iter().any(|s| s.id != ILVL) {
        let mut use_total = false;
        // Keep both defences, level, sockets and resists on one line on hybrid gear.
        let compact = item
            .details
            .iter()
            .filter(|s| !matches!(s.id.as_str(), ILVL | QUALITY))
            .count()
            >= 5;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = 20.;
            ui.spacing_mut().item_spacing.x = if compact { 3. } else { 4. };
            ui.spacing_mut().button_padding.x = if compact { 2. } else { 3. };
            if let Some(quality) = item.details.iter_mut().find(|s| s.id == QUALITY) {
                changed |= stepper(ui, quality, p);
            }
            for stat in &mut item.details {
                let name = match stat.id.as_str() {
                    "equipment_filters.ev" => "Укл.",
                    "equipment_filters.ar" if compact => "Бр.",
                    "equipment_filters.ar" => "Броня",
                    "equipment_filters.es" => "ЭЩ",
                    "equipment_filters.rune_sockets" if compact => "Гн.",
                    "equipment_filters.rune_sockets" => "Гнёзда",
                    "req_filters.lvl" if compact => "Ур.",
                    "req_filters.lvl" => "Треб. ур.",
                    TOTAL_RES => "Σ рез.",
                    _ => continue,
                };
                let suffix = if stat.id == TOTAL_RES { "%" } else { "" };
                let label = format!("{name} {}{suffix}", value_label(stat));
                let text = if stat.selected {
                    p.accent
                } else {
                    Color32::from_rgb(201, 204, 217)
                };
                let button = ui
                    .add(
                        egui::Button::new(bold(label, 12., text))
                            .fill(if stat.selected { p.active } else { p.bg })
                            .stroke(egui::Stroke::new(
                                1_f32,
                                if stat.selected { p.accent } else { p.edge },
                            )),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(format!("{}\nПравая кнопка — задать диапазон", stat.label));
                let mut edited = button.clicked();
                if edited {
                    stat.selected = !stat.selected;
                }
                edited |= range_menu(&button, stat);
                use_total |= edited && stat.id == TOTAL_RES && stat.selected;
                changed |= edited;
            }
        });
        if use_total {
            item.use_total_resistance();
        }
    }
    changed
}

pub(super) fn range_menu(response: &egui::Response, stat: &mut Stat) -> bool {
    if stat.value.is_none() {
        return false;
    }
    let mut changed = false;
    egui::Popup::context_menu(response)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(218.);
            ui.spacing_mut().item_spacing = vec2(5., 6.);
            ui.label(bold(&stat.label, 13., TEXT));
            let quality = stat.id == QUALITY;
            if quality {
                ui.horizontal(|ui| {
                    for (label, min) in [("0%", 0.), ("≥10%", 10.), ("≥20%", 20.), ("≥30%", 30.)]
                    {
                        let max = (min == 0.).then_some(0.);
                        let active = stat.selected && stat.min == Some(min) && stat.max == max;
                        let preset = if active {
                            egui::Button::new(label).selected(true)
                        } else {
                            egui::Button::new(label)
                                .fill(ui.visuals().extreme_bg_color)
                                .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                        };
                        if ui.add_sized([50., 24.], preset).clicked() {
                            stat.min = Some(min);
                            stat.max = max;
                            changed = true;
                        }
                    }
                });
            }
            let (limits, decimals) = match stat.id.as_str() {
                ILVL | "req_filters.lvl" => (1.0..=100.0, 0),
                QUALITY => (0.0..=100.0, 0),
                _ => (-1e8..=1e8, 2),
            };
            for lower in [true, false] {
                let (field, other, label) = if lower {
                    (&mut stat.min, &mut stat.max, "Минимум")
                } else {
                    (&mut stat.max, &mut stat.min, "Максимум")
                };
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [83., 23.],
                        egui::Label::new(RichText::new(label).color(MUTED)),
                    );
                    // Adding the second bound must preserve the first, even after
                    // the user has stepped past the item's original roll.
                    let mut v = field.or(*other).or(stat.value).unwrap_or_default();
                    let set = if field.is_some() {
                        let edit = egui::DragValue::new(&mut v)
                            .range(limits.clone())
                            .max_decimals(decimals)
                            .suffix(if quality { "%" } else { "" })
                            .speed(1.);
                        ui.add_sized([82., 24.], edit).changed()
                    } else {
                        ui.add_sized([82., 24.], egui::Button::new("Задать"))
                            .clicked()
                    };
                    if set {
                        if decimals == 0 {
                            v = v.round();
                        }
                        *field = Some(v);
                        if other.is_some_and(|x| if lower { x < v } else { x > v }) {
                            *other = Some(v);
                        }
                        changed = true;
                    }
                    if field.is_some()
                        && ui
                            .small_button("×")
                            .on_hover_text("Убрать границу")
                            .clicked()
                    {
                        *field = None;
                        changed = true;
                    }
                });
            }
            if changed {
                stat.selected = stat.min.is_some() || stat.max.is_some();
                if !stat.selected {
                    stat.reset_range();
                }
            }
            ui.horizontal(|ui| {
                if ui.button("Сбросить").clicked() {
                    stat.reset_range();
                    stat.selected = false;
                    changed = true;
                    ui.close();
                }
                if ui.button("Готово").clicked() {
                    ui.close();
                }
            });
        });
    changed
}
