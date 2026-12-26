use crate::{
    item::{
        EMPTY_PREFIX, EMPTY_SUFFIX, ILVL, Item, ModSource, Pricing, QUALITY, Stat,
        TOTAL_ATTRIBUTES, TOTAL_RES, total_contribution,
    },
    theme::{GOLD, MUTED, Palette, TEXT, bold, hint},
    trade::Filters,
};
use eframe::egui::{self, Color32, RichText, Ui, vec2};

pub(super) const CORRUPTED: Color32 = Color32::from_rgb(255, 96, 93);
pub(super) const MOD: Color32 = Color32::from_rgb(168, 176, 255);
pub(super) const TOTAL_GAP: f32 = 8.;

pub(super) fn source_color(source: ModSource) -> Color32 {
    match source {
        ModSource::Fractured => Color32::from_gray(185),
        ModSource::Desecrated => Color32::from_rgb(119, 224, 143),
        ModSource::Crafted => Color32::from_rgb(132, 205, 250),
    }
}

pub(super) fn source_lock(ui: &mut Ui, stat: &mut Stat, source: ModSource) -> bool {
    let locked = stat.exact_source;
    let icon = if locked { "🔒" } else { "🔓" };
    let button =
        egui::Button::new(RichText::new(icon).size(14.).color(source_color(source))).frame(locked);
    let response = ui
        .add_sized([20., 20.], button)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if locked {
            format!(
                "Только {}. Нажмите, чтобы искать по значению без ограничения типа.",
                source.name()
            )
        } else {
            format!(
                "Поиск по значению. Нажмите, чтобы требовать именно {}.",
                source.name()
            )
        });
    if response.clicked() {
        stat.exact_source = !locked;
        stat.selected = true;
    }
    response.clicked()
}

pub(super) fn color(rarity: &str) -> Color32 {
    match rarity {
        "Unique" => Color32::from_rgb(242, 154, 87),
        "Rare" => Color32::from_rgb(255, 236, 133),
        "Magic" => MOD,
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
        [width, 20.],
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

pub(super) fn stepper(ui: &mut Ui, stat: &mut Stat, p: Palette) -> bool {
    let quality = stat.id == QUALITY;
    let (name, suffix, width, button_width, tip) = if quality {
        ("Кач.", "%", 88., 20., "минимальное качество")
    } else {
        ("iLvl", "", 88., 20., "минимальный iLvl")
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

pub(super) fn heading(ui: &mut Ui, item: &Item, filters: &Filters) -> bool {
    let title = if filters.whole_class {
        "Весь класс"
    } else {
        item.heading()
    };
    let text = bold(title, 19., color(filters.rarity(item)));
    if item.category.is_none() || item.unique.is_some() {
        ui.add(egui::Label::new(text).truncate())
            .on_hover_text(&item.original);
        return false;
    }
    let response = ui
        .add(
            egui::Label::new(text)
                .truncate()
                .sense(egui::Sense::click()),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_ui(|ui| {
            ui.label(if filters.whole_class {
                format!("Искать только {}", item.base)
            } else {
                "Нажмите для поиска по всему классу".into()
            });
            ui.separator();
            ui.label(&item.original);
        });
    if response.hovered() {
        ui.painter()
            .hline(response.rect.x_range(), response.rect.bottom(), (1., GOLD));
    }
    response.clicked()
}

pub(super) fn item(ui: &mut Ui, item: &mut Item, filters: &mut Filters, p: Palette) -> bool {
    let mut changed = false;
    ui.spacing_mut().item_spacing = vec2(5., 2.);
    ui.spacing_mut().button_padding = vec2(5., 1.);
    ui.spacing_mut().interact_size.y = 22.;
    if item.filter_corruption() {
        ui.horizontal(|ui| {
            if matches!(item.rarity.as_str(), "Magic" | "Rare" | "Normal") {
                ui.label(hint("Редкость"));
                let current = filters.rarity(item);
                let selection = egui::ComboBox::from_id_salt("rarity")
                    .width(95.)
                    .selected_text(bold(current, 14., color(current)))
                    .show_ui(ui, |ui| {
                        for rarity in ["Rare", "Magic", "Normal", "Any"] {
                            let text = RichText::new(rarity).color(color(rarity));
                            if ui.selectable_label(current == rarity, text).clicked() && current != rarity {
                                return Some(rarity);
                            }
                        }
                        None
                    });
                selection.response.on_hover_text("При выборе Magic или Normal снимаются фильтры модификаторов.");
                if let Some(rarity) = selection.inner.flatten() {
                    filters.set_rarity(item, rarity);
                    changed = true;
                }
            } else if item.unique.is_some() {
                ui.add(egui::Label::new(hint(&item.base)).truncate());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let active = !filters.any_corruption;
                let (name, tint) = if item.corrupted { ("Corrupted", CORRUPTED) } else { ("Не осквернено", MOD) };
                let label = bold(name, 13., tint);
                let button = egui::Button::new(if active { label } else { label.strikethrough() })
                    .fill(if active { p.active } else { p.bg })
                    .stroke((1., if active {tint.gamma_multiply(0.65)} else {p.edge}));
                let tip = if !active {
                    "Любое осквернение. Нажмите, чтобы снова искать как у предмета."
                } else if item.corrupted {
                    "Только осквернённые предметы. Нажмите, чтобы снять ограничение."
                } else if item.pricing == Pricing::Craft {
                    "Можно изменить: без осквернения, отражения и освящения. Нажмите, чтобы снять ограничение."
                } else {
                    "Только неосквернённые предметы. Нажмите, чтобы снять ограничение."
                };
                if ui.add_sized([132., 22.], button).on_hover_text(tip).clicked() {
                    filters.any_corruption = active;
                    changed = true;
                }
                if !active { ui.label(hint("Любое")); }
            });
        });
    }
    changed
}

pub(super) fn properties(ui: &mut Ui, item: &mut Item, p: Palette) -> bool {
    let mut changed = false;
    ui.spacing_mut().item_spacing = vec2(4., 2.);
    ui.spacing_mut().button_padding = vec2(3., 0.);
    ui.spacing_mut().interact_size.y = 19.;
    let mut switch = None;
    let badges = item.stats.iter().any(|s| {
        s.rating
            .is_some_and(|r| r.badge != crate::item::Badge::None)
    });
    let mut draw = |ui: &mut Ui, stat: &mut Stat, components: &[Stat]| {
        let edited = ui
            .push_id(egui::Id::new(&stat.id), |ui| {
                super::stat_row(ui, stat, p, badges, components)
            })
            .inner;
        if edited && stat.selected {
            switch = match stat.id.as_str() {
                TOTAL_ATTRIBUTES => Some((TOTAL_ATTRIBUTES, true)),
                TOTAL_RES => Some((TOTAL_RES, true)),
                id => total_contribution(id).map(|(group, _)| (group, false)),
            };
        }
        changed |= edited;
    };
    let after_mods =
        |s: &Stat| s.is_total() || matches!(s.id.as_str(), EMPTY_PREFIX | EMPTY_SUFFIX);
    for stat in item
        .details
        .iter_mut()
        .filter(|s| !after_mods(s))
        .chain(&mut item.stats)
    {
        draw(ui, stat, &[]);
    }
    for stat in item
        .details
        .iter_mut()
        .filter(|s| matches!(s.id.as_str(), EMPTY_PREFIX | EMPTY_SUFFIX))
    {
        draw(ui, stat, &[]);
    }
    let mut totals = item.details.iter_mut().filter(|s| s.is_total()).peekable();
    if totals.peek().is_some() {
        let (gap, _) = ui.allocate_exact_size(
            vec2(
                ui.available_width(),
                TOTAL_GAP - ui.spacing().item_spacing.y,
            ),
            egui::Sense::hover(),
        );
        ui.painter().hline(
            gap.x_range(),
            gap.center().y,
            (1., p.accent.gamma_multiply(0.55)),
        );
        for stat in totals {
            draw(ui, stat, &item.stats);
        }
    }
    if let Some((group, enabled)) = switch {
        item.select_total(group, enabled);
    }
    if !item.unmatched.is_empty() {
        ui.label(hint(format!("Вне фильтров: {}", item.unmatched.len())))
            .on_hover_text(item.unmatched.join("\n"));
    }
    changed
}

pub(super) fn modes(
    ui: &mut Ui,
    item: &mut Item,
    filters: &mut Filters,
    p: Palette,
) -> (bool, bool) {
    if item.exchange_id().is_some() {
        let previous = filters.regular_search;
        ui.horizontal(|ui| {
            let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.;
            for (regular, name, tip) in [
                (
                    false,
                    "Bulk Exchange",
                    "Обмен у продавцов в сети. Цена за одну штуку.",
                ),
                (
                    true,
                    "Item Search",
                    "Обычный поиск предметов с выбором способа покупки.",
                ),
            ] {
                if chip(ui, p, name, width, filters.regular_search == regular)
                    .on_hover_text(tip)
                    .clicked()
                {
                    filters.regular_search = regular;
                }
            }
        });
        let changed = previous != filters.regular_search;
        return (changed, changed);
    }
    let mut run = false;
    let mut reset = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.;
        ui.spacing_mut().button_padding = vec2(6., 2.);
        if item.can_craft() {
            let width = (ui.available_width() - 150.) / 2.;
            for (mode, name, tip) in [
                (
                    Pricing::Craft,
                    "База для крафта",
                    "База, редкость, минимальный iLvl и закреплённые свойства",
                ),
                (
                    Pricing::Quick,
                    "Быстрая цена",
                    "До трёх важных свойств по значению, независимо от типа модификатора",
                ),
            ] {
                if chip(ui, p, name, width, item.pricing == mode)
                    .on_hover_text(tip)
                    .clicked()
                {
                    filters.preset(item, Some(mode));
                    run = true;
                }
            }
        } else {
            ui.label(bold("Свойства", 14., TEXT));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Снять все").clicked() {
                item.stats
                    .iter_mut()
                    .chain(&mut item.details)
                    .for_each(|s| s.selected = false);
                filters.any_corruption = true;
                reset = true;
            }
            if ui
                .button("Авто")
                .on_hover_text("Вернуть базу, редкость, осквернение и автоматический выбор свойств")
                .clicked()
            {
                filters.preset(item, None);
                run = true;
            }
        });
    });
    (run || reset, run)
}

fn bound(ui: &mut Ui, stat: &mut Stat, lower: bool, inline: bool) -> bool {
    let (limits, decimals) = match stat.id.as_str() {
        ILVL | "req_filters.lvl" => (1.0..=100.0, 0),
        QUALITY => (0.0..=100.0, 0),
        EMPTY_PREFIX | EMPTY_SUFFIX => (0.0..=3.0, 0),
        "equipment_filters.rune_sockets" => (0.0..=10.0, 0),
        _ => (-1e8..=1e8, 2),
    };
    let (field, other, name) = if lower {
        (&mut stat.min, &mut stat.max, "мин.")
    } else {
        (&mut stat.max, &mut stat.min, "макс.")
    };
    let size = if inline { [50., 20.] } else { [82., 24.] };
    let mut v = field.or(*other).or(stat.value).unwrap_or_default();
    let set = if field.is_some() {
        let speed = match stat.id.as_str() {
            "equipment_filters.aps" => 0.01,
            "equipment_filters.crit" => 0.1,
            _ => 1.,
        };
        let edit = egui::DragValue::new(&mut v)
            .range(limits)
            .max_decimals(decimals)
            .suffix(if stat.id == QUALITY { "%" } else { "" })
            .speed(speed);
        ui.add_sized(size, edit).changed()
    } else {
        let label = if inline {
            hint(name)
        } else {
            RichText::new("Задать")
        };
        ui.add_sized(size, egui::Button::new(label)).clicked()
    };
    if set {
        if decimals == 0 {
            v = v.round();
        }
        *field = Some(v);
        if other.is_some_and(|x| if lower { x < v } else { x > v }) {
            *other = Some(v);
        }
        stat.selected = true;
    }
    set
}

pub(super) fn bounds(ui: &mut Ui, stat: &mut Stat, p: Palette) -> bool {
    if stat.value.is_none() {
        return false;
    }
    ui.visuals_mut().widgets.inactive.weak_bg_fill = p.bg;
    ui.visuals_mut().override_text_color = Some(if stat.selected { p.accent } else { MUTED });
    let min_changed = bound(ui, stat, true, true);
    let max_changed = bound(ui, stat, false, true);
    min_changed || max_changed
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
            for (lower, label) in [(true, "Минимум"), (false, "Максимум")] {
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [83., 23.],
                        egui::Label::new(RichText::new(label).color(MUTED)),
                    );
                    changed |= bound(ui, stat, lower, false);
                    let field = if lower { &mut stat.min } else { &mut stat.max };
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
