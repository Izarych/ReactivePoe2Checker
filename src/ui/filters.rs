use crate::{
    item::{
        EMPTY_PREFIX, EMPTY_SUFFIX, ILVL, Item, ModSource, Pricing, QUALITY, SOCKETS, SPIRIT, Stat,
        TOTAL_ATTRIBUTES, TOTAL_RES, total_contribution,
    },
    theme::{GOLD, MUTED, Palette, TEXT, bold, hint},
    trade::Filters,
};
use eframe::egui::{self, Color32, RichText, Ui, vec2};

pub(super) const CORRUPTED: Color32 = Color32::from_rgb(255, 96, 93);
pub(super) const MOD: Color32 = Color32::from_rgb(168, 176, 255);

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

fn value_label(stat: &Stat) -> String {
    if !stat.selected {
        return stat.value.unwrap_or_default().to_string();
    }
    match (stat.min, stat.max) {
        (Some(a), Some(b)) if a == b => format!("={a}"),
        (Some(a), Some(b)) => format!("{a}–{b}"),
        (None, Some(b)) => format!("≤{b}"),
        (Some(a), _) => format!("≥{a}"),
        _ => String::new(),
    }
}

pub(super) fn base_name(stat: &Stat) -> &str {
    match stat.id.as_str() {
        ILVL => "iLvl",
        QUALITY => "Качество",
        "req_filters.lvl" => "Треб. ур.",
        SOCKETS => "Гнёзда",
        SPIRIT => "Spirit",
        "equipment_filters.ar" => "Броня",
        "equipment_filters.ev" => "Уклонение",
        "equipment_filters.es" => "Энерг. щит",
        "equipment_filters.dps" => "DPS",
        "equipment_filters.pdps" => "Физ. DPS",
        "equipment_filters.edps" => "Стих. DPS",
        "equipment_filters.crit" => "Крит.",
        "equipment_filters.aps" => "Атак/с",
        "map_filters.map_tier" => "Тир карты",
        "misc_filters.gem_level" => "Ур. камня",
        EMPTY_PREFIX => "Своб. префиксы",
        EMPTY_SUFFIX => "Своб. суффиксы",
        _ => &stat.label,
    }
}

fn base_control(ui: &mut Ui, stat: &mut Stat, p: Palette, width: f32) -> bool {
    let skill = stat.is_skill();
    let (rect, _) = ui.allocate_exact_size(
        vec2(width, if skill { 26. } else { 42. }),
        egui::Sense::hover(),
    );
    let mut value = value_label(stat);
    if matches!(stat.id.as_str(), QUALITY | "equipment_filters.crit") {
        value.push('%');
    }
    if skill {
        value = stat
            .label
            .replacen(&stat.value.unwrap_or_default().to_string(), &value, 1);
    }
    let stepper = matches!(stat.id.as_str(), ILVL | QUALITY) && value.chars().count() <= 4;
    let mut digits = rect;
    if !skill {
        digits.min.y += 18.;
    }
    let middle = if stepper {
        digits.shrink2(vec2(16., 0.))
    } else {
        digits
    };
    let response = ui.interact(middle, ui.id().with("value"), egui::Sense::click());
    let response = if skill {
        response
    } else {
        response.union(ui.interact(
            rect.with_max_y(digits.top()),
            ui.id().with("name"),
            egui::Sense::click(),
        ))
    };
    let accent = stat.selected || response.hovered();
    if accent {
        ui.painter()
            .rect_filled(rect, 5., if stat.selected { p.active } else { p.edge });
    }
    if stat.selected {
        ui.painter().hline(
            rect.left() + 6. ..=rect.right() - 6.,
            rect.bottom() - 1.,
            (2., p.accent),
        );
    }
    if !skill {
        ui.painter().text(
            rect.center_top() + vec2(0., 2.),
            egui::Align2::CENTER_TOP,
            base_name(stat),
            egui::FontId::proportional(12.),
            if accent { p.accent } else { MUTED },
        );
    }
    let text = if accent { p.accent } else { TEXT };
    let font = egui::FontId::new(
        if skill { 13.5 } else { 15. },
        egui::FontFamily::Name("semibold".into()),
    );
    let label = ui.painter().layout_no_wrap(value.clone(), font, text);
    if label.size().x <= middle.width() {
        ui.painter()
            .galley(middle.center() - label.size() / 2., label, text);
    } else {
        super::table_text(ui, middle, &value, egui::Align::Center, text);
    }
    let response = response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_ui(|ui| {
            ui.label(&stat.label);
            if stat.selected {
                ui.label(bold(&value, 14., p.accent));
            }
            if stat.id == SPIRIT {
                ui.label(hint(
                    "Итоговый Spirit на предмете. Процентный модификатор ищется отдельно.",
                ));
            }
            ui.label(hint(
                "Клик — включить или снять фильтр. ПКМ — задать диапазон.",
            ));
        });
    let mut changed = response.clicked();
    if changed {
        stat.selected = !stat.selected;
    }
    changed |= range_menu(&response, stat);
    if stepper {
        for (area, sign, delta, tip) in [
            (
                digits.with_max_x(middle.left()),
                "−",
                -1.,
                "Уменьшить минимум",
            ),
            (
                digits.with_min_x(middle.right()),
                "+",
                1.,
                "Увеличить минимум",
            ),
        ] {
            let stepper = ui.interact(area, ui.id().with(sign), egui::Sense::click());
            ui.painter().text(
                area.center(),
                egui::Align2::CENTER_CENTER,
                sign,
                egui::FontId::proportional(14.),
                if stepper.hovered() { p.accent } else { MUTED },
            );
            if stepper
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(tip)
                .clicked()
            {
                step(stat, delta);
                changed = true;
            }
        }
    }
    changed
}

pub(super) fn heading(ui: &mut Ui, item: &Item, filters: &Filters) -> bool {
    let text = bold(item.heading(), 19., color(filters.rarity(item)));
    if item.category.is_none() || item.unique.is_some() {
        ui.add(egui::Label::new(text).truncate())
            .on_hover_text(&item.original);
        return false;
    }
    let whole_class = filters.whole_class(item);
    let response = if !whole_class {
        let selection = ui.visuals().selection;
        ui.spacing_mut().button_padding = vec2(6., 1.);
        ui.add(
            egui::Button::new(text)
                .truncate()
                .fill(selection.bg_fill)
                .stroke((1., selection.stroke.color.gamma_multiply(0.65))),
        )
    } else {
        let name = ui
            .scope(|ui| {
                ui.set_max_width((ui.available_width() - 84.).max(40.));
                ui.add(
                    egui::Label::new(text)
                        .truncate()
                        .sense(egui::Sense::click()),
                )
            })
            .inner;
        let badge = ui.add(egui::Button::new(hint("Весь класс")).frame(false));
        name.union(badge)
    };
    let response = response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_ui(|ui| {
            ui.label(if whole_class {
                format!(
                    "Поиск по всему классу. Нажмите, чтобы искать только {}.",
                    item.base
                )
            } else {
                "Поиск по точной базе. Нажмите для поиска по всему классу.".into()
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
                if item.pricing == Pricing::Craft && current != "Any" {
                    let inactive = &mut ui.visuals_mut().widgets.inactive;
                    inactive.weak_bg_fill = p.active;
                    inactive.bg_stroke.color = p.accent.gamma_multiply(0.65);
                }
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

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Section {
    Base,
    Implicit,
    Rune,
    Mods,
    Totals,
}

impl Section {
    pub(super) fn of(stat: &Stat) -> Self {
        if stat.is_total() {
            return Self::Totals;
        }
        match stat.id.as_str() {
            EMPTY_PREFIX | EMPTY_SUFFIX => Self::Base,
            id if id.contains("_filters.") || stat.is_skill() => Self::Base,
            id if id.starts_with("implicit.") => Self::Implicit,
            id if id.starts_with("rune.") || id.starts_with("enchant.") => Self::Rune,
            _ => Self::Mods,
        }
    }

    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Base => "База",
            Self::Implicit => "Встроенные свойства",
            Self::Rune => "Руны и чары",
            Self::Mods => "Модификаторы",
            Self::Totals => "Суммы",
        }
    }
}

#[derive(Default)]
pub(super) struct Sections {
    folded: std::collections::HashSet<Section>,
    totals: bool,
    selected_only: bool,
    collapsed: bool,
}

impl Sections {
    fn show<'a>(
        &mut self,
        ui: &mut Ui,
        p: Palette,
        section: Section,
        rows: impl Iterator<Item = &'a Stat>,
    ) -> bool {
        let (active, total) = rows.fold((0, 0), |(active, total), s| {
            (active + usize::from(s.selected), total + 1)
        });
        if total == 0 {
            return false;
        }
        let folded = self.folded.contains(&section);
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 20.), egui::Sense::click());
        let hovered = response.hovered();
        let tint = if hovered { p.accent } else { MUTED };
        let center = rect.left_center() + vec2(7., 0.);
        let arrow = if folded {
            [(-2., -4.), (2., 0.), (-2., 4.)]
        } else {
            [(-4., -2.), (0., 2.), (4., -2.)]
        };
        ui.painter().add(egui::Shape::line(
            arrow
                .into_iter()
                .map(|(x, y)| center + vec2(x, y))
                .collect(),
            (1.5, tint),
        ));
        let title = ui.painter().text(
            rect.left_center() + vec2(18., 0.),
            egui::Align2::LEFT_CENTER,
            section.title(),
            egui::FontId::new(13.5, egui::FontFamily::Name("semibold".into())),
            if hovered { p.accent } else { TEXT },
        );
        let count = ui.painter().text(
            title.right_center() + vec2(7., 0.),
            egui::Align2::LEFT_CENTER,
            format!("{active}/{total}"),
            egui::FontId::proportional(12.),
            if active > 0 { p.accent } else { MUTED },
        );
        let end = if !folded && section == Section::Base {
            ui.painter()
                .text(
                    rect.right_center(),
                    egui::Align2::RIGHT_CENTER,
                    "Клик — фильтр · ПКМ — диапазон",
                    egui::FontId::proportional(12.),
                    MUTED,
                )
                .left()
        } else {
            rect.right()
        };
        ui.painter().hline(
            count.right() + 8. ..=end - 8.,
            rect.center().y,
            (1., p.edge),
        );
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!(
                "Выбрано {active} из {total}. Нажмите, чтобы {} раздел.",
                if folded {
                    "развернуть"
                } else {
                    "свернуть"
                }
            ))
            .clicked()
        {
            if folded {
                self.folded.remove(&section);
            } else {
                self.folded.insert(section);
            }
            ui.ctx().request_repaint();
        }
        !folded
    }
}

fn base_parameters(ui: &mut Ui, base: &mut [&mut Stat], p: Palette) -> bool {
    let group = |s: &Stat| match s.id.as_str() {
        ILVL => 0,
        "req_filters.lvl" => 1,
        QUALITY => 2,
        SOCKETS => 4,
        EMPTY_PREFIX | EMPTY_SUFFIX => 5,
        _ if s.is_skill() => 6,
        _ => 3,
    };
    base.sort_by_key(|s| group(s));
    let mut changed = false;
    for fields in base.chunk_by_mut(|a, b| group(a).max(4) == group(b).max(4)) {
        let columns = match group(fields[0]) {
            6 => 1,
            5 => 2,
            _ if fields.len() > 5 => fields.len().div_ceil(2),
            _ => 5,
        };
        for row in fields.chunks_mut(columns) {
            ui.horizontal(|ui| {
                let gap = ui.spacing().item_spacing.x;
                let width = (ui.available_width() + gap) / row.len() as f32 - gap;
                for (i, stat) in row.iter_mut().enumerate() {
                    let cell = ui.push_id(egui::Id::new(&stat.id), |ui| {
                        changed |= base_control(ui, stat, p, width);
                    });
                    if i > 0 {
                        let rect = cell.response.rect;
                        ui.painter().vline(
                            rect.left() - gap / 2.,
                            rect.top() + 6. ..=rect.bottom() - 6.,
                            (1., p.edge),
                        );
                    }
                }
            });
        }
    }
    changed
}

pub(super) fn properties(
    ui: &mut Ui,
    item: &mut Item,
    p: Palette,
    sections: &mut Sections,
) -> bool {
    ui.spacing_mut().item_spacing = vec2(4., 2.);
    ui.spacing_mut().button_padding = vec2(3., 0.);
    ui.spacing_mut().interact_size.y = 19.;
    // Map tiers and gem levels participate in quick pricing like modifiers,
    // but belong next to the item level in the UI.
    let mut base: Vec<_> = item
        .details
        .iter_mut()
        .chain(&mut item.stats)
        .filter(|s| Section::of(s) == Section::Base)
        .collect();
    let mut changed = false;
    if !base.is_empty() {
        crate::theme::card(p).inner_margin(6).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let width = ui.available_width() - 80.;
                ui.allocate_ui(vec2(width, 20.), |ui| {
                    ui.set_width(width);
                    sections.show(ui, p, Section::Base, base.iter().map(|s| &**s));
                });
                ui.add_space(10.);
                if ui
                    .add(egui::Button::new(hint("Сбросить")).frame(false))
                    .on_hover_text("Снять только фильтры базы и вернуть исходные значения")
                    .clicked()
                {
                    for stat in &mut base {
                        stat.reset_range();
                        stat.selected = false;
                    }
                    changed = true;
                }
            });
            if !sections.folded.contains(&Section::Base) {
                changed |= base_parameters(ui, &mut base, p);
            }
        });
        ui.add_space(3.);
    }
    let mods = item
        .stats
        .iter()
        .filter(|s| Section::of(s) != Section::Base);
    let totals = item.details.iter().filter(|s| s.is_total());
    if mods.clone().next().is_some() || totals.clone().next().is_some() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 9.;
            for (sums, name, count, active) in [
                (
                    false,
                    "Моды",
                    mods.clone().count(),
                    mods.filter(|s| s.selected).count(),
                ),
                (
                    true,
                    "Σ Суммы",
                    totals.clone().count(),
                    totals.filter(|s| s.selected).count(),
                ),
            ] {
                if count == 0 {
                    continue;
                }
                let label = format!("{name}  {active}/{count}");
                if tab(
                    ui,
                    p,
                    &label,
                    sections.totals == sums && !sections.collapsed,
                    if sums { 109. } else { 92. },
                )
                .on_hover_text("Повторный клик сворачивает список без изменения фильтров")
                .clicked()
                {
                    sections.collapsed = sections.totals == sums && !sections.collapsed;
                    sections.totals = sums;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .selectable_label(sections.selected_only, hint("Только выбранные"))
                    .clicked()
                {
                    sections.selected_only = !sections.selected_only;
                    sections.collapsed = false;
                }
            });
        });
    }
    if sections.collapsed {
        return changed;
    }
    let selected_only = sections.selected_only;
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
    if sections.totals {
        for stat in item
            .details
            .iter_mut()
            .filter(|s| s.is_total() && (!selected_only || s.selected))
        {
            draw(ui, stat, &item.stats);
        }
    } else {
        let grouped = item
            .stats
            .iter()
            .any(|s| matches!(Section::of(s), Section::Implicit | Section::Rune));
        for section in [Section::Implicit, Section::Rune, Section::Mods] {
            let in_section = |s: &Stat| Section::of(s) == section && (!selected_only || s.selected);
            if !grouped
                || sections.show(ui, p, section, item.stats.iter().filter(|s| in_section(s)))
            {
                for stat in item.stats.iter_mut().filter(|s| in_section(s)) {
                    draw(ui, stat, &[]);
                }
            }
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

fn tab(ui: &mut Ui, p: Palette, name: &str, active: bool, width: f32) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(vec2(width, 27.), egui::Sense::click());
    let color = if active || r.hovered() {
        p.accent
    } else {
        MUTED
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        name,
        egui::FontId::new(13.5, egui::FontFamily::Name("semibold".into())),
        color,
    );
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 1.,
        if active { (2., p.accent) } else { (1., p.edge) },
    );
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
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
            let width = (ui.available_width() - 136.) / 2.;
            for (mode, name, tip) in [
                (
                    Pricing::Quick,
                    "Быстрая цена",
                    "До трёх важных свойств по значению, независимо от типа модификатора",
                ),
                (
                    Pricing::Craft,
                    "База для крафта",
                    "Точная база, редкость, iLvl, гнёзда, Spirit, уровень встроенного умения и Fractured",
                ),
            ] {
                if tab(ui, p, name, item.pricing == mode,width)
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

fn bound(ui: &mut Ui, stat: &mut Stat, lower: bool) -> bool {
    let (limits, decimals) = match stat.id.as_str() {
        ILVL | "req_filters.lvl" => (1.0..=100.0, 0),
        QUALITY => (0.0..=100.0, 0),
        EMPTY_PREFIX | EMPTY_SUFFIX => (0.0..=3.0, 0),
        SOCKETS => (0.0..=10.0, 0),
        SPIRIT => (0.0..=1e8, 0),
        _ if stat.is_skill() => (1.0..=100.0, 0),
        _ => (-1e8..=1e8, 2),
    };
    let (field, other, name) = if lower {
        (&mut stat.min, &mut stat.max, "мин.")
    } else {
        (&mut stat.max, &mut stat.min, "макс.")
    };
    let size = [82., 24.];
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
        ui.add_sized(size, egui::Button::new("Задать"))
            .on_hover_text(name)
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
        stat.selected = true;
    }
    set
}

pub(super) fn bounds(ui: &mut Ui, stat: &mut Stat, p: Palette) -> bool {
    if stat.value.is_none() {
        return false;
    }
    let text = if stat.selected {
        bold(value_label(stat), 13., p.accent)
    } else {
        bold("···", 14., MUTED)
    };
    let r = ui
        .add_sized([68., 22.], egui::Button::new(text).frame(false).truncate())
        .on_hover_text("Задать минимум и максимум");
    let popup = egui::Popup::menu(&r).open_memory(
        (r.clicked() || r.secondary_clicked()).then_some(egui::SetOpenCommand::Toggle),
    );
    edit_range(popup, stat)
}

pub(super) fn range_menu(response: &egui::Response, stat: &mut Stat) -> bool {
    if stat.value.is_none() {
        return false;
    }
    edit_range(egui::Popup::context_menu(response), stat)
}

fn edit_range(popup: egui::Popup<'_>, stat: &mut Stat) -> bool {
    let mut changed = false;
    popup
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
                    changed |= bound(ui, stat, lower);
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
