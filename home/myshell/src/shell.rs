use futures::StreamExt;
use futures::channel::mpsc;
use gpui::AnyWindowHandle;
use gpui::AppContext;
use gpui::Bounds;
use gpui::Context;
use gpui::Entity;
use gpui::IntoElement;
use gpui::Render;
use gpui::Task;
use gpui::Window;
use gpui::WindowBackgroundAppearance;
use gpui::WindowBounds;
use gpui::WindowHandle;
use gpui::WindowKind;
use gpui::WindowOptions;
use gpui::div;
use gpui::layer_shell::Anchor;
use gpui::layer_shell::KeyboardInteractivity;
use gpui::layer_shell::Layer;
use gpui::layer_shell::LayerShellOptions;
use gpui::point;
use gpui::prelude::*;
use gpui::px;
use gpui::size;

use crate::bar::Bar;
use crate::bar::ModuleAction;
use crate::bar::NotificationAction;
use crate::bar::{self};
use crate::bar_module::Module;
use crate::caffeine::Caffeine;
use crate::data_source::Adjustment;
use crate::data_source::Data;
use crate::data_source::battery::Battery;
use crate::data_source::bluetooth::Bluetooth;
use crate::data_source::brightness::Brightness;
use crate::data_source::camera::Camera;
use crate::data_source::clock::Clock;
use crate::data_source::power_profile::PowerProfile;
use crate::data_source::system::System;
use crate::data_source::tray::Tray;
use crate::data_source::volume::Audio;
use crate::data_source::volume::Microphone;
use crate::data_source::volume::Volume;
use crate::data_source::wifi::Wifi;
use crate::launcher::Launcher;
use crate::launcher::Mode;
use crate::notifications::Arrived;
use crate::notifications::DO_NOT_DISTURB_KEY;
use crate::notifications::Notifications;
use crate::popup::Popup;
use crate::popup::View;
use crate::power_history::PowerHistory;
use crate::shortcuts::Command;
use crate::store::Database;

// Keyboard-opened layers have no mouse serial for a Wayland popup grab.
// Map a dimmed click target below the card on each output instead.
// Keeping it separate keeps the animated shader at card size.
pub(super) struct Backdrop {
    shell: gpui::WeakEntity<Shell>,
    dim: crate::reveal::Tween,
}

impl Backdrop {
    pub fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.set_input_region(Some(&[]));
        self.dim.set(0., std::time::Instant::now());
        cx.notify();
    }
}

impl Render for Backdrop {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let shell = self.shell.clone();
        let now = std::time::Instant::now();
        if self.dim.animating(now) {
            window.request_animation_frame();
        }
        div()
            .size_full()
            .bg(gpui::black().opacity(self.dim.value(now)))
            .capture_any_mouse_down(move |_, _, cx| {
                let _ = shell.update(cx, |shell, cx| {
                    if let Some(handle) = shell.popup.take() {
                        let _ = handle.update(cx, Popup::dismiss);
                    }
                });
            })
    }
}

/// Shared by every bar, so each source runs once regardless of the number of displays.
#[derive(Clone)]
pub struct Sources {
    pub clock: Entity<Data<Clock>>,
    pub power: Entity<Data<PowerProfile>>,
    pub history: Entity<PowerHistory>,
    pub system: Entity<Data<System>>,
    pub volume: Entity<Data<Volume>>,
    pub microphone: Entity<Data<Microphone>>,
    pub camera: Entity<Data<Camera>>,
    pub wifi: Entity<Data<Wifi>>,
    pub bluetooth: Entity<Data<Bluetooth>>,
    pub brightness: Entity<Data<Brightness>>,
    pub battery: Entity<Data<Battery>>,
    pub tray: Entity<Data<Tray>>,
    pub caffeine: Entity<Caffeine>,
    pub notifications: Entity<Notifications>,
    pub launcher: Entity<Launcher>,
}

pub struct Shell {
    sources: Sources,
    bars: Vec<WindowHandle<Bar>>,
    popup: Option<WindowHandle<Popup>>,
    level_popup: Option<WindowHandle<Popup>>,
    /// Each bar's display's UUID, which GPUI derives from its Wayland output name.
    bar_displays: Vec<Option<uuid::Uuid>>,
    visible: bool,
    dropdown: bool,
    /// One hide deadline per peeked module. Finished timers linger until replaced or cleared,
    /// which bounds this by the number of modules.
    peek_timers: Vec<(Module, Task<()>)>,

    actions: mpsc::UnboundedSender<ModuleAction>,
    _actions_task: Task<()>,
}

impl Shell {
    pub fn new(database: Database, cx: &mut Context<Self>) -> Self {
        let db = &database;
        let (brightness, brightness_changed) = Brightness::new();
        let clock = cx.new(|cx| Data::new(Clock, db, cx));
        let power = cx.new(|cx| Data::new(PowerProfile, db, cx));
        let battery = cx.new(|cx| Data::new(Battery, db, cx));
        let system = cx.new(|cx| Data::new(System, db, cx));
        let sources = Sources {
            history: cx.new(|cx| PowerHistory::new(&clock, &power, &battery, &system, cx)),
            clock,
            power,
            system,
            volume: cx.new(|cx| Data::new(Audio, db, cx)),
            microphone: cx.new(|cx| Data::new(Audio, db, cx)),
            camera: cx.new(|cx| Data::new(Camera, db, cx)),
            wifi: cx.new(|cx| Data::new(Wifi, db, cx)),
            bluetooth: cx.new(|cx| Data::new(Bluetooth, db, cx)),
            brightness: cx.new(|cx| Data::new(brightness, db, cx)),
            battery,
            tray: cx.new(|cx| Data::new(Tray, db, cx)),
            caffeine: cx.new(|_| Caffeine::default()),
            notifications: cx.new(|cx| {
                let do_not_disturb = (database.persisted(DO_NOT_DISTURB_KEY))
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                Notifications::new(database.store.clone(), database.unread, do_not_disturb, cx)
            }),
            launcher: cx.new(|_| Launcher::new(db)),
        };
        cx.subscribe(
            &sources.notifications,
            |shell, notifications, _: &Arrived, cx| {
                // The toasts also show the bell while the bar is hidden, for exactly as long.
                if !shell.dropdown && !notifications.read(cx).do_not_disturb {
                    for bar in &shell.bars {
                        let _ = bar.update(cx, |bar, _, cx| bar.show_toast(cx));
                    }
                }
            },
        )
        .detach();

        let (actions, mut receiver) = mpsc::unbounded::<ModuleAction>();
        let targets = sources.clone();
        // Apply targets immediately on the UI; Data queues the actual writes in the background.
        let actions_task = cx.spawn(async move |this, cx| {
            while let Some(action) = receiver.next().await {
                match action {
                    ModuleAction::Click(Module::Notifications) => {
                        let _ = this.update(cx, |shell, cx| {
                            if shell.dropdown {
                                shell.set_dropdown(None, cx);
                            } else {
                                shell.on_focused_bar(cx, |shell, bar, cx| {
                                    shell.set_dropdown(Some(bar.into()), cx);
                                });
                            }
                        });
                    }
                    ModuleAction::Notifications(action) => {
                        targets
                            .notifications
                            .update(cx, |notifications, cx| match action {
                                NotificationAction::ToggleShowRead => {
                                    notifications.toggle_show_read(cx)
                                }
                                NotificationAction::LoadMore => notifications.load_more(),
                                // Mark-all-read animates, so the bar applies it directly.
                                NotificationAction::MarkAllRead
                                | NotificationAction::OpenDropdown(_)
                                | NotificationAction::CloseDropdown
                                | NotificationAction::ToggleDoNotDisturb => {}
                            });
                        match action {
                            NotificationAction::OpenDropdown(window) => {
                                let _ = this.update(cx, |shell, cx| {
                                    shell.set_dropdown(Some(window), cx);
                                });
                            }
                            NotificationAction::CloseDropdown => {
                                let _ = this.update(cx, |shell, cx| shell.set_dropdown(None, cx));
                            }
                            NotificationAction::ToggleDoNotDisturb => {
                                let _ =
                                    this.update(cx, |shell, cx| shell.toggle_do_not_disturb(cx));
                            }
                            _ => {}
                        }
                    }
                    ModuleAction::Click(Module::PowerProfile) => {
                        targets.power.update(cx, |data, cx| data.cycle(cx));
                    }
                    ModuleAction::ToggleWifi => {
                        targets.wifi.update(cx, |data, cx| data.toggle_enabled(cx));
                    }
                    ModuleAction::Click(Module::Volume) => {
                        targets.volume.update(cx, |data, cx| data.toggle_mute(cx));
                    }
                    ModuleAction::Click(Module::Microphone) => {
                        targets
                            .microphone
                            .update(cx, |data, cx| data.toggle_mute(cx));
                    }
                    ModuleAction::Adjust(Module::Microphone, change) => {
                        targets
                            .microphone
                            .update(cx, |data, cx| data.change_volume(change, cx));
                    }
                    ModuleAction::Adjust(Module::Volume, change) => {
                        targets
                            .volume
                            .update(cx, |data, cx| data.change_volume(change, cx));
                    }
                    ModuleAction::Click(Module::Caffeine) => {
                        targets
                            .caffeine
                            .update(cx, |caffeine, cx| caffeine.toggle(cx));
                    }
                    ModuleAction::Click(Module::Brightness) => {
                        let changed = brightness_changed.clone();
                        targets
                            .brightness
                            .update(cx, |data, cx| data.cycle_brightness(changed, cx));
                    }
                    ModuleAction::Adjust(Module::Brightness, change) => {
                        let changed = brightness_changed.clone();
                        targets
                            .brightness
                            .update(cx, |data, cx| data.change_brightness(change, changed, cx));
                    }
                    ModuleAction::ToggleLauncher(window) => {
                        let _ =
                            this.update(cx, |shell, cx| shell.toggle_launcher(window, None, cx));
                    }
                    ModuleAction::Click(_) | ModuleAction::Adjust(..) => {}
                }
            }
        });
        Self {
            sources,
            bars: Vec::new(),
            popup: None,
            level_popup: None,
            bar_displays: Vec::new(),
            visible: true,
            dropdown: false,
            peek_timers: Vec::new(),

            actions,
            _actions_task: actions_task,
        }
    }

    pub fn command(&mut self, command: Command, cx: &mut Context<Self>) {
        // niri consumes bound chords before they reach the popup's key listener.
        if matches!(
            command,
            Command::Activate(_)
                | Command::Adjust(..)
                | Command::ToggleLauncher(_)
                | Command::ToggleDoNotDisturb
        ) && let Some(handle) = self.popup
        {
            let _ = handle.update(cx, |popup, _, cx| {
                popup.mod_tap = false;
                if matches!(
                    command,
                    Command::Activate(Module::PowerProfile) | Command::ToggleDoNotDisturb
                ) {
                    popup.center_on_shortcut(cx);
                }
            });
        }
        match command {
            Command::SetPopupVisible(visible) => self.set_popup_visible(visible, cx),
            Command::DismissPopup(reply) => {
                if let Some(handle) = self.popup.take() {
                    let _ = handle.update(cx, Popup::dismiss);
                }
                if let Some(handle) = self.level_popup.take() {
                    let _ = handle.update(cx, Popup::dismiss);
                }
                let _ = reply.send(());
            }
            Command::ToggleBar => {
                self.peek_timers.clear();
                self.visible = !self.visible;
                for bar in &self.bars {
                    let _ = bar.update(cx, |bar, window, cx| {
                        bar.set_visible(self.visible, window, cx);
                    });
                }
            }
            Command::ToggleLauncher(mode) if self.bars.is_empty() => {
                self.open_view(View::Search(mode.unwrap_or(Mode::Auto)), cx)
            }
            Command::Activate(Module::Battery) if self.bars.is_empty() => {
                self.open_view(View::Performance, cx)
            }
            Command::Activate(Module::Clock) if self.bars.is_empty() => {
                self.open_view(View::Clock, cx)
            }
            Command::Activate(Module::Notifications) if self.bars.is_empty() => {
                self.open_view(View::Notifications, cx)
            }
            Command::ToggleLauncher(mode) => self.on_focused_bar(cx, move |shell, bar, cx| {
                shell.toggle_launcher(bar.into(), mode, cx);
            }),
            Command::Menu(menu) => self.on_focused_bar(cx, move |shell, bar, cx| {
                shell.close_launcher_except(bar.into(), cx);
                let _ = bar.update(cx, |bar, _, cx| bar.open_menu(menu, cx));
            }),
            Command::ToggleDoNotDisturb => {
                let mut dismissed = false;
                for bar in &self.bars {
                    dismissed |= bar
                        .update(cx, |bar, _, cx| bar.dismiss_toasts(cx))
                        .unwrap_or(false);
                }
                if !dismissed {
                    self.toggle_do_not_disturb(cx);
                }
            }
            Command::OpenWifi => self.on_focused_bar(cx, |_, bar, cx| {
                let _ = bar.update(cx, |bar, window, cx| bar.open_wifi(window, cx));
            }),
            Command::ToggleWifi => self.act(ModuleAction::ToggleWifi, Module::Wifi, cx),
            Command::Activate(module) => self.act(ModuleAction::Click(module), module, cx),
            Command::Adjust(module, steps) => {
                self.act(
                    ModuleAction::Adjust(module, Adjustment::Steps(steps)),
                    module,
                    cx,
                );
                // The queued adjustment hasn't changed the target yet. Only
                // bounce when the key was pressed at an existing endpoint.
                for handle in [self.popup, self.level_popup].into_iter().flatten() {
                    let _ = handle.update(cx, |popup, _, cx| popup.bump_limit(module, steps, cx));
                }
            }
        }
    }

    /// Turning it on dismisses any toasts.
    fn toggle_do_not_disturb(&mut self, cx: &mut Context<Self>) {
        let notifications = self.sources.notifications.clone();
        notifications.update(cx, |notifications, cx| {
            notifications.toggle_do_not_disturb(cx)
        });
        if notifications.read(cx).do_not_disturb {
            for bar in &self.bars {
                let _ = bar.update(cx, |bar, _, cx| bar.hide_toasts(cx));
            }
        }
        // Shows the new state while the bar is hidden.
        self.peek(Module::Notifications, cx);
    }

    /// Performs the action, briefly showing its module if the bar is hidden. The notifications
    /// module shows itself, with its dropdown.
    fn act(&mut self, action: ModuleAction, module: Module, cx: &mut Context<Self>) {
        let _ = self.actions.unbounded_send(action);
        if self.bars.is_empty()
            && matches!(
                module,
                Module::Volume | Module::Microphone | Module::Brightness
            )
        {
            // The dashboard already displays both levels. Don't cover it or its search field.
            if self
                .popup
                .is_some_and(|handle| handle.read(cx).is_ok_and(Popup::is_open))
            {
                return;
            }
            if let Some(handle) = self.level_popup
                && handle.read(cx).is_ok_and(Popup::is_open)
                && handle
                    .update(cx, |popup, window, cx| popup.show_level(module, window, cx))
                    .is_ok()
            {
                return;
            }
            self.level_popup = self.create_popup(View::Level(module), cx);
            return;
        }
        if module != Module::Notifications {
            self.peek(module, cx);
        }
    }

    /// Runs `f` with the focused display's bar (with niri's focus-follows-mouse, the one with the
    /// pointer). Wayland doesn't say which display is focused, so this asks niri, or else uses the
    /// first.
    fn on_focused_bar(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Self, WindowHandle<Bar>, &mut Context<Self>) + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            // As GPUI derives display UUIDs from output names.
            let focused = (crate::niri::focused_output().await)
                .map(|name| uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_DNS, name.as_bytes()));

            let _ = this.update(cx, |shell, cx| {
                let bar = (shell.bars.iter().zip(&shell.bar_displays))
                    .find(|(_, display)| focused.is_some() && **display == focused)
                    .map(|(bar, _)| bar)
                    .or(shell.bars.first())
                    .copied();
                if let Some(bar) = bar {
                    f(shell, bar, cx);
                }
            });
        })
        .detach();
    }

    /// Opens the launcher on `window`'s bar (in `mode`, if given), closing it elsewhere, or closes
    /// it if it's open there (and already in `mode`).
    fn toggle_launcher(
        &mut self,
        window: AnyWindowHandle,
        mode: Option<Mode>,
        cx: &mut Context<Self>,
    ) {
        // Closed elsewhere first: the launcher's state is shared, and closing resets it.
        self.close_launcher_except(window, cx);
        let launcher = self.sources.launcher.clone();
        let switch = mode.is_some_and(|mode| launcher.read(cx).mode().0 != mode);
        if let Some(bar) = (self.bars.iter()).find(|bar| bar.window_id() == window.window_id()) {
            let _ = bar.update(cx, |bar, _, cx| {
                let open = switch || !bar.launcher_open();
                bar.set_launcher(open, cx);
                if let Some(mode) = mode.filter(|_| open) {
                    launcher.update(cx, |launcher, cx| launcher.set_mode(mode, cx));
                }
            });
        }
    }

    fn close_launcher_except(&mut self, window: AnyWindowHandle, cx: &mut Context<Self>) {
        for bar in &self.bars {
            if bar.window_id() != window.window_id() {
                let _ = bar.update(cx, |bar, _, cx| bar.set_launcher(false, cx));
            }
        }
    }

    fn set_dropdown(&mut self, window: Option<AnyWindowHandle>, cx: &mut Context<Self>) {
        self.dropdown = window.is_some();
        for bar in &self.bars {
            let open = window.is_some_and(|window| bar.window_id() == window.window_id());
            let _ = bar.update(cx, |bar, _, cx| bar.set_dropdown(open, cx));
        }
    }

    /// Briefly shows a module if the bar is hidden.
    fn peek(&mut self, module: Module, cx: &mut Context<Self>) {
        if self.visible {
            return;
        }
        for bar in &self.bars {
            let _ = bar.update(cx, |bar, _, cx| bar.peek(module, cx));
        }
        // Replacing a module's task cancels its old deadline; other peeks keep theirs.
        self.peek_timers.retain(|(peeked, _)| *peeked != module);
        let timer = cx.spawn(async move |this, cx| {
            async_io::Timer::after(std::time::Duration::from_secs(3)).await;
            let _ = this.update(cx, |shell, cx| {
                if !shell.visible {
                    for bar in &shell.bars {
                        let _ = bar.update(cx, |bar, _, cx| bar.hide_peek(module, cx));
                    }
                }
            });
        });
        self.peek_timers.push((module, timer));
    }

    fn set_popup_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if let Some(handle) = self.popup
            && let Ok(popup) = handle.read(cx)
            && popup.is_open()
        {
            if visible {
                let _ = handle.update(cx, |popup, _, _| popup.mod_tap = true);
            } else if !popup.sticky() || popup.mod_tap {
                let _ = handle.update(cx, Popup::dismiss);
                self.popup = None;
            }
            return;
        }
        if visible && self.bars.is_empty() {
            self.open_view(View::Dashboard, cx);
        }
    }

    fn open_view(&mut self, view: View, cx: &mut Context<Self>) {
        if let Some(handle) = self.popup
            && handle.read(cx).is_ok_and(Popup::is_open)
        {
            let _ = handle.update(cx, |popup, window, cx| popup.shortcut(view, window, cx));
            return;
        }
        if let Some(handle) = self.level_popup.take() {
            let _ = handle.update(cx, Popup::dismiss);
        }
        self.popup = self.create_popup(view, cx);
    }

    fn create_popup(&self, view: View, cx: &mut Context<Self>) -> Option<WindowHandle<Popup>> {
        let level = matches!(view, View::Level(_));
        let mut backdrops = Vec::new();
        if !level {
            for display in cx.displays() {
                let shell = cx.weak_entity();
                let options = WindowOptions {
                    display_id: Some(display.id()),
                    focus: false,
                    titlebar: None,
                    window_background: WindowBackgroundAppearance::Transparent,
                    // A nonzero initial viewport until the all-edge layer is configured.
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(1.), px(1.)),
                    ))),
                    kind: WindowKind::LayerShell(LayerShellOptions {
                        namespace: "myshell-backdrop".into(),
                        layer: Layer::Overlay,
                        anchor: Anchor::all(),
                        exclusive_zone: Some(px(-1.)),
                        keyboard_interactivity: KeyboardInteractivity::None,
                        ..Default::default()
                    }),
                    ..Default::default()
                };
                match cx.open_window(options, |_, cx| {
                    cx.new(|cx| {
                        let now = std::time::Instant::now();
                        let mut dim = crate::reveal::Tween::new(
                            if cx.reduce_motion() { 0.2 } else { 0. },
                            now,
                        )
                        .with_duration(crate::popup::REVEAL_DURATION);
                        dim.set(0.2, now);
                        Backdrop { shell, dim }
                    })
                }) {
                    Ok(handle) => backdrops.push(handle),
                    Err(error) => eprintln!("opening popup backdrop: {error}"),
                }
            }
        }
        let options = WindowOptions {
            titlebar: None,
            focus: false,
            // The reveal normally runs without keyboard focus.
            inactive_frame_interval: None,
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)),
                view.surface_size(),
            ))),
            app_id: Some("myshell".into()),
            window_background: WindowBackgroundAppearance::Transparent,
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: "myshell-popup".into(),
                layer: Layer::Overlay,
                anchor: if level {
                    Anchor::empty()
                } else {
                    Anchor::BOTTOM
                },
                exclusive_zone: Some(px(-1.)),
                keyboard_interactivity: KeyboardInteractivity::None,
                ..Default::default()
            }),
            ..Default::default()
        };
        let sources = self.sources.clone();
        let actions = self.actions.clone();
        match cx.open_window(options, |window, cx| {
            cx.new(|cx| {
                let mut popup = Popup::new(sources, actions, window, cx);
                popup.backdrops = std::mem::take(&mut backdrops);
                cx.on_release(|popup: &mut Popup, cx| {
                    for handle in popup.backdrops.drain(..) {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                    }
                })
                .detach();
                // GPUI draws once before open_window returns. Set the initial view first.
                match view {
                    View::Dashboard => popup.mod_tap = true,
                    View::Level(module) => popup.show_level(module, window, cx),
                    _ => popup.shortcut(view, window, cx),
                }
                popup
            })
        }) {
            Ok(window) => Some(window),
            Err(error) => {
                for handle in backdrops {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                }
                eprintln!("opening popup: {error}");
                None
            }
        }
    }

    pub fn show_bars(&mut self, cx: &mut Context<Self>) {
        for display in cx.displays() {
            let sources = self.sources.clone();
            let actions = self.actions.clone();
            match cx.open_window(
                WindowOptions {
                    display_id: Some(display.id()),
                    titlebar: None,
                    focus: false,
                    // Bars are normally unfocused; don't apply GPUI's default 30fps inactive cap.
                    inactive_frame_interval: None,
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: point(px(0.), px(0.)),
                        // Non-zero width: GPUI sizes the viewport from these bounds if a
                        // fractional scale arrives before the first configure, and a zero
                        // width there is a fatal Wayland protocol error.
                        size: size(display.bounds().size.width, px(bar::HEIGHT)),
                    })),
                    app_id: Some("myshell".into()),
                    window_background: WindowBackgroundAppearance::Transparent,
                    kind: WindowKind::LayerShell(LayerShellOptions {
                        namespace: "myshell-bar".into(),
                        // Above fullscreen windows too (niri draws the top layer below them).
                        layer: Layer::Overlay,
                        anchor: Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
                        exclusive_zone: Some(px(bar::HEIGHT)),
                        keyboard_interactivity: KeyboardInteractivity::None,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                |window, cx| cx.new(|cx| Bar::new(sources, actions, window, cx)),
            ) {
                Ok(window) => {
                    self.bars.push(window);
                    self.bar_displays.push(display.uuid().ok());
                }
                Err(error) => eprintln!("opening bar: {error}"),
            }
        }
    }
}
