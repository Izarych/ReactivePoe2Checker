use crate::{
    config::{Binding, Corner, Currency, Settings, Theme, TradeMode},
    item::{Badge, Item, Parser, Stat},
    listings::{self, Request, Search, Sort, State},
    market::{Estimate, Market},
    platform::{self, Action, Bindings, Window},
    scout::{Event, Key, League, Scout},
    startup,
    theme::{self, CurrencyIcons, GOLD, MUTED, Palette, TEXT, bold, button, card, currency, hint},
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

enum UpdateCheck {
    Idle,
    Background,
    Manual,
    Current(Instant),
    Failed(String),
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
    exact_base: bool,
    error: Option<String>,
    start_hidden: bool,
    choosing_league: bool,
    quitting: bool,
    was_focused: bool,
    update_check: UpdateCheck,
    installing: bool,
    release: Option<update::Release>,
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
            exact_base: true,
            error,
            start_hidden,
            choosing_league,
            quitting: false,
            was_focused: false,
            update_check: UpdateCheck::Background,
            installing: false,
            release: None,
        };
        update::check(app.window.clone());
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
        self.window.dismiss_on_outside_click(false);
        self.search.reset();
        self.item = None;
        self.quote = None;
        self.estimate = None;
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
                self.exact_base = true;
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
                self.exact_base,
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
                Action::Checked(result) => {
                    let manual = matches!(self.update_check, UpdateCheck::Manual);
                    self.update_check = match result {
                        Ok(Some(release)) => {
                            self.release = Some(release);
                            UpdateCheck::Idle
                        }
                        Ok(None) if manual => {
                            UpdateCheck::Current(Instant::now() + Duration::from_secs(4))
                        }
                        Err(e) if manual => UpdateCheck::Failed(e),
                        _ => UpdateCheck::Idle,
                    };
                    continue;
                }
                Action::Downloaded(result) => {
                    self.installing = false;
                    match result.and_then(|ready| ready.install().map_err(|e| e.to_string())) {
                        Ok(()) => {
                            self.quitting = true;
                            self.window.ctx.send_viewport_cmd(ViewportCommand::Close);
                            return;
                        }
                        Err(e) => self.error = Some(format!("Не удалось обновить приложение: {e}")),
                    }
                    continue;
                }
                _ => {}
            }
            if self.installing && !matches!(action, Action::Quit) {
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
                Action::Settings => {
                    self.window.position(None);
                    self.clear_item();
                    self.error = None;
                }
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
                Action::Checked(_) | Action::Downloaded(_) => unreachable!(),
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
        self.search.update();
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
            ui.image((self.logo.id(), vec2(34., 34.)));
            ui.label(bold("Reactive", 19., TEXT));
            ui.label(bold("POE 2", 11., p.accent));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let close = ui.add(egui::Button::new(RichText::new("×").size(20.)).frame(false))
                    .on_hover_text("Скрыть · Esc");
                if close.clicked() {
                    self.clear_item();
                    self.window.hide();
                }
                if self.item.is_some() {
                    let label = if self.release.is_some() { "Настройки · Обновление" } else { "Настройки" };
                    let settings = ui.button(label);
                    if settings.clicked() {
                        self.clear_item();
                        self.window.position(None);
                    }
                    settings.rect.left()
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
        if let Some(release) = self.release.clone() {
            card(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(bold(
                        format!("Доступна версия {}", release.version),
                        16.,
                        p.accent,
                    ));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, p, "Обновить", 112.) && self.persist() {
                            self.installing = true;
                            update::download(self.window.clone(), release.clone());
                        }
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
                currency(ui, &mut self.draft.currency, ui.available_width());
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
            if self.release.is_none() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (label, enabled) = match self.update_check {
                        UpdateCheck::Background => ("Проверить обновления", false),
                        UpdateCheck::Manual => ("Проверяем…", false),
                        UpdateCheck::Current(until) if until > Instant::now() => {
                            ui.ctx().request_repaint_after(
                                until.saturating_duration_since(Instant::now()),
                            );
                            ("Обновлений нет", false)
                        }
                        _ => ("Проверить обновления", true),
                    };
                    let check = egui::Button::new(label).min_size(vec2(172., 31.));
                    if ui.add_enabled(enabled, check).clicked() {
                        self.update_check = UpdateCheck::Manual;
                        update::check(self.window.clone());
                    }
                });
            }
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
        let mut prefix = "≈";
        let (price, tip) = if let State::Done(rows) = &self.search.state
            && let Some(median) = rows.median_exalted()
        {
            (
                median,
                format!("Медиана цен · объявлений: {}", rows.prices.len()),
            )
        } else if let Some(Ok(value)) = &self.quote {
            (*value, "Цена за единицу, без поправки на роллы".into())
        } else if let Some(q) = &self.estimate {
            (
                q.median,
                format!(
                    "Медиана по категории · {} похожих · {}\n{}",
                    q.prices.len(),
                    q.date,
                    if q.approximate {
                        "По близким значениям доступных свойств. На Trade минимумы точные."
                    } else {
                        "Точная база и осквернение применяются в поиске."
                    }
                ),
            )
        } else if let State::Done(rows) = &self.search.state
            && let Some(lowest) = rows.lowest_exalted()
        {
            prefix = "от";
            (
                lowest,
                "Самая низкая цена среди показанных предложений".into(),
            )
        } else if matches!(self.search.state, State::Loading)
            || (item.scout.is_some() && self.quote.is_none() && self.league_error.is_none())
        {
            ui.spinner();
            return;
        } else {
            ui.label(hint("Нет оценки"));
            return;
        };
        let text = if let Some(rate) = div.filter(|d| *d > 0. && price >= *d) {
            format!("{prefix} {:.2} div", price / rate)
        } else {
            format!("{prefix} {price:.2} ex")
        };
        ui.label(bold(text, 20., p.accent))
            .on_hover_text(format!("{price:.2} ex\n{tip}"));
    }

    fn item_ui(&mut self, ui: &mut Ui, p: Palette) {
        let item = self.item.as_ref().unwrap();
        let name_color = match item.rarity.as_str() {
            "Unique" => Color32::from_rgb(242, 154, 87),
            "Rare" => GOLD,
            "Magic" => Color32::from_rgb(151, 165, 255),
            _ => TEXT,
        };
        card(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let width = ui.available_width() - 155.;
                ui.allocate_ui_with_layout(
                    vec2(width, 28.),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_width(width);
                        ui.add(egui::Label::new(bold(&item.title, 20., name_color)).truncate())
                            .on_hover_text(&item.original);
                    },
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.preview(ui, item, p)
                });
            });
            ui.horizontal(|ui| {
                ui.label(hint(&item.base));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = ui.label(hint(self.league()));
                    if item.rarity == "Rare"
                        && let Some(date) = self.market.date(self.league())
                    {
                        label.on_hover_text(format!("Локальная база StashSage · {date}"));
                    }
                });
            });
        });
        let item = self.item.as_mut().unwrap();
        let mut stats_changed = false;
        let mut filters_changed = false;
        let mut relax = false;
        let mut run = false;
        ui.horizontal(|ui| {
            ui.label(bold("Свойства", 15., TEXT));
            if ui
                .small_button("Авто")
                .on_hover_text("Сбросить минимумы, выбрать важные свойства и запустить поиск")
                .clicked()
            {
                item.select_best();
                stats_changed = true;
                run = true;
            }
            if ui.small_button("Снять все").clicked() {
                item.stats.iter_mut().for_each(|s| s.selected = false);
                stats_changed = true;
            }
            if item.category.is_some() {
                let label = if self.exact_base {
                    "Точная база"
                } else {
                    "Весь класс"
                };
                if ui
                    .small_button(label)
                    .on_hover_text("Переключить поиск между базой и классом предмета")
                    .clicked()
                {
                    self.exact_base = !self.exact_base;
                    filters_changed = true;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(hint("Минимум"));
                if !item.unmatched.is_empty() {
                    ui.add(
                        egui::Label::new(hint(format!("Вне фильтров: {}", item.unmatched.len())))
                            .truncate(),
                    )
                    .on_hover_text(item.unmatched.join("\n"));
                }
            });
        });
        let max_height = (ui.available_height() - 260.).max(76.);
        egui::ScrollArea::vertical()
            .id_salt(("stats", &item.title))
            .max_height(max_height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let compact = item.stats.len() > 7;
                let badges = item
                    .stats
                    .iter()
                    .any(|s| s.rating.is_some_and(|r| r.badge != Badge::None));
                ui.spacing_mut().item_spacing.y = if compact { 1. } else { 3. };
                ui.spacing_mut().interact_size.y = 20.;
                ui.spacing_mut().button_padding.y = if compact { 0. } else { 2. };
                for (i, stat) in item.stats.iter_mut().enumerate() {
                    ui.push_id(i, |ui| {
                        stats_changed |= stat_row(ui, stat, p, compact, badges);
                    });
                }
                if item.stats.is_empty() {
                    ui.label(hint("Поиск по названию"));
                }
            });
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding.x = 6.;
            ui.spacing_mut().item_spacing.x = 6.;
            ui.spacing_mut().interact_size.y = 31.;
            let width = (ui.available_width() - 6.) * 0.53;
            filters_changed |= theme::trade_mode(ui, &mut self.trade_mode, width);
            filters_changed |= currency(ui, &mut self.currency, ui.available_width());
        });
        let mut open = false;
        let mut copy = false;
        ui.horizontal(|ui| {
            let width = ui.available_width();
            let loading = matches!(self.search.state, State::Loading);
            let can_relax = item.stats.iter().any(|s| s.selected && s.min.is_some());
            ui.add_enabled_ui(!loading && can_relax, |ui| {
                relax = ui
                    .add_sized([70., 35.], egui::Button::new(bold("−10%", 14., p.accent)))
                    .on_hover_text("Снизить минимумы выбранных свойств на 10% и сразу искать")
                    .clicked();
            });
            ui.add_enabled_ui(!loading, |ui| {
                run |= button(ui, p, "Поиск", width - 256.);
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
        ui.separator();
        let previous_sort = self.sort;
        listings_ui(
            ui,
            p,
            &self.search.state,
            &mut self.currency_icons,
            &mut self.sort,
        );
        run |= previous_sort != self.sort;
        if run || open || copy {
            let request = self.request();
            if open || copy {
                let url = match &self.search.state {
                    State::Done(rows) => trade::result_link(&request.league, &rows.id),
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

fn stat_row(ui: &mut Ui, stat: &mut Stat, p: Palette, compact: bool, badges: bool) -> bool {
    let mut changed = false;
    let height = if compact { 20. } else { 23. };
    let fill = if stat.selected { p.active } else { p.card };
    let color = if stat.selected { TEXT } else { MUTED };
    egui::Frame::new()
        .fill(fill)
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(3, if compact { 2 } else { 3 }))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let width = ui.available_width() - 74.;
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
                let offset = if badges { 30. } else { 10. };
                if let Some(rating) = stat.rating {
                    draw_badge(ui, rect.left_center() + vec2(16., 0.), rating.badge);
                }
                let tier_width = if let Some(tier) = stat.tier {
                    ui.painter().text(
                        rect.right_center() - vec2(3., 0.),
                        egui::Align2::RIGHT_CENTER,
                        format!("T{tier}"),
                        egui::FontId::proportional(13.),
                        if tier == 1 { GOLD } else { MUTED },
                    );
                    29.
                } else {
                    0.
                };
                let job = egui::text::LayoutJob {
                    wrap: egui::text::TextWrapping::truncate_at_width(
                        rect.width() - offset - tier_width - 2.,
                    ),
                    ..egui::text::LayoutJob::simple_singleline(
                        stat.label.clone(),
                        egui::FontId::proportional(14.),
                        color,
                    )
                };
                let line = ui.painter().layout_job(job);
                ui.painter().galley(
                    rect.left_center() + vec2(offset, -line.size().y / 2.),
                    line,
                    color,
                );
                if response
                    .on_hover_ui(|ui| {
                        ui.label(&stat.label);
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
                    })
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    stat.selected = !stat.selected;
                    changed = true;
                }
                if let Some(min) = &mut stat.min {
                    ui.visuals_mut().widgets.inactive.weak_bg_fill = p.bg;
                    ui.visuals_mut().override_text_color =
                        Some(if stat.selected { p.accent } else { MUTED });
                    let field = egui::DragValue::new(min)
                        .range(-1e8..=1e8)
                        .speed(1.)
                        .max_decimals(2);
                    if ui.add_sized([65., height], field).changed() {
                        stat.selected = true;
                        changed = true;
                    }
                }
            });
        });
    changed
}

fn listing_time(ui: &mut Ui, price: &listings::Price, now: chrono::DateTime<chrono::Utc>) {
    let Some(indexed) = price.indexed else {
        ui.label(hint("—"));
        return;
    };
    let (label, delay) = listings::age(indexed, now);
    ui.ctx().request_repaint_after(delay);
    ui.label(RichText::new(label).size(14.).color(MUTED))
        .on_hover_ui(|ui| {
            let local = indexed.with_timezone(&chrono::Local);
            ui.label(local.format("%d.%m.%Y в %H:%M:%S (UTC%:z)").to_string());
        });
}

fn listings_ui(
    ui: &mut Ui,
    p: Palette,
    state: &State,
    icons: &mut Option<CurrencyIcons>,
    sort: &mut Sort,
) {
    match state {
        State::Idle => {}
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
            ui.horizontal(|ui| {
                ui.label(bold("Предложения", 15., TEXT));
                ui.label(hint(format!("{} из {}", rows.prices.len(), rows.total)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    for (order, label, tip) in [
                        (Sort::Newest, "По времени", "Сначала новые"),
                        (Sort::Cheapest, "По цене", "Сначала дешёвые"),
                    ] {
                        let button = egui::Button::new(label).small().selected(*sort == order);
                        if ui.add(button).on_hover_text(tip).clicked() {
                            *sort = order;
                        }
                    }
                });
            });
            if rows.prices.is_empty() {
                ui.label(hint("Нет предложений с ценой"));
                return;
            }
            let icons = icons.get_or_insert_with(|| CurrencyIcons::new(ui.ctx()));
            let now = chrono::Utc::now();
            egui::ScrollArea::vertical()
                .id_salt("listings")
                .auto_shrink(false)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(5., 1.);
                    ui.spacing_mut().interact_size.y = 27.;
                    for (i, price) in rows.prices.iter().enumerate() {
                        egui::Frame::new()
                            .fill(if i % 2 == 0 { p.card } else { p.bg })
                            .inner_margin(egui::Margin::symmetric(7, 2))
                            .corner_radius(4)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    icons.price(ui, price, p.accent);
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        listing_time(ui, price, now);
                                    });
                                });
                            });
                    }
                });
        }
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
            || ctx.input(|i| i.key_pressed(egui::Key::Escape))
            || (self.was_focused && !focused && self.item.is_some())
        {
            self.clear_item();
            self.window.hide();
            self.was_focused = false;
            return;
        }
        self.was_focused = focused;
        if !self.installing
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
            p.bg = p.bg.gamma_multiply(0.65);
            p.card = p.card.gamma_multiply(0.45);
            p.active = p.active.gamma_multiply(0.72);
        }
        let title = egui::TopBottomPanel::top("title")
            .frame(egui::Frame::new().fill(p.bg).inner_margin(12))
            .show(ctx, |ui| self.title(ui, p));
        let scale = ctx.pixels_per_point();
        let caption = (
            (title.inner * scale).round() as u16,
            (title.response.rect.bottom() * scale).round() as u16,
        );
        if self.caption != caption && self.window.set_caption(caption.0, caption.1) {
            self.caption = caption;
        }
        if self.item.is_none() && !self.choosing_league && !self.installing {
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
                if self.installing {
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
