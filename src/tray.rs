use crate::platform::{Action, Window};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};

pub fn icon() -> Vec<u8> {
    include_bytes!("../assets/mark.rgba").to_vec()
}

pub fn create(window: Window) -> Result<TrayIcon, Box<dyn std::error::Error + Send + Sync>> {
    let menu = Menu::new();
    let settings = MenuItem::new("Настройки", true, None);
    let example = MenuItem::new("Пример прайс-чека", true, None);
    let quit = MenuItem::new("Выход", true, None);
    menu.append_items(&[&settings, &example, &quit])?;
    let (settings, example, quit) = (
        settings.id().clone(),
        example.id().clone(),
        quit.id().clone(),
    );
    let sender = window.clone();
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        if event.id == settings {
            sender.send(Action::Settings);
        }
        if event.id == example {
            sender.send(Action::Text(include_str!("../examples/ring.txt").into()));
        }
        if event.id == quit {
            sender.send(Action::Quit);
        }
    }));
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if matches!(
            event,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
        ) {
            window.send(Action::Settings);
        }
    }));
    Ok(TrayIconBuilder::new()
        .with_tooltip("Reactive PoE2 Checker")
        .with_icon(Icon::from_rgba(icon(), 64, 64)?)
        .with_menu_on_left_click(false)
        .with_menu(Box::new(menu))
        .build()?)
}
