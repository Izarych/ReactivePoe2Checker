use super::*;
use egui::{
    Event, Modifiers,
    PointerButton::{Primary, Secondary},
    RawInput,
};

fn one_divine() -> listings::Price {
    serde_json::from_str(r#"{"amount":1,"currency":"divine"}"#).unwrap()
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
fn price_check_controls_update_the_query_and_copy_the_seller() {
    let ctx = egui::Context::default();
    theme::fonts(&ctx);
    Theme::Amethyst.apply(&ctx);
    let p = Theme::Amethyst.palette();
    let mut item = Parser::default()
        .parse(include_str!("../../examples/talons.txt"))
        .unwrap();
    let mut filters = trade::Filters::default();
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
                    filters::item(ui, &mut item, &mut filters, p);
                });
                listings_ui(ui, p, &state, &mut icons, &mut sort, &mut filters.listed);
            });
        });
        let query = trade::query(&item, &filters, Currency::default(), TradeMode::default());
        (out, query, sort)
    };
    let mut click_nth = |label: &str, button, nth| {
        // A popup needs one layout pass before its labels are painted.
        run(vec![]);
        let (out, _, _) = run(vec![]);
        let pos = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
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
        run(vec![Event::PointerMoved(pos), pointer(true)]);
        run(vec![pointer(false)])
    };
    let quality =
        |q: &serde_json::Value| q["filters"]["type_filters"]["filters"]["quality"].clone();
    let zero = serde_json::json!({"min":0., "max":0.});
    assert_eq!(quality(&click_nth("Кач. 0%", Primary, 0).1), zero);
    assert!(quality(&click_nth("Кач. =0%", Primary, 0).1).is_null());
    // The second pair of −/+ buttons controls quality independently of iLvl.
    assert_eq!(
        quality(&click_nth("+", Primary, 1).1),
        serde_json::json!({"min":1.})
    );
    assert_eq!(quality(&click_nth("−", Primary, 1).1), zero);
    let mut click = |label: &str, button| click_nth(label, button, 0);
    click("Кач. =0%", Secondary);
    assert_eq!(
        quality(&click("≥20%", Primary).1),
        serde_json::json!({"min":20.})
    );
    let exact_quality = serde_json::json!({"min":20., "max":20.});
    assert_eq!(quality(&click("Задать", Primary).1), exact_quality);
    click("Готово", Primary);
    let ilvl = |q: &serde_json::Value| q["filters"]["type_filters"]["filters"]["ilvl"].clone();
    assert!(click("Hardened Bracers", Primary).1["type"].is_null());
    assert_eq!(click("Весь класс", Primary).1["type"], "Hardened Bracers");
    assert_eq!(ilvl(&click("iLvl 82", Primary).1)["min"], 82.);
    assert!(ilvl(&click("iLvl ≥82", Primary).1).is_null());
    assert_eq!(ilvl(&click("+", Primary).1)["min"], 83.);
    assert_eq!(ilvl(&click("−", Primary).1)["min"], 82.);
    click("+", Primary);
    click("iLvl ≥83", Secondary);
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
