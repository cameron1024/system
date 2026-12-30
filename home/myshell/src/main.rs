mod animated_icon;
mod backdrop;
mod bar;
mod bar_module;
mod battery_indicator;
mod blur;
mod caffeine;
mod collapse;
mod command;
mod data_source;
mod desktop_entry;
mod fade;
mod icon_theme;
mod launcher;
mod liquid;
mod niri;
mod notifications;
mod outside_click;
mod popup;
mod power_history;
mod profile_icon;
mod reveal;
mod scaled;
mod shell;
mod shortcuts;
mod store;
mod theme;
mod tooltip;
mod tray;
mod volume_button;
mod wayland;
mod wifi_password;

use futures::StreamExt;
use futures::channel::mpsc;
use gpui::App;
use gpui::AppContext;

use crate::shell::Shell;
use crate::store::Database;

fn main() {
    gpui_platform::application()
        .with_quit_mode(gpui::QuitMode::Explicit)
        .run(|cx: &mut App| {
            let (sender, mut commands) = mpsc::unbounded();
            let database = cx.background_executor().spawn(async { Database::open() });
            cx.spawn(async move |cx| {
                // Wayland output announcements arrive after the application startup callback.
                // Wait only during startup; there is no ongoing display polling.
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
                while cx.update(|cx| cx.displays().is_empty()) {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "no Wayland outputs discovered"
                    );
                    async_io::Timer::after(std::time::Duration::from_millis(10)).await;
                }
                let database = database.await;
                let shell = cx.new(|cx| Shell::new(database, cx));
                let popup_mode = std::env::var("MYSHELL_POPUP").as_deref() == Ok("1");
                if !popup_mode {
                    shell.update(cx, |shell, cx| shell.show_bars(cx));
                }

                // Retain the connection and shell for the entire application lifetime.
                let _connection = match shortcuts::listen(sender).await {
                    Ok(connection) => Some(connection),
                    Err(error) => {
                        eprintln!("global shortcuts unavailable: {error}");
                        None
                    }
                };
                while let Some(command) = commands.next().await {
                    shell.update(cx, |shell, cx| shell.command(command, cx));
                }
            })
            .detach();
        });
}
