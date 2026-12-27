use crate::{
    config::{Binding, Corner, Currency, Settings, Theme, TradeMode},
    item::{Badge, Item, Parser, Pricing, Stat},
    listings::{self, Request, Search, Sort, State},
    market::{Estimate, Market},
    platform::{self, Action, Bindings, Window},
    scout::{Event, Key, League, Scout},
    startup,
    theme::{
        self, CurrencyIcons, GOLD, MUTED, Palette, TEXT, amount, bold, button, card, currency, hint,
    },
    trade, tray, update,
};
use eframe::egui::{
    self, Align, Color32, Layout, RichText, Sense, Stroke, Ui, ViewportCommand, vec2,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    collections::HashSet,
    sync::mpsc,
    time::{Duration, Instant},
};

mod comparison;
mod filters;
#[cfg(test)]
mod tests;

enum UpdateCheck {
    Idle,
    Background,
    Manual,
    Current(Instant),
    Failed(String),
    Available(update::Release),
    Installing,
}

impl UpdateCheck {
    fn checking(&self) -> bool {
        matches!(self, Self::Manual | Self::Background)
    }

    fn available(&self) -> bool {
        matches!(self, Self::Available(_))
    }

    fn installing(&self) -> bool {
        matches!(self, Self::Installing)
    }

    fn check_button(&mut self, ui: &mut Ui) -> bool {
        let (label, enabled) = match self {
            Self::Background | Self::Manual => ("Проверяем…", false),
            Self::Current(until) if *until > Instant::now() => {
                ui.ctx()
                    .request_repaint_after(until.saturating_duration_since(Instant::now()));
                ("Обновлений нет", false)
            }
            Self::Installing => return false,
            _ => ("Проверить обновления", true),
        };
        let button = egui::Button::new(label).min_size(vec2(172., 31.));
        if ui.add_enabled(enabled, button).clicked() {
            *self = Self::Manual;
            return true;
        }
        false
    }

    fn finish(&mut self, result: Result<Option<update::Release>, String>) {
        let manual = matches!(self, Self::Manual);
        *self = match result {
            Ok(Some(release)) => Self::Available(release),
            Ok(None) if manual => Self::Current(Instant::now() + Duration::from_secs(4)),
            Err(error) if manual => Self::Failed(error),
            _ => Self::Idle,
        };
    }
}

pub struct Checker {
    window: Window,
    caption: (u16, u16),
    actions: mpsc::Receiver<Action>,
    _tray: tray_icon::TrayIcon,
    logo: egui::TextureHandle,
    currency_icons: Option<CurrencyIcons>,
    bindings: Bindings,
    settings: Settings,
    draft: Settings,
    parser: Parser,
    fonts: HashSet<&'static str>,
    scout: Scout,
    market: Market,
    market_updates: crate::market::updates::Watcher,
    leagues: Vec<League>,
    league_error: Option<String>,
    item: Option<Item>,
    estimate: Option<Estimate>,
    quote: Option<Result<f64, String>>,
    search: Search,
    sort: Sort,
    currency: Currency,
    trade_mode: TradeMode,
    filters: trade::Filters,
    sections: filters::Sections,
    comparison: Option<comparison::Comparison>,
    error: Option<String>,
    start_hidden: bool,
    choosing_league: bool,
    quitting: bool,
    was_focused: bool,
    update_check: UpdateCheck,
}

fn add_font(ctx: &egui::Context, language: &str) {
    use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
    let file = match language {
        "ja" => "msgothic.ttc",
        "zh" => "simsun.ttc",
        "ko" => "malgun.ttf",
        "th" => "LeelawUI.ttf",
        _ => return,
    };
    if let Ok(bytes) = std::fs::read(format!(r"C:\Windows\Fonts\{file}")) {
        let families = [
            egui::FontFamily::Proportional,
            egui::FontFamily::Name("semibold".into()),
        ]
        .into_iter()
        .map(|family| InsertFontFamily {
            family,
            priority: FontPriority::Lowest,
        })
        .collect();
        ctx.add_font(FontInsert::new(
            file,
            egui::FontData::from_owned(bytes),
            families,
        ));
    }
}

// Sellers can use another script even when the game client is English.
fn account_font(c: char) -> Option<&'static str> {
    match c {
        '\u{ac00}'..='\u{d7af}' | '\u{3130}'..='\u{318f}' => Some("ko"),
        '\u{3040}'..='\u{30ff}' => Some("ja"),
        '\u{3400}'..='\u{9fff}' => Some("zh"),
        '\u{0e00}'..='\u{0e7f}' => Some("th"),
        _ => None,
    }
}

impl Checker {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        initial: Result<Option<Settings>, String>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let RawWindowHandle::Win32(hwnd) = cc.window_handle()?.as_raw() else {
            return Err("Требуется Windows".into());
        };
        let ctx = &cc.egui_ctx;
        theme::fonts(ctx);
        let logo = ctx.load_texture(
            "mark",
            egui::ColorImage::from_rgba_unmultiplied(
                [128, 128],
                include_bytes!("../assets/portrait.rgba"),
            ),
            egui::TextureOptions::LINEAR,
        );
        let (tx, actions) = mpsc::channel();
        let window = Window {
            handle: hwnd.hwnd.get(),
            tx,
            ctx: ctx.clone(),
        };
        let tray = tray::create(window.clone())?;
        let configured = matches!(&initial, Ok(Some(s)) if s.has_league());
        let choosing_league = !configured;
        let mut error = initial
            .as_ref()
            .err()
            .map(|e| format!("Проверьте settings.json: {e}"));
        let settings = initial.ok().flatten().unwrap_or_default();
        if configured
            && settings.autostart
            && let Err(e) = startup::apply(true)
        {
            error = Some(format!("Не удалось настроить автозапуск: {e}"));
        }
        let start_hidden = configured && error.is_none();
        settings.theme.apply(ctx);
        let bindings: Bindings = Default::default();
        if !choosing_league {
            *bindings.lock().unwrap() = settings.shortcuts()?;
        }
        platform::listen(window.clone(), bindings.clone());
        let mut market = Market::new();
        market.select(&settings.league);
        let market_updates = market.watch(&settings.league, ctx.clone());
        let app = Self {
            window,
            caption: (0, 0),
            actions,
            _tray: tray,
            logo,
            currency_icons: None,
            bindings,
            draft: settings.clone(),
            currency: settings.currency,
            trade_mode: settings.trade_mode,
            settings,
            parser: Parser::default(),
            fonts: HashSet::new(),
            search: Search::new(ctx.clone()),
            sort: Sort::default(),
            scout: Scout::new(ctx.clone()),
            market,
            market_updates,
            leagues: vec![],
            league_error: None,
            item: None,
            quote: None,
            estimate: None,
            filters: trade::Filters::default(),
            sections: filters::Sections::default(),
            comparison: None,
            error,
            start_hidden,
            choosing_league,
            quitting: false,
            was_focused: false,
            update_check: UpdateCheck::Background,
        };
        update::check(app.window.clone(), true);
        if !start_hidden {
            app.scout.fetch(None);
        }
        Ok(app)
    }

    fn automatic(&self) -> &str {
        self.leagues
            .first()
            .map(|l| l.value.as_str())
            .or_else(|| self.market.league())
            .unwrap_or("Standard")
    }

    fn league(&self) -> &str {
        if self.draft.league.is_empty() {
            self.automatic()
        } else {
            &self.draft.league
        }
    }

    fn clear_item(&mut self) {
        self.comparison = None;
        self.window.dismiss_on_outside_click(false);
        self.search.reset();
        self.item = None;
        self.quote = None;
        self.estimate = None;
    }

    fn open_settings(&mut self) {
        self.window.position(None);
        self.clear_item();
        self.error = None;
        // A release found on startup can be hours old when the tray is opened.
        if !self.choosing_league && !self.update_check.checking() && !self.update_check.installing()
        {
            self.update_check = UpdateCheck::Background;
            update::check(self.window.clone(), false);
        }
    }

    fn inspect(&mut self, text: &str) {
        if self.choosing_league {
            return;
        }
        self.error = None;
        self.clear_item();
        match self.parser.parse(text) {
            Ok(mut item) => {
                if self.fonts.insert(item.language) {
                    add_font(&self.window.ctx, item.language);
                }
                let league = self.league().to_owned();
                self.market.rate(&league, &mut item);
                item.select_best();
                self.item = Some(item);
                self.filters = trade::Filters::default();
                self.sections = filters::Sections::default();
                self.sort = Sort::default();
                self.currency = self.draft.currency;
                self.trade_mode = self.draft.trade_mode;
                self.window.position(Some(self.draft.corner));
                self.window.dismiss_on_outside_click(true);
                let request = self.request();
                self.search.start(request);
                self.refresh();
            }
            Err(error) => self.error = Some(error.into()),
        }
    }

    fn request(&self) -> Request {
        Request {
            league: self.league().to_owned(),
            filters: trade::query(
                self.item.as_ref().unwrap(),
                &self.filters,
                self.currency,
                self.trade_mode,
            ),
            sort: self.sort,
        }
    }

    fn refresh(&mut self) {
        let league = self.league().to_string();
        if let Some(item) = &self.item {
            if let Some(id) = item.scout {
                if !self.leagues.is_empty() {
                    self.scout.fetch(Some(Key(league, id)));
                }
            } else {
                self.estimate = self.market.estimate(&league, item).ok();
            }
        }
    }

    fn events(&mut self) {
        while let Ok(league) = self.market_updates.ready.try_recv() {
            if league == self.settings.league {
                self.market.select(&league);
                // Refresh the open item without resetting the user's filters or
                // sending another request to Trade.
                if let Some(item) = &mut self.item
                    && item.rarity == "Rare"
                {
                    self.market.rate(&league, item);
                    self.estimate = self.market.estimate(&league, item).ok();
                }
            }
        }
        while let Ok(action) = self.actions.try_recv() {
            match action {
                Action::Checked { result, .. } => {
                    self.update_check.finish(result);
                    continue;
                }
                Action::Downloaded(result) => {
                    match result.and_then(|ready| ready.install().map_err(|e| e.to_string())) {
                        Ok(()) => {
                            self.quitting = true;
                            self.window.ctx.send_viewport_cmd(ViewportCommand::Close);
                            return;
                        }
                        Err(e) => {
                            self.update_check =
                                UpdateCheck::Failed(format!("Не удалось обновить приложение: {e}"))
                        }
                    }
                    continue;
                }
                _ => {}
            }
            if self.update_check.installing() && !matches!(action, Action::Quit) {
                continue;
            }
            self.start_hidden = false;
            self.was_focused = false;
            self.draft = self.settings.clone();
            self.draft.theme.apply(&self.window.ctx);
            if self.leagues.is_empty() && !matches!(action, Action::Quit) {
                self.league_error = None;
                self.scout.fetch(None);
            }
            match action {
                Action::Settings => self.open_settings(),
                Action::Text(text) => self.inspect(&text),
                Action::Error(e) => {
                    self.window.position(None);
                    self.error = Some(e);
                    self.clear_item();
                }
                Action::Quit => {
                    self.quitting = true;
                    self.window.ctx.send_viewport_cmd(ViewportCommand::Close);
                    return;
                }
                Action::Checked { .. } | Action::Downloaded(_) => unreachable!(),
            }
        }
        while let Ok(event) = self.scout.events.try_recv() {
            match event {
                Event::Leagues(Ok(leagues)) => {
                    let old = self.league().to_owned();
                    self.leagues = leagues;
                    self.league_error = None;
                    if self.league() != old {
                        self.search.reset();
                    }
                    self.refresh();
                }
                Event::Leagues(Err(e)) => self.league_error = Some(e),
                Event::Quote(key, result) => {
                    if self.league() == key.0
                        && self.item.as_ref().and_then(|i| i.scout) == Some(key.1)
                    {
                        self.quote = Some(result);
                    }
                }
            }
        }
        if let Some(rows) = self.search.update() {
            if let Some(rate) = rows.divine_rate
                && let Some(league) = self
                    .leagues
                    .iter_mut()
                    .find(|l| l.value == self.draft.league && l.base_currency_api_id == "exalted")
            {
                // Reuse the quote from this page for the next local estimate.
                league.divine_price = Some(rate);
            }
            for language in rows
                .prices
                .iter()
                .filter_map(|p| p.account.as_deref())
                .flat_map(str::chars)
                .filter_map(account_font)
            {
                if self.fonts.insert(language) {
                    add_font(&self.window.ctx, language);
                }
            }
        }
    }

    fn persist(&mut self) -> bool {
        if !self.draft.has_league() {
            self.choosing_league = true;
            return false;
        }
        let shortcuts = match self.draft.shortcuts() {
            Ok(keys) => keys,
            Err(error) => {
                self.error = Some(error);
                return false;
            }
        };
        if let Err(e) = startup::apply(self.draft.autostart) {
            self.error = Some(format!("Не удалось настроить автозапуск: {e}"));
            return false;
        }
        if let Err(e) = self.draft.save() {
            let _ = startup::apply(self.settings.has_league() && self.settings.autostart);
            self.error = Some(format!("Не удалось сохранить settings.json: {e}"));
            return false;
        }
        *self.bindings.lock().unwrap() = shortcuts;
        if self.settings.league != self.draft.league {
            self.market.select(&self.draft.league);
            self.market_updates.select(&self.draft.league);
        }
        self.settings = self.draft.clone();
        self.error = None;
        true
    }

    fn save(&mut self) {
        if !self.persist() {
            return;
        }
        if self.choosing_league {
            self.choosing_league = false;
        } else {
            self.window.hide();
        }
    }

    fn league_choices(&self) -> Vec<String> {
        if !self.leagues.is_empty() {
            return self.leagues.iter().map(|l| l.value.clone()).collect();
        }
        let mut fallback = vec![];
        if let Some(name) = self.market.league() {
            fallback.push(name.into());
            fallback.push(format!("HC {name}"));
        }
        fallback.extend(["Standard".into(), "Hardcore".into()]);
        fallback
    }

    fn welcome(&mut self, ui: &mut Ui, p: Palette) {
        ui.vertical_centered(|ui| {
            ui.add_space(18.);
            ui.image((self.logo.id(), vec2(116., 116.)));
            ui.add_space(6.);
            ui.label(bold("В какой лиге искать?", 24., TEXT));
            ui.label(hint("Лигу можно изменить в настройках"));
            ui.add_space(15.);
            let width = (ui.available_width() - 32.).min(374.);
            if self.leagues.is_empty() && self.league_error.is_none() {
                ui.spinner();
            } else {
                for league in self.league_choices() {
                    let selected = self.draft.league == league;
                    let fill = if selected { p.active } else { p.card };
                    let color = if selected { p.accent } else { TEXT };
                    let border = if selected { p.accent } else { p.edge };
                    let option = egui::Button::new(bold(&league, 15., color))
                        .fill(fill)
                        .stroke(Stroke::new(1_f32, border))
                        .corner_radius(8);
                    if ui.add_sized([width, 44.], option).clicked() {
                        self.draft.league = league;
                    }
                }
                if self.league_error.is_some() && ui.small_button("Обновить список").clicked()
                {
                    self.league_error = None;
                    self.scout.fetch(None);
                }
                ui.add_space(14.);
                ui.checkbox(&mut self.draft.autostart, "Запускать вместе с Windows");
                ui.add_space(6.);
                if ui
                    .add_enabled_ui(self.draft.has_league(), |ui| {
                        button(ui, p, "Продолжить", width)
                    })
                    .inner
                {
                    self.save();
                }
            }
            if let Some(e) = &self.error {
                ui.colored_label(GOLD, e);
            }
        });
    }

    fn title(&mut self, ui: &mut Ui, p: Palette) -> f32 {
        ui.horizontal(|ui| {
            if self.item.is_some() {
                ui.spacing_mut().button_padding = vec2(6.,1.);
                ui.spacing_mut().interact_size.y = 22.;
                ui.image((self.logo.id(), vec2(24.,24.)));
                ui.label(bold("Reactive", 14., p.accent));
            } else {
                ui.image((self.logo.id(), vec2(34., 34.)));
                ui.label(bold("Reactive", 19., TEXT));
                ui.label(bold("POE 2", 11., p.accent));
            }
            let mut caption_end = None;
            if self.item.is_some() {
                let width = (ui.available_width() - if self.update_check.available() {211.} else {135.}).max(0.);
                if width > 50. {
                    // HTCAPTION intercepts mouse moves. Leave the league in the client
                    // area so Windows delivers the hover needed for its database date.
                    ui.allocate_ui_with_layout(vec2(width,20.), Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| {
                        ui.set_width(width);
                        let label = ui.add(egui::Label::new(hint(self.league())).truncate());
                        caption_end = Some(label.rect.left());
                        let tip = match self.market.date(self.league()) {
                            Some(date) => format!("{}\nЛокальная база StashSage · {date}", self.league()),
                            None => self.league().into(),
                        };
                        label.on_hover_text(tip);
                    });
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let close = ui.add(egui::Button::new(RichText::new("×").size(20.)).frame(false))
                    .on_hover_text("Скрыть · Esc");
                if close.clicked() {
                    self.clear_item();
                    self.window.hide();
                }
                if self.item.is_some() {
                    let label = if self.update_check.available() { "Настройки · Обновление" } else { "Настройки" };
                    let settings = ui.button(label);
                    if settings.clicked() {
                        self.open_settings();
                    }
                    caption_end.unwrap_or(settings.rect.left())
                } else {
                    let version = ui.label(hint(format!("v{}", update::VERSION)))
                        .on_hover_text("This product isn't affiliated with or endorsed by Grinding Gear Games in any way.");
                    version.rect.left()
                }
            }).inner
        }).inner
    }

    fn settings_ui(&mut self, ui: &mut Ui, p: Palette) {
        ui.spacing_mut().item_spacing.y = 4.;
        if let Some(error) = &self.error {
            ui.colored_label(GOLD, error);
        }
        if let UpdateCheck::Available(release) = &self.update_check {
            let mut install = false;
            card(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(bold(
                        format!("Доступна версия {}", release.version),
                        16.,
                        p.accent,
                    ));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        install = button(ui, p, "Обновить", 112.);
                    });
                });
                ui.collapsing("Что нового", |ui| {
                    for line in release.notes.lines() {
                        let text = line
                            .trim_start_matches('#')
                            .trim()
                            .replace("**", "")
                            .replace('`', "");
                        if !text.is_empty() {
                            ui.label(text);
                        }
                    }
                });
            });
            if install {
                let offered = release.version.clone();
                if self.persist() {
                    self.update_check = UpdateCheck::Installing;
                    update::download_latest(self.window.clone(), offered);
                }
            }
        }
        ui.add_space(2.);
        ui.label(bold("Оформление", 16., TEXT));
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 16.) / 3.;
            for (theme, name) in [
                (Theme::Obsidian, "Обсидиан"),
                (Theme::Jade, "Нефрит"),
                (Theme::Amethyst, "Аметист"),
            ] {
                let colors = theme.palette();
                let stroke = if self.draft.theme == theme {
                    colors.accent
                } else {
                    colors.edge
                };
                let choice = egui::Button::new(bold(name, 14., colors.accent))
                    .fill(colors.active)
                    .stroke(Stroke::new(1_f32, stroke))
                    .corner_radius(8);
                if ui.add_sized([width, 41.], choice).clicked() {
                    self.draft.theme = theme;
                    theme.apply(ui.ctx());
                }
            }
        });
        ui.add_space(4.);
        ui.label(bold("Поиск по умолчанию", 16., TEXT));
        card(p).inner_margin(9).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.visuals_mut().widgets.inactive.weak_bg_fill = p.bg;
            ui.horizontal(|ui| {
                ui.add_sized([88., 30.], egui::Label::new("Лига"));
                let choices = self.league_choices();
                egui::ComboBox::from_id_salt("league")
                    .width(ui.available_width())
                    .selected_text(self.league())
                    .show_ui(ui, |ui| {
                        for name in choices {
                            ui.selectable_value(&mut self.draft.league, name.clone(), name);
                        }
                    });
            });
            ui.horizontal(|ui| {
                ui.add_sized([88., 30.], egui::Label::new("Валюта"));
                currency(ui, &mut self.draft.currency, ui.available_width(), None);
            });
            ui.horizontal(|ui| {
                ui.add_sized([88., 30.], egui::Label::new("Покупка"));
                theme::trade_mode(ui, &mut self.draft.trade_mode, ui.available_width());
            });
            ui.horizontal(|ui| {
                ui.add_sized([88., 30.], egui::Label::new("Угол окна"));
                egui::ComboBox::from_id_salt("price-corner")
                    .width(ui.available_width())
                    .selected_text(self.draft.corner.label())
                    .show_ui(ui, |ui| {
                        for corner in Corner::ALL {
                            ui.selectable_value(&mut self.draft.corner, corner, corner.label());
                        }
                    });
            });
        });
        ui.add_space(4.);
        ui.label(bold("Горячие клавиши", 16., TEXT));
        card(p).inner_margin(9).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.;
            ui.horizontal(|ui| {
                key_field(ui, &mut self.draft.check);
                ui.label(bold("Проверить цену",14.,p.accent))
                    .on_hover_text("В игре копирует предмет под курсором и один раз читает текст из буфера обмена.");
            });
            let mut remove = None;
            for (i, binding) in self.draft.commands.iter_mut().enumerate() {
                ui.push_id(i, |ui| ui.horizontal(|ui| {
                    key_field(ui, &mut binding.keys);
                    ui.add(egui::TextEdit::singleline(&mut binding.command).margin(6).desired_width(ui.available_width() - 52.));
                    if ui.add(egui::Button::new("×").frame(false)).on_hover_text("Удалить").clicked() { remove = Some(i); }
                }));
            }
            if let Some(index) = remove { self.draft.commands.remove(index); }
            if ui.add(egui::Button::new(bold("+  Команда",14.,p.accent)).frame(false)).clicked() {
                self.draft.commands.push(Binding { keys: String::new(), command: "/".into() });
            }
        });
    }

    fn settings_footer(&mut self, ui: &mut Ui, p: Palette) {
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.draft.autostart, "Запускать вместе с Windows");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.update_check.check_button(ui) {
                    update::check(self.window.clone(), false);
                }
            });
        });
        if let UpdateCheck::Failed(message) = &self.update_check {
            ui.colored_label(GOLD, message);
        }
        ui.add_space(5.);
        if button(ui, p, "Сохранить и свернуть", ui.available_width()) {
            self.save();
        }
    }

    fn preview(&self, ui: &mut Ui, item: &Item, p: Palette) {
        let league = self.league();
        let div = self
            .leagues
            .iter()
            .find(|l| l.value == league && l.base_currency_api_id == "exalted")
            .and_then(|l| l.divine_price);
        // The local sample does not distinguish the source of a modifier.
        let unchanged = self.filters.rarity(item) == item.rarity
            && item.pricing != Pricing::Craft
            && !item.stats.iter().any(|s| s.selected && s.exact_source)
            && !(item.corrupted && !self.filters.any_corruption);
        let mut minimum = None;
        let (label, tip) = if item.exchange_id().is_some()
            && !self.filters.regular_search
            && let Some(Ok(value)) = &self.quote
        {
            (
                price_text(*value, div, false),
                "POE2 Scout · рыночная цена за одну штуку".into(),
            )
        } else if let State::Done(rows) = &self.search.state
            && let Some(label) = listing_price(rows, false)
        {
            if self.sort == Sort::Cheapest && item.exchange_id().is_none() {
                minimum = listing_price(rows, true).map(|(text, _)| text);
            }
            (
                label,
                format!("Медиана цен · объявлений: {}", rows.prices.len()),
            )
        } else if let State::Done(rows) = &self.search.state
            && let Some(label) = listing_price(rows, true)
        {
            (
                label,
                "Самая низкая цена среди показанных предложений".into(),
            )
        } else if unchanged && let Some(Ok(value)) = &self.quote {
            (
                price_text(*value, div, false),
                "Цена за единицу, без поправки на роллы".into(),
            )
        } else if unchanged && let Some(q) = &self.estimate {
            (
                price_text(q.median, q.divine_rate.or(div), false),
                format!(
                    "Медиана по категории · {} похожих · {}\n{}",
                    q.prices.len(),
                    q.date,
                    if q.approximate {
                        "Приблизительно по доступным свойствам. На Trade учитываются все фильтры."
                    } else {
                        "Ограничения по базе и осквернению применяются на Trade."
                    }
                ),
            )
        } else if matches!(self.search.state, State::Loading)
            || (unchanged
                && item.scout.is_some()
                && self.quote.is_none()
                && self.league_error.is_none())
        {
            ui.spinner();
            return;
        } else {
            ui.label(hint("Нет оценки"));
            return;
        };
        let (text, equivalent) = label;
        ui.label(bold(text, 20., p.accent))
            .on_hover_text(if let Some(ex) = equivalent {
                format!("{ex:.2} ex\n{tip}")
            } else {
                tip
            });
        if let Some(minimum) = minimum {
            ui.add(egui::Label::new(hint(&minimum)).truncate())
                .on_hover_text(format!(
                    "{minimum} · самая низкая цена среди показанных предложений"
                ));
        }
    }

    fn item_ui(&mut self, ui: &mut Ui, p: Palette) {
        let mut stats_changed = false;
        let mut filters_changed = false;
        ui.spacing_mut().item_spacing.y = 5.;
        if let Some(view) = &mut self.comparison
            && let State::Done(rows) = &self.search.state
            && !rows.prices.is_empty()
        {
            let item = self.item.as_ref().unwrap();
            let icons = self
                .currency_icons
                .get_or_insert_with(|| CurrencyIcons::new(ui.ctx()));
            let action = view.show(ui, p, item, rows, icons);
            match action {
                comparison::Action::Back => self.comparison = None,
                comparison::Action::Trade => {
                    let request = self.request();
                    let link = trade::result_link(&request.league, &rows.id, &request.filters);
                    ui.ctx().open_url(egui::OpenUrl::new_tab(link));
                }
                comparison::Action::None => {}
            }
            return;
        }
        self.comparison = None;
        ui.scope(|ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.;
            let item = self.item.as_ref().unwrap();
            ui.horizontal(|ui| {
                let width = ui.available_width() - 155.;
                ui.allocate_ui_with_layout(
                    vec2(width, 28.),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_width(width);
                        stats_changed = filters::heading(ui, item, &self.filters);
                    },
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.preview(ui, item, p)
                });
            });
            if stats_changed {
                self.filters.toggle_base(item);
            }
            stats_changed |= filters::item(ui, self.item.as_mut().unwrap(), &mut self.filters, p);
        });
        let item = self.item.as_mut().unwrap();
        let mut relax = false;
        let (mode_changed, mut run) = filters::modes(ui, item, &mut self.filters, p);
        if mode_changed {
            self.sections = filters::Sections::default();
        }
        stats_changed |= mode_changed;
        // Reserve room for search controls and at least two listings at normal height.
        let remaining = ui.available_height();
        let reserved = if remaining < 440. { 170. } else { 192. };
        ui.spacing_mut().scroll = egui::style::ScrollStyle {
            foreground_color: true,
            dormant_handle_opacity: 0.4,
            ..egui::style::ScrollStyle::thin()
        };
        egui::ScrollArea::vertical()
            .id_salt(("stats", &item.original))
            .max_height((remaining - reserved).max(72.))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                stats_changed |= filters::properties(ui, item, p, &mut self.sections);
            });
        let exchange = item.exchange_id().filter(|_| !self.filters.regular_search);
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding.x = 6.;
            ui.spacing_mut().item_spacing.x = 6.;
            ui.spacing_mut().interact_size.y = 26.;
            ui.spacing_mut().button_padding.y = 2.;
            let width = (ui.available_width() - 6.) * 0.53;
            if exchange.is_some() {
                ui.label("Stock ≥");
                self.filters.min_stock = self.filters.min_stock.max(1);
                filters_changed |= ui
                    .add_sized(
                        [68., 30.],
                        egui::DragValue::new(&mut self.filters.min_stock).range(1..=999999),
                    )
                    .on_hover_text("Минимальный запас у продавца")
                    .changed();
            } else {
                filters_changed |= theme::trade_mode(ui, &mut self.trade_mode, width);
            }
            filters_changed |= currency(ui, &mut self.currency, ui.available_width(), exchange);
        });
        let mut open = false;
        let mut copy = false;
        ui.horizontal(|ui| {
            let width = ui.available_width();
            let loading = matches!(self.search.state, State::Loading);
            let hide_relax = item.exchange_id().is_some();
            if !hide_relax {
                ui.add_enabled_ui(!loading && item.can_relax(), |ui| {
                    relax = ui
                        .add_sized([70., 35.], egui::Button::new(bold("−10%", 14., p.accent)))
                        .on_hover_text("Снизить минимумы выбранных свойств на 10% и сразу искать")
                        .clicked();
                });
            }
            ui.add_enabled_ui(!loading, |ui| {
                run |= button(ui, p, "Поиск", width - if hide_relax { 178. } else { 256. });
            });
            open = ui
                .add_sized([110., 35.], egui::Button::new("PoE Trade ↗"))
                .on_hover_text("Открыть поиск в браузере")
                .clicked();
            copy = ui
                .add_sized([52., 35.], egui::Button::new("URL"))
                .on_hover_text("Копировать ссылку с фильтрами")
                .clicked();
        });
        if relax {
            item.relax_selected();
            stats_changed = true;
            run = true;
        }
        if stats_changed || filters_changed {
            self.search.reset();
            if stats_changed && item.scout.is_none() {
                self.refresh();
            }
            ui.ctx().request_repaint();
        }
        let (previous_sort, previous_period) = (self.sort, self.filters.listed);
        if listings_ui(
            ui,
            p,
            &self.search.state,
            &mut self.currency_icons,
            &mut self.sort,
            exchange.is_none().then_some(&mut self.filters.listed),
        ) {
            self.comparison = Some(comparison::Comparison::default());
        }
        if exchange.is_some()
            && let State::Done(rows) = &mut self.search.state
        {
            if previous_sort != self.sort {
                rows.sort(self.sort);
            }
        } else {
            run |= previous_sort != self.sort || previous_period != self.filters.listed;
        }
        if run || open || copy {
            let request = self.request();
            if open || copy {
                let url = match &self.search.state {
                    State::Done(rows) => {
                        trade::result_link(&request.league, &rows.id, &request.filters)
                    }
                    _ => trade::link(&request.league, &request.filters),
                };
                if open {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                } else {
                    ui.ctx().copy_text(url);
                }
            }
            if run {
                self.search.start(request);
                ui.ctx().request_repaint();
            }
        }
    }
}

type DisplayPrice = (String, Option<f64>);

fn price_text(exalted: f64, divine: Option<f64>, minimum: bool) -> DisplayPrice {
    let prefix = if minimum { "от" } else { "≈" };
    if let Some(rate) = divine.filter(|&d| d > 0. && exalted / d >= 0.995) {
        (
            format!("{prefix} {} div", amount(exalted / rate)),
            Some(exalted),
        )
    } else {
        (format!("{prefix} {} ex", amount(exalted)), None)
    }
}

fn listing_price(rows: &listings::Results, minimum: bool) -> Option<DisplayPrice> {
    if let Some(value) = rows.native_divine(minimum) {
        let prefix = if minimum { "от" } else { "≈" };
        return Some((
            format!("{prefix} {} div", amount(value)),
            rows.divine_rate.map(|r| r * value),
        ));
    }
    let value = if minimum {
        rows.lowest_exalted()
    } else {
        rows.median_exalted()
    }?;
    Some(price_text(value, rows.divine_rate, minimum))
}

fn key_field(ui: &mut Ui, key: &mut String) {
    ui.add(
        egui::TextEdit::singleline(key)
            .margin(6)
            .desired_width(104.)
            .horizontal_align(Align::Center),
    );
}

fn draw_badge(ui: &Ui, center: egui::Pos2, badge: Badge) {
    let paint = ui.painter();
    let point = |x, y| center + vec2(x, y);
    let polygon =
        |points, color| paint.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
    match badge {
        Badge::Diamond => {
            let left = point(-8., -2.);
            let right = point(8., -2.);
            let bottom = point(0., 7.);
            let a = point(-4., -6.);
            let b = point(4., -6.);
            polygon(
                vec![left, a, b, right, bottom],
                Color32::from_rgb(70, 165, 247),
            );
            polygon(vec![left, a, b, right], Color32::from_rgb(154, 227, 255));
            polygon(vec![a, b, center - vec2(0., 2.)], Color32::WHITE);
            polygon(
                vec![point(-3., -2.), point(3., -2.), bottom],
                Color32::from_rgb(122, 219, 255),
            );
        }
        Badge::Star => {
            let vertex = |i: usize| {
                let angle = std::f32::consts::PI * (i as f32 / 5. - 0.5);
                center + egui::Vec2::angled(angle) * if i.is_multiple_of(2) { 8. } else { 3.8 }
            };
            for i in (1..11).step_by(2) {
                polygon(vec![center, vertex(i), vertex(i + 1), vertex(i + 2)], GOLD);
            }
        }
        Badge::None => {}
    }
}

fn stat_row(ui: &mut Ui, stat: &mut Stat, p: Palette, badges: bool, components: &[Stat]) -> bool {
    let mut changed = false;
    let height = 23.;
    let source = stat.source();
    let fill = if stat.selected {
        p.active
    } else {
        Color32::TRANSPARENT
    };
    let color = if let Some(source) = source {
        filters::source_color(source)
    } else if stat.selected {
        TEXT
    } else if stat.is_total() {
        p.accent
    } else {
        filters::MOD
    };
    egui::Frame::new()
        .fill(fill)
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(3, 1))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let controls = if stat.value.is_some() { 72. } else { 0. };
                let width =
                    ui.available_width() - controls - if source.is_some() { 24. } else { 0. };
                let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
                if stat.selected {
                    let bar = egui::Rect::from_center_size(
                        rect.left_center() + vec2(1., 0.),
                        vec2(3., 19.),
                    );
                    ui.painter().rect_filled(bar, 2., p.accent);
                }
                if response.hovered() {
                    ui.painter()
                        .rect_filled(rect, 4., Color32::from_white_alpha(10));
                }
                let offset = if stat.is_total() || badges { 28. } else { 8. };
                if stat.is_total() {
                    ui.painter().text(
                        rect.left_center() + vec2(16., 0.),
                        egui::Align2::CENTER_CENTER,
                        "Σ",
                        egui::FontId::new(15., egui::FontFamily::Name("semibold".into())),
                        p.accent,
                    );
                } else if let Some(rating) = stat.rating {
                    draw_badge(ui, rect.left_center() + vec2(16., 0.), rating.badge);
                }
                let tiers = if stat.parts.is_empty() {
                    stat.tier
                        .map(|tier| format!("{}{tier}", stat.affix.unwrap_or('T')))
                } else {
                    let parts = stat
                        .parts
                        .iter()
                        .filter_map(|(_, t)| t.map(|v| format!("T{v}")))
                        .collect::<Vec<_>>();
                    (parts.len() == stat.parts.len()).then(|| parts.join("+"))
                };
                let tier_width = if let Some(tiers) = tiers {
                    ui.painter()
                        .text(
                            rect.left_center() + vec2(offset, 0.),
                            egui::Align2::LEFT_CENTER,
                            tiers,
                            egui::FontId::proportional(12.),
                            if stat.tier == Some(1) { GOLD } else { MUTED },
                        )
                        .width()
                        + 11.
                } else {
                    0.
                };
                let label = stat.label.trim_end_matches(" (implicit)").to_owned();
                let job = egui::text::LayoutJob {
                    wrap: egui::text::TextWrapping::truncate_at_width(
                        rect.width() - offset - tier_width - 2.,
                    ),
                    ..egui::text::LayoutJob::simple_singleline(
                        label,
                        egui::FontId::new(
                            13.5,
                            if stat.selected {
                                egui::FontFamily::Name("semibold".into())
                            } else {
                                egui::FontFamily::Proportional
                            },
                        ),
                        color,
                    )
                };
                let line = ui.painter().layout_job(job);
                ui.painter().galley(
                    rect.left_center() + vec2(offset + tier_width, -line.size().y / 2.),
                    line,
                    color,
                );
                changed |= filters::range_menu(&response, stat);
                if response
                    .on_hover_ui(|ui| {
                        ui.label(&stat.label);
                        if stat.is_total() {
                            ui.label(if stat.id == crate::item::TOTAL_ATTRIBUTES {
                                "Сила, ловкость и интеллект в любой комбинации."
                            } else {
                                "Огонь, холод и молния в любой комбинации. Хаос не учитывается."
                            });
                            ui.label(hint("Заменяет отдельные фильтры:"));
                            for part in components {
                                if crate::item::total_contribution(&part.id)
                                    .is_some_and(|(group, _)| group == stat.id)
                                {
                                    ui.colored_label(
                                        part.source().map_or(filters::MOD, filters::source_color),
                                        &part.label,
                                    );
                                }
                            }
                            ui.label(hint("Выбор отдельного свойства отключает эту сумму."));
                        }
                        if let Some(source) = source {
                            let mode = if stat.exact_source {
                                "только этот тип"
                            } else {
                                "поиск по значению"
                            };
                            ui.colored_label(color, format!("{} · {mode}", source.name()));
                        }
                        for (line, tier) in &stat.parts {
                            ui.label(match tier {
                                Some(t) => format!("T{t} · {line}"),
                                None => line.clone(),
                            });
                        }
                        if let Some(rating) = stat.rating
                            && rating.badge != Badge::None
                        {
                            let title = match rating.badge {
                                Badge::Diamond => "Особо ценный модификатор",
                                _ => "Очень хороший модификатор",
                            };
                            ui.label(bold(title, 14., GOLD));
                            ui.label(format!("№{} по важности в модели категории", rating.rank));
                            ui.label(format!(
                                "Объявлений с таким же значением или выше: {}",
                                rating.count
                            ));
                        }
                        if let Some(tier) = stat.tier {
                            ui.label(if tier == 1 {
                                "T1 · максимальный тир".into()
                            } else {
                                format!("Тир: T{tier}")
                            });
                        }
                        if !stat.ranges.is_empty() {
                            let ranges = stat
                                .ranges
                                .iter()
                                .map(|(a, b)| format!("{a}–{b}"))
                                .collect::<Vec<_>>()
                                .join(", ");
                            ui.label(format!("Диапазон: {ranges}"));
                        }
                        if stat.value.is_some() {
                            ui.label(hint("Правая кнопка — задать диапазон поиска"));
                        }
                    })
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    stat.selected = !stat.selected;
                    changed = true;
                }
                if let Some(source) = source {
                    changed |= filters::source_lock(ui, stat, source);
                }
                changed |= filters::bounds(ui, stat, p);
            });
        });
    changed
}

fn columns(rect: egui::Rect, weapon: bool, bulk: bool) -> [egui::Rect; 6] {
    let mut left = rect.left() + 6.;
    let dps = if weapon { 49. } else { 0. };
    [
        if bulk { 99. } else { 74. },
        if bulk { 48. } else { 34. },
        if bulk { 0. } else { 39. },
        dps,
        (rect.width() - 275. - dps).max(40.),
        116.,
    ]
    .map(|width| {
        let cell =
            egui::Rect::from_min_size(egui::pos2(left, rect.top()), vec2(width, rect.height()));
        left += width;
        cell
    })
}

fn table_text(ui: &Ui, rect: egui::Rect, text: &str, align: Align, color: Color32) {
    let line = ui.painter().layout_job(egui::text::LayoutJob {
        wrap: egui::text::TextWrapping::truncate_at_width(rect.width() - 3.),
        ..egui::text::LayoutJob::simple_singleline(
            text.to_owned(),
            egui::FontId::proportional(13.),
            color,
        )
    });
    let pos = egui::Align2([align, Align::Center])
        .align_size_within_rect(line.size(), rect)
        .min;
    ui.painter().galley(pos, line, color);
}

fn listings_ui(
    ui: &mut Ui,
    p: Palette,
    state: &State,
    icons: &mut Option<CurrencyIcons>,
    sort: &mut Sort,
    listed: Option<&mut usize>,
) -> bool {
    let mut compare = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.;
        ui.spacing_mut().button_padding = vec2(6., 2.);
        ui.label(bold("Предложения", 15., TEXT));
        if let State::Done(rows) = state {
            ui.label(hint(rows.total.to_string()))
                .on_hover_text(format!("Показано {} из {}", rows.prices.len(), rows.total));
            if listed.is_some() && !rows.prices.is_empty() {
                compare = ui.button(bold("Сравнить", 13., p.accent)).clicked();
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let Some(listed) = listed else {
                ui.label(hint("В сети · цена за 1 шт."));
                return;
            };
            ui.spacing_mut().button_padding = vec2(7., 2.);
            ui.spacing_mut().interact_size.y = 23.;
            egui::ComboBox::from_id_salt("listed")
                .width(126.)
                .selected_text(trade::LISTED[*listed].1)
                .show_ui(ui, |ui| {
                    for (i, (_, label)) in trade::LISTED.iter().enumerate() {
                        ui.selectable_value(listed, i, *label);
                    }
                })
                .response
                .on_hover_text("Когда выставлен предмет");
        });
    });
    match state {
        State::Idle => {
            ui.label(hint(
                "Фильтры изменены. Нажмите «Поиск», чтобы обновить цены.",
            ));
        }
        State::Loading => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(hint("Поиск предложений…"));
            });
        }
        State::Error(e) => {
            ui.colored_label(GOLD, e);
        }
        State::Done(rows) => {
            if rows.prices.is_empty() {
                ui.label(hint("Нет предложений с ценой"));
                return false;
            }
            let icons = icons.get_or_insert_with(|| CurrencyIcons::new(ui.ctx()));
            let now = chrono::Utc::now();
            ui.spacing_mut().item_spacing.y = 2.;
            let weapon = rows.prices.iter().any(|price| price.dps.is_some());
            table_header(ui, p, sort, weapon, rows.prices[0].stock.is_some());
            egui::ScrollArea::vertical()
                .id_salt(("listings", &rows.id))
                .min_scrolled_height(28.)
                .auto_shrink(false)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(4., 1.);
                    ui.spacing_mut().interact_size.y = 23.;
                    for (i, price) in rows.prices.iter().enumerate() {
                        offer_row(ui, p, icons, price, i, now, weapon);
                    }
                });
        }
    }
    compare
}

fn table_header(ui: &mut Ui, p: Palette, sort: &mut Sort, weapon: bool, bulk: bool) {
    let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.), Sense::hover());
    ui.painter().rect_filled(header, 5., p.edge);
    let [price, level, quality, dps, account, time] = columns(header, weapon, bulk);
    if bulk {
        table_text(ui, level.union(quality), "Запас", Align::Center, TEXT);
    } else {
        table_text(ui, level, "iLvl", Align::Center, TEXT);
        table_text(ui, quality, "Кач.", Align::Center, TEXT);
    }
    if weapon {
        table_text(ui, dps, "DPS", Align::Center, TEXT);
    }
    table_text(
        ui,
        account.shrink2(vec2(6., 0.)),
        "Аккаунт",
        Align::Min,
        TEXT,
    );
    for (cell, order, label, tip, align) in [
        (price, Sort::Cheapest, "Цена", "Сначала дешёвые", Align::Min),
        (
            time,
            Sort::Newest,
            "Выставлено",
            "Сначала новые",
            Align::Max,
        ),
    ] {
        let active = *sort == order;
        let response = ui
            .interact(cell, ui.id().with(label), Sense::click())
            .on_hover_text(tip)
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let title = match (active, order) {
            (true, Sort::Cheapest) => "Цена ↑",
            (true, Sort::Newest) => "Выставлено ↓",
            _ => label,
        };
        table_text(
            ui,
            cell,
            title,
            align,
            if active || response.hovered() {
                p.accent
            } else {
                TEXT
            },
        );
        if response.clicked() {
            *sort = order;
        }
    }
}

fn offer_row(
    ui: &mut Ui,
    p: Palette,
    icons: &CurrencyIcons,
    price: &listings::Price,
    i: usize,
    now: chrono::DateTime<chrono::Utc>,
    weapon: bool,
) {
    let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), 27.), Sense::hover());
    ui.painter().rect_filled(
        row,
        4.,
        if response.hovered() {
            p.active
        } else if i.is_multiple_of(2) {
            p.card
        } else {
            p.bg
        },
    );
    let [cost, level, quality, dps, account, time] = columns(row, weapon, price.stock.is_some());
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(cost)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.shrink_clip_rect(cost);
            icons.price(ui, price, p.accent);
        },
    );
    if let Some(stock) = price.stock {
        table_text(
            ui,
            level.union(quality),
            &stock.to_string(),
            Align::Center,
            TEXT,
        );
    } else {
        table_text(
            ui,
            level,
            &price.level.map_or("—".into(), |v| v.to_string()),
            Align::Center,
            if price.corrupted {
                filters::CORRUPTED
            } else {
                TEXT
            },
        );
        table_text(
            ui,
            quality,
            &price.quality.map_or("—".into(), |v| format!("{v}%")),
            Align::Center,
            TEXT,
        );
    }
    if weapon {
        table_text(
            ui,
            dps,
            &price.dps.map_or("—".into(), amount),
            Align::Center,
            TEXT,
        );
    }
    let details = |ui: &mut Ui| offer_details(ui, price);
    if !price.description.is_empty() || price.corrupted {
        ui.interact(
            level.union(quality).union(dps),
            response.id.with("info"),
            Sense::hover(),
        )
        .on_hover_ui(details);
    }
    let seller = price.account.as_deref().unwrap_or("—");
    let cell = ui.interact(account, response.id.with("account"), Sense::click());
    table_text(
        ui,
        account.shrink2(vec2(6., 0.)),
        seller,
        Align::Min,
        if cell.hovered() { p.accent } else { TEXT },
    );
    if let Some(name) = &price.account
        && cell
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_ui(|ui| {
                ui.label(bold(name, 14., TEXT));
                ui.label(hint("Нажмите, чтобы скопировать аккаунт"));
                if !price.description.is_empty() || price.corrupted {
                    ui.separator();
                    details(ui);
                }
            })
            .clicked()
    {
        ui.ctx().copy_text(name.clone());
    }
    if let Some(indexed) = price.indexed {
        let (age, delay) = listings::age(indexed, now);
        ui.ctx().request_repaint_after(delay);
        table_text(ui, time, &age, Align::Max, Color32::from_rgb(188, 192, 209));
        ui.interact(time, response.id.with("time"), Sense::hover())
            .on_hover_text(
                indexed
                    .with_timezone(&chrono::Local)
                    .format("%d.%m.%Y в %H:%M:%S (UTC%:z)")
                    .to_string(),
            );
    } else {
        table_text(ui, time, "—", Align::Max, MUTED);
    }
}

fn offer_details(ui: &mut Ui, price: &listings::Price) {
    ui.spacing_mut().item_spacing.y = 1.;
    for (line, source) in &price.description {
        if let Some(source) = source {
            ui.colored_label(
                filters::source_color(*source),
                format!("{line} ({})", source.name()),
            );
        } else {
            ui.label(line);
        }
    }
    if price.corrupted {
        ui.label(bold("Corrupted", 14., filters::CORRUPTED));
    }
}

impl eframe::App for Checker {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.; 4]
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.events();
        if self.quitting {
            return;
        }
        if self.start_hidden {
            if ctx.cumulative_frame_nr() == 0 {
                ctx.request_repaint();
                return;
            }
            self.start_hidden = false;
            self.window.hide();
            return;
        }
        let focused = ctx.input(|i| i.focused);
        let close = ctx.input(|i| i.viewport().close_requested());
        if close {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
        if close
            || (!egui::Popup::is_any_open(ctx) && ctx.input(|i| i.key_pressed(egui::Key::Escape)))
            || (self.was_focused && !focused && self.item.is_some())
        {
            self.clear_item();
            self.window.hide();
            self.was_focused = false;
            return;
        }
        self.was_focused = focused;
        if !self.update_check.installing()
            && !ctx.wants_keyboard_input()
            && let Some(text) = ctx.input(|i| {
                i.events.iter().find_map(|e| {
                    if let egui::Event::Paste(text) = e {
                        Some(text.clone())
                    } else {
                        None
                    }
                })
            })
        {
            self.inspect(&text);
        }
        let mut p = self.draft.theme.palette();
        if self.item.is_some() {
            // Blend only the background layers; keep text, icons and controls crisp.
            p.bg = p.bg.gamma_multiply(0.79);
            p.card = p.card.gamma_multiply(0.83);
            p.active = p.active.gamma_multiply(0.94);
        }
        let title = egui::TopBottomPanel::top("title")
            .frame(
                egui::Frame::new()
                    .fill(p.bg)
                    .inner_margin(if self.item.is_some() {
                        egui::Margin::symmetric(14, 5)
                    } else {
                        egui::Margin::same(12)
                    }),
            )
            .show(ctx, |ui| self.title(ui, p));
        let scale = ctx.pixels_per_point();
        let caption = (
            (title.inner * scale).round() as u16,
            (title.response.rect.bottom() * scale).round() as u16,
        );
        if self.caption != caption && self.window.set_caption(caption.0, caption.1) {
            self.caption = caption;
        }
        if self.item.is_none() && !self.choosing_league && !self.update_check.installing() {
            egui::TopBottomPanel::bottom("footer")
                .frame(egui::Frame::new().fill(p.bg).inner_margin(16))
                .show(ctx, |ui| self.settings_footer(ui, p));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin {
                left: 16,
                right: 16,
                top: 4,
                bottom: 12,
            }))
            .show(ctx, |ui| {
                if self.update_check.installing() {
                    ui.vertical_centered(|ui| {
                        ui.add_space(95.);
                        ui.image((self.logo.id(), vec2(116., 116.)));
                        ui.add_space(16.);
                        ui.spinner();
                        ui.label(bold("Загружаем обновление…", 19., TEXT));
                        ui.label(hint("Установщик обновит программу и запустит её снова"));
                    });
                } else if self.choosing_league {
                    egui::ScrollArea::vertical()
                        .id_salt("welcome")
                        .auto_shrink(false)
                        .show(ui, |ui| self.welcome(ui, p));
                } else if self.item.is_some() {
                    self.item_ui(ui, p);
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt("settings")
                        .auto_shrink(false)
                        .show(ui, |ui| self.settings_ui(ui, p));
                }
            });
    }
}
