#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod item;
mod listings;
mod market;
mod platform;
mod scout;
mod startup;
mod theme;
mod trade;
mod tray;
mod ui;
mod update;

fn main() {
    let mut args = std::env::args().skip(1);
    let first = args.next();
    if first.as_deref() == Some("--updated")
        && let Some(pid) = args.next().and_then(|a| a.parse().ok())
    {
        update::after_restart(pid);
    }
    let Some(_instance) = platform::Instance::acquire() else {
        platform::message(
            "Reactive PoE2 Checker уже запущен. Откройте настройки через значок в трее.",
        );
        return;
    };
    let settings = config::Settings::load();
    let demo = first.as_deref() == Some("--demo");
    let show = demo || !matches!(&settings, Ok(Some(s)) if s.has_league());
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_icon(eframe::egui::IconData {
                rgba: tray::icon(),
                width: 64,
                height: 64,
            })
            .with_taskbar(false)
            .with_decorations(false)
            .with_always_on_top()
            .with_active(show)
            .with_inner_size([478., 684.])
            .with_min_inner_size([450., 460.]),
        centered: true,
        ..Default::default()
    };
    if let Err(e) = run(options, settings, demo) {
        platform::message(&format!("Не удалось открыть интерфейс: {e}"));
    }
}

fn run(
    options: eframe::NativeOptions,
    settings: Result<Option<config::Settings>, String>,
    demo: bool,
) -> Result<(), String> {
    use eframe::EframePumpStatus;
    use winit::event_loop::{ControlFlow, EventLoop};

    let mut events = EventLoop::with_user_event()
        .build()
        .map_err(|e| e.to_string())?;
    let mut initialized = false;
    let mut app = eframe::create_native(
        "Reactive PoE2 Checker",
        options,
        Box::new(|cc| {
            let checker = ui::Checker::new(cc, settings, demo)?;
            initialized = true;
            Ok(Box::new(checker))
        }),
        &events,
    );
    loop {
        match app.pump_eframe_app(&mut events, None) {
            // Windows wakes the loop for WM_PAINT on visible windows. Hidden
            // windows get no such message, so polling for it would spin forever.
            EframePumpStatus::Continue(ControlFlow::Poll) => {
                events.set_control_flow(ControlFlow::Wait)
            }
            EframePumpStatus::Continue(_) => {}
            EframePumpStatus::Exit(code) => {
                drop(app);
                return if initialized && code == 0 {
                    Ok(())
                } else {
                    Err("Проверьте поддержку OpenGL и доступность системного трея".into())
                };
            }
        }
    }
}
