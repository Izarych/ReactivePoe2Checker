use super::*;
use egui::{
    Event, Modifiers,
    PointerButton::{Primary, Secondary},
    RawInput,
};

fn click_events(
    output: &egui::FullOutput,
    label: &str,
    button: egui::PointerButton,
    nth: usize,
) -> [Vec<Event>; 2] {
    let pos = output
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t)
                if t.galley.text() == label
                    || (matches!(label, "Моды" | "Σ Суммы")
                        && t.galley.text().starts_with(label)) =>
            {
                Some(t.pos + t.galley.size() / 2.)
            }
            _ => None,
        })
        .nth(nth)
        .unwrap_or_else(|| panic!("Missing control: {label}"));
    let pointer = |pressed| Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    };
    [
        vec![Event::PointerMoved(pos), pointer(true)],
        vec![pointer(false)],
    ]
}

#[test]
fn checking_again_replaces_the_offer_and_clears_stale_updates() {
    let ctx = egui::Context::default();
    let recheck = |state: &mut UpdateCheck| {
        let frame = |state: &mut UpdateCheck, events| {
            let mut requested = false;
            let input = RawInput {
                events,
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    requested |= state.check_button(ui);
                });
            });
            (output, requested)
        };
        let (output, _) = frame(state, vec![]);
        let [down, up] = click_events(&output, "Проверить обновления", Primary, 0);
        frame(state, down);
        assert!(frame(state, up).1);
        assert!(matches!(state, UpdateCheck::Manual));
    };

    let mut state = UpdateCheck::Background;
    state.finish(Ok(Some(update::tests::release("v0.2.1"))));
    recheck(&mut state);
    state.finish(Ok(Some(update::tests::release("v0.3.1"))));
    assert!(
        matches!(&state, UpdateCheck::Available(r) if r.version == semver::Version::new(0, 3, 1))
    );
    recheck(&mut state);
    state.finish(Err("offline".into()));
    assert!(matches!(state, UpdateCheck::Failed(_)));
    recheck(&mut state);
    state.finish(Ok(None));
    assert!(matches!(state, UpdateCheck::Current(_)));
}

fn one_divine() -> listings::Price {
    serde_json::from_str(r#"{"amount":1,"currency":"divine"}"#).unwrap()
}

#[test]
fn comparison_pages_select_and_copy_sellers_without_changing_filters() {
    let ctx = egui::Context::default();
    theme::fonts(&ctx);
    Theme::Jade.apply(&ctx);
    let p = Theme::Jade.palette();
    let item = Parser::default()
        .parse(include_str!("../../examples/chronal-sceptre.txt"))
        .unwrap();
    let details = listings::Details::from_trade(&serde_json::json!({
        "baseType":"Chronal Sceptre",
        "properties":[{"type":25,"values":[["149",1]]}],
        "explicitMods":[{"hash":"stat.explicit.stat_3984865854","description":"49% increased [Spirit]"}],
        "grantedSkills":[{"hash":"stat.skill.transience","values":[["Level 20 Transience",25]]}]
    }));
    let prices = (0..5)
        .map(|i| listings::Price {
            account: Some(format!("Seller{i}")),
            amount: 41. + i as f64,
            details: details.clone(),
            ..one_divine()
        })
        .collect();
    let state = State::Done(listings::Results {
        id: "test".into(),
        total: 5,
        prices,
        divine_rate: None,
    });
    let mut icons = None;
    let mut view = None::<comparison::Comparison>;
    let mut sort = Sort::default();
    let mut listed = 0;
    let mut frame = |events| {
        ctx.run(
            RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(450., 640.),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.set_width(418.);
                    if let Some(comp) = &mut view {
                        let State::Done(rows) = &state else {
                            unreachable!()
                        };
                        if matches!(
                            comp.show(ui, p, &item, rows, icons.as_ref().unwrap()),
                            comparison::Action::Back
                        ) {
                            view = None;
                        }
                    } else if listings_ui(ui, p, &state, &mut icons, &mut sort, Some(&mut listed)) {
                        view = Some(Default::default());
                    }
                });
            },
        )
    };
    let mut click = |label| {
        let out = frame(vec![]);
        let [down, up] = click_events(&out, label, Primary, 0);
        frame(down);
        (frame(up), frame(vec![]))
    };
    let (_, out) = click("Сравнить");
    for label in ["1–4 из 5", "Transience", "20", "149", "49%", "Seller0"] {
        assert!(
            out.shapes
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==label)),
            "{label}"
        );
    }
    click("43");
    for (seller, next) in [
        ("Seller2", "→"),
        ("Seller4", "←"),
        ("Seller0", "← К фильтрам"),
    ] {
        assert!(
            click(seller)
                .0
                .platform_output
                .commands
                .iter()
                .any(|c| matches!(c,egui::OutputCommand::CopyText(name) if name==seller))
        );
        click(next);
    }
    click("Сравнить");
}

#[test]
fn divine_display_uses_the_same_rate_as_the_listings() {
    let rate = 372.5405;
    let mut rows = listings::Results {
        id: String::new(),
        total: 3,
        prices: vec![one_divine()],
        divine_rate: None,
    };
    assert_eq!(listing_price(&rows, false), None);
    assert_eq!(listing_price(&rows, true), Some(("от 1 div".into(), None)));
    rows.prices.extend([one_divine(), one_divine()]);
    assert_eq!(listing_price(&rows, false), Some(("≈ 1 div".into(), None)));
    rows.divine_rate = Some(rate);
    rows.prices[0].currency = "exalted".into();
    rows.prices[0].amount = 300.;
    rows.prices[0].exalted = Some(300.);
    rows.prices[1].exalted = Some(rate);
    rows.prices[2].exalted = Some(rate);
    assert_eq!(
        listing_price(&rows, false),
        Some(("≈ 1 div".into(), Some(rate)))
    );
    assert_eq!(price_text(372., Some(rate), false).0, "≈ 1 div");
    assert_eq!(price_text(22.5, Some(rate), false).0, "≈ 22.5 ex");
    assert_eq!(price_text(372., None, false).0, "≈ 372 ex");
}

// Drive egui directly. No native windows, hooks, Trade requests or clipboard access.
#[test]
fn base_parameters_are_separate_from_modifiers_and_editable() {
    let ctx = egui::Context::default();
    theme::fonts(&ctx);
    Theme::Amethyst.apply(&ctx);
    let mut item = Parser::default()
        .parse(include_str!("../../examples/chronal-sceptre.txt"))
        .unwrap();
    let mut sections = filters::Sections::default();
    let mut frame = |events| {
        let out = ctx.run(
            RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(450., 684.),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.set_width(418.);
                    filters::properties(ui, &mut item, Theme::Amethyst.palette(), &mut sections);
                });
            },
        );
        let query = trade::query(
            &item,
            &trade::Filters::default(),
            Currency::default(),
            TradeMode::default(),
        );
        (out, query)
    };
    let (out, original) = frame(vec![]);
    let y = |label: &str| {
        out.shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos.y),
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing label: {label}"))
    };
    assert!(y("База") < y("iLvl"));
    assert_eq!(y("iLvl"), y("Качество"));
    assert_eq!(y("Гнёзда"), y("Spirit"));
    assert!(y("≥137") < y("Моды  0/4"));
    assert!(y("Моды  0/4") < y("37% increased Spirit"));
    let [down, up] = click_events(&out, "База", Primary, 0);
    frame(down);
    assert_eq!(frame(up).1, original);
    let (folded, query) = frame(vec![]);
    assert_eq!(query, original);
    assert!(
        !folded
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Spirit"))
    );
    assert!(
        folded
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "4/6"))
    );
    let mut click = |label, button| {
        frame(vec![]);
        let [down, up] = click_events(&frame(vec![]).0, label, button, 0);
        frame(down);
        frame(up).1
    };
    assert_eq!(click("База", Primary), original);
    for label in [
        "iLvl",
        "Гнёзда",
        "Треб. ур.",
        "Качество",
        "Grants Skill: Level ≥19 Transience",
    ] {
        assert_ne!(click(label, Primary), original, "{label}");
        assert_eq!(
            click(
                if label.starts_with("Grants") {
                    "Grants Skill: Level 19 Transience"
                } else {
                    label
                },
                Primary
            ),
            original
        );
    }
    let off = click("≥137", Primary);
    assert!(off["filters"]["equipment_filters"]["filters"]["spirit"].is_null());
    assert_eq!(off["stats"], original["stats"]);
    assert_eq!(click("Spirit", Primary), original);
    click("Spirit", Secondary);
    let exact = click("Задать", Primary);
    assert_eq!(
        exact["filters"]["equipment_filters"]["filters"]["spirit"],
        serde_json::json!({"min":137., "max":137.})
    );
    click("Готово", Primary);
    let both = click("37% increased Spirit", Primary);
    assert_eq!(both["filters"], exact["filters"]);
    assert_eq!(both["stats"][0]["filters"].as_array().unwrap().len(), 2);
    let cleared = click("Сбросить", Primary);
    assert!(cleared["filters"]["equipment_filters"].is_null());
    assert_eq!(cleared["stats"][0]["filters"].as_array().unwrap().len(), 1);
}

#[test]
fn identical_stat_types_keep_their_own_sections() {
    let ctx = egui::Context::default();
    theme::fonts(&ctx);
    let mut item = Parser::default()
        .parse(
            "Rarity: Rare\nGold Ring\n--------\n+5% to all Elemental Resistances (implicit)\n\
         +34% to Lightning Resistance\n+12% to Lightning Resistance (rune)",
        )
        .unwrap();
    let out = ctx.run(RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            filters::properties(
                ui,
                &mut item,
                Theme::Jade.palette(),
                &mut filters::Sections::default(),
            );
        });
    });
    let labels: Vec<_> = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.text()),
            _ => None,
        })
        .collect();
    let mut iter = labels.iter();
    for label in [
        "Встроенные свойства",
        "+5% to all Elemental Resistances",
        "Руны и чары",
        "+12% to Lightning Resistance (rune)",
        "Модификаторы",
        "+34% to Lightning Resistance",
    ] {
        assert!(
            iter.any(|s| *s == label),
            "Missing or misplaced {label}: {labels:?}"
        );
    }
}

#[test]
fn crafting_and_source_locks_change_only_the_intended_filters() {
    let ctx = egui::Context::default();
    theme::fonts(&ctx);
    Theme::Amethyst.apply(&ctx);
    let p = Theme::Amethyst.palette();
    let mut item = Parser::default()
        .parse(include_str!("../../examples/vaal-mitts-desecrated.txt"))
        .unwrap();
    // Reproduce the three enabled rows regardless of the installed price data.
    for (i, stat) in item.stats.iter_mut().enumerate() {
        stat.selected = matches!(i, 2 | 4 | 5);
    }
    let mut opts = trade::Filters::default();
    let mut sections = filters::Sections::default();
    let mut frame = |events| {
        let out = ctx.run(
            RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(450., 684.),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.scope(|ui| filters::item(ui, &mut item, &mut opts, p));
                    ui.scope(|ui| filters::properties(ui, &mut item, p, &mut sections));
                    filters::modes(ui, &mut item, &mut opts, p);
                });
            },
        );
        (
            out,
            trade::query(&item, &opts, Currency::default(), TradeMode::default()),
        )
    };
    let (out, original) = frame(vec![]);
    let mut click = |label, nth| {
        let [down, up] = click_events(&frame(vec![]).0, label, Primary, nth);
        frame(down);
        frame(up).1
    };
    let labels: Vec<_> = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.text()),
            _ => None,
        })
        .collect();
    assert!(!labels.contains(&"Обычное"));
    assert!(labels.contains(&"18% increased Rarity of Items found"));
    assert!(labels.contains(&"Σ Суммы  0/2"));
    assert_eq!(labels.iter().filter(|&&s| s == "🔓").count(), 4);
    assert_eq!(
        original["stats"][0]["filters"][2]["id"],
        "explicit.stat_3917489142"
    );
    let strict = click("🔓", 3);
    let rows = &strict["stats"][0]["filters"];
    assert_eq!(rows[0]["id"], "explicit.stat_3299347043");
    assert_eq!(rows[1]["id"], "explicit.stat_1671376347");
    assert_eq!(rows[2]["id"], "desecrated.stat_3917489142");
    assert_eq!(rows[2]["value"]["min"], 18.);
    let both = click("🔓", 2);
    assert_eq!(
        both["stats"][0]["filters"][1]["id"],
        "fractured.stat_1671376347"
    );
    assert_eq!(
        both["stats"][0]["filters"][2]["id"],
        "desecrated.stat_3917489142"
    );
    assert_eq!(click("🔒", 0), strict);
    assert_eq!(click("🔒", 0), original);
    assert_eq!(click("Только выбранные", 0), original);
    assert_eq!(click("Только выбранные", 0), original);
    assert_eq!(click("Моды", 0), original);
    assert_eq!(click("Моды", 0), original);
    assert_eq!(
        click("Броня", 0)["filters"]["equipment_filters"]["filters"]["ar"]["min"],
        364.
    );
    assert_eq!(click("Броня", 0), original);
    assert_eq!(click("≥145", 0), original);
    assert_eq!(
        click("Задать", 0)["stats"][0]["filters"][0]["value"]["max"],
        145.
    );
    assert_eq!(click("×", 1), original);
    click("Готово", 0);
    let dex = click("+22 to Dexterity", 0);
    assert_eq!(
        dex["stats"][0]["filters"][1]["id"],
        "explicit.stat_3261801346"
    );
    assert_eq!(click("Σ Суммы", 0), dex);
    let total = click("+22 total to Attributes", 0);
    let mut expected = original.clone();
    expected["stats"][0]["filters"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id":"pseudo.pseudo_total_attributes","value":{"min":22.},"disabled":false
        }));
    assert_eq!(total, expected);
    assert_eq!(click("Моды", 0), total);
    assert_eq!(click("+22 to Dexterity", 0), dex);
    click("Σ Суммы", 0);
    assert_eq!(click("+22 total to Attributes", 0), total);
    click("Моды", 0);
    let locked_dex = click("🔓", 1);
    assert_eq!(
        locked_dex["stats"][0]["filters"][1]["id"],
        "fractured.stat_3261801346"
    );
    assert_eq!(
        locked_dex["stats"][0]["filters"].as_array().unwrap().len(),
        4
    );
    click("Σ Суммы", 0);
    assert_eq!(click("+22 total to Attributes", 0), total);
    let totals = click("+34% total Elemental Resistance", 0);
    let filters = expected["stats"][0]["filters"].as_array_mut().unwrap();
    filters.remove(1);
    filters.push(serde_json::json!({
        "id":"pseudo.pseudo_total_elemental_resistance","value":{"min":34.},"disabled":false
    }));
    assert_eq!(totals, expected);
    click("Моды", 0);
    assert_eq!(click("+34% to Lightning Resistance", 0), total);
    click("Σ Суммы", 0);
    assert_eq!(click("+34% total Elemental Resistance", 0), totals);
    click("Моды", 0);
    let locked_lightning = click("🔓", 1);
    assert_eq!(
        locked_lightning["stats"][0]["filters"][1]["id"],
        "fractured.stat_1671376347"
    );
    assert_eq!(click("🔒", 1), total);
    let craft = click("База для крафта", 0);
    assert_eq!(
        craft["filters"]["equipment_filters"]["filters"]["rune_sockets"]["min"],
        2.
    );
    assert_eq!(
        craft["filters"]["type_filters"]["filters"]["ilvl"]["min"],
        81.
    );
    assert_eq!(craft["stats"][0]["filters"].as_array().unwrap().len(), 3);
    assert!(
        craft["stats"][0]["filters"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["id"].as_str().unwrap().starts_with("fractured."))
    );
    assert!(click("Не осквернено", 0)["filters"]["misc_filters"].is_null());
    let quick = click("Быстрая цена", 0);
    assert!(
        quick["stats"][0]["filters"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["id"].as_str().unwrap().starts_with("explicit."))
    );
    assert!(
        click("Снять все", 0)["stats"][0]["filters"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(click("Авто", 0), quick);
}

#[test]
fn price_check_controls_update_the_query_and_copy_the_seller() {
    let ctx = egui::Context::default();
    theme::fonts(&ctx);
    Theme::Amethyst.apply(&ctx);
    let p = Theme::Amethyst.palette();
    let mut item = Parser::default()
        .parse(include_str!("../../examples/talons.txt"))
        .unwrap();
    let mut filters = trade::Filters::default();
    let mut sections = filters::Sections::default();
    let mut sort = Sort::default();
    let mut icons = None;
    let mut price = one_divine();
    price.account = Some("Firewalk#4429".into());
    let state = State::Done(listings::Results {
        id: "test".into(),
        total: 1,
        prices: vec![price],
        divine_rate: Some(372.5405),
    });
    let mut run = |events| {
        let input = RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(450., 684.),
            )),
            events,
            ..Default::default()
        };
        let out = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                card(p).inner_margin(9).show(ui, |ui| {
                    if filters::heading(ui, &item, &filters) {
                        filters.toggle_base(&item);
                    }
                    filters::item(ui, &mut item, &mut filters, p);
                });
                ui.scope(|ui| filters::properties(ui, &mut item, p, &mut sections));
                filters::modes(ui, &mut item, &mut filters, p);
                listings_ui(
                    ui,
                    p,
                    &state,
                    &mut icons,
                    &mut sort,
                    Some(&mut filters.listed),
                );
            });
        });
        let query = trade::query(&item, &filters, Currency::default(), TradeMode::default());
        (out, query, sort)
    };
    let mut click_nth = |label: &str, button, nth| {
        // A popup needs one layout pass before its labels are painted.
        run(vec![]);
        let (out, _, _) = run(vec![]);
        let [down, up] = click_events(&out, label, button, nth);
        run(down);
        run(up)
    };
    let quality =
        |q: &serde_json::Value| q["filters"]["type_filters"]["filters"]["quality"].clone();
    let zero = serde_json::json!({"min":0., "max":0.});
    assert_eq!(quality(&click_nth("Качество", Primary, 0).1), zero);
    assert!(quality(&click_nth("=0%", Primary, 0).1).is_null());
    // The second pair of −/+ buttons controls quality independently of iLvl.
    assert_eq!(
        quality(&click_nth("+", Primary, 1).1),
        serde_json::json!({"min":1.})
    );
    assert_eq!(quality(&click_nth("−", Primary, 1).1), zero);
    let mut click = |label: &str, button| click_nth(label, button, 0);
    click("Качество", Secondary);
    assert_eq!(
        quality(&click("≥20%", Primary).1),
        serde_json::json!({"min":20.})
    );
    let exact_quality = serde_json::json!({"min":20., "max":20.});
    assert_eq!(quality(&click("Задать", Primary).1), exact_quality);
    click("Готово", Primary);
    let ilvl = |q: &serde_json::Value| q["filters"]["type_filters"]["filters"]["ilvl"].clone();
    assert_eq!(click("Весь класс", Primary).1["type"], "Hardened Bracers");
    assert!(click("Hardened Bracers", Primary).1["type"].is_null());
    assert_eq!(
        click("Hardened Bracers", Primary).1["type"],
        "Hardened Bracers"
    );
    assert_eq!(ilvl(&click("iLvl", Primary).1)["min"], 82.);
    assert!(ilvl(&click("≥82", Primary).1).is_null());
    assert_eq!(ilvl(&click("+", Primary).1)["min"], 83.);
    assert_eq!(ilvl(&click("−", Primary).1)["min"], 82.);
    click("+", Primary);
    click("≥83", Secondary);
    let exact = serde_json::json!({"min": 83., "max": 83.});
    assert_eq!(ilvl(&click("Задать", Primary).1), exact);
    click("Готово", Primary);
    click("Rare", Primary);
    let magic = click("Magic", Primary).1;
    assert_eq!(
        magic["filters"]["type_filters"]["filters"]["rarity"]["option"],
        "magic"
    );
    assert_eq!(ilvl(&magic), exact);
    assert_eq!(quality(&magic), exact_quality);
    assert_eq!(magic["stats"][0]["filters"], serde_json::json!([]));
    assert!(click("Выставлено", Primary).2 == Sort::Newest);
    assert!(click("Цена", Primary).2 == Sort::Cheapest);
    let out = click("Firewalk#4429", Primary).0;
    assert!(
        out.platform_output
            .commands
            .iter()
            .any(|c| matches!(c,egui::OutputCommand::CopyText(t) if t=="Firewalk#4429"))
    );
    click("За всё время", Primary);
    assert_eq!(
        click("За сутки", Primary).1["filters"]["trade_filters"]["filters"]["indexed"]["option"],
        "1day"
    );
}
