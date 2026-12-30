//! Holding Mod previews the dashboard. Interacting with a widget pins it until dismissed.

use std::cell::Cell;
use std::time::Duration;
use std::time::Instant;

use futures::StreamExt;
use futures::channel::mpsc::UnboundedSender;
use gpui::Bounds;
use gpui::BoxShadow;
use gpui::Context;
use gpui::DispatchPhase;
use gpui::Div;
use gpui::Entity;
use gpui::FocusHandle;
use gpui::KeyDownEvent;
use gpui::ListAlignment;
use gpui::ListState;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::MouseMoveEvent;
use gpui::MouseUpEvent;
use gpui::Pixels;
use gpui::ScrollWheelEvent;
use gpui::Task;
use gpui::Window;
use gpui::canvas;
use gpui::div;
use gpui::layer_shell::KeyboardInteractivity;
use gpui::list;
use gpui::prelude::*;
use gpui::px;
use gpui::relative;
use gpui::rems;

use crate::animated_icon::Icon;
use crate::animated_icon::static_icon;
use crate::bar::ModuleAction;
use crate::bar::NotificationAction;
use crate::bar::rounded_rows;
use crate::bar_module::Module;
use crate::battery_indicator::BatteryIndicator;
use crate::blur::Blur;
use crate::data_source::Adjustment;
use crate::fade;
use crate::launcher::Chosen;
use crate::launcher::Launcher;
use crate::launcher::Mode;
use crate::launcher::VISIBLE;
use crate::notifications::DEFAULT_ACTION;
use crate::notifications::Notification;
use crate::notifications::Notifications;
use crate::power_history::Metric;
use crate::profile_icon::ProfileIcon;
use crate::profile_icon::{self};
use crate::reveal::Reveal;
use crate::reveal::Tween;
use crate::scaled::REM;
use crate::scaled::scaled;
use crate::shell::Sources;
use crate::theme;
use crate::tooltip::popup_tooltip;

const RADIUS: f32 = 20.;
// Always reserve transparent space for the shadow, never inside the layout.
const SHADOW_MARGIN: f32 = 40.;
const CARD_DURATION: Duration = Duration::from_millis(140);
const TILT_DURATION: Duration = Duration::from_millis(100);
const PERSPECTIVE: f32 = 0.023;
const CARD_BORDER: f32 = 2.;
pub(super) const REVEAL_DURATION: Duration = Duration::from_millis(50);
const HERO_DURATION: Duration = Duration::from_millis(100);
const CLOCK_DURATION: Duration = Duration::from_millis(85);
const STATUS_HEIGHT: f32 = 44.;
const STATUS_SCALE: f32 = 1.25;
const DETAIL_HEIGHT: f32 = 76.;
const PROFILE_SIZE: f32 = 40.;
const LEFT_WIDTH: f32 = 272.;
const LIST_INSET: f32 = LEFT_WIDTH + 12.;
const STATUS_PADDING: f32 = 12.;
const STATUS_GAP: f32 = 8.;
const SEARCH_TOP: f32 = STATUS_HEIGHT + 8.;
const CLOCK_WIDTH: f32 = 344.;
const CLOCK_HEIGHT: f32 = 212.;
const ROW_HEIGHT: f32 = 60.;
const LOAD_AHEAD: usize = 10;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Dashboard,
    Clock,
    Search(Mode),
    Performance,
    Notifications,
    Level(Module),
}

impl View {
    pub fn surface_size(self) -> gpui::Size<Pixels> {
        if matches!(self, Self::Level(_)) {
            gpui::size(px(320.), px(58.))
        } else {
            gpui::size(px(640. + 2. * SHADOW_MARGIN), px(444. + 2. * SHADOW_MARGIN))
        }
    }

    fn has_inbox(self) -> bool {
        matches!(self, Self::Dashboard | Self::Notifications)
    }

    fn search(self) -> bool {
        matches!(self, Self::Search(_))
    }

    fn detail(self) -> bool {
        matches!(self, Self::Performance | Self::Notifications | Self::Clock)
    }
}

struct Exit {
    start: Instant,
    from: f32,
    slide_from: f32,
    _fallback: Task<()>,
}

struct Scrollbar {
    top: Pixels,
    thumb: Pixels,
    travel: Pixels,
    max: Pixels,
}

impl Scrollbar {
    fn new(list: &ListState) -> Option<Self> {
        let viewport = list.viewport_bounds();
        let height = viewport.size.height;
        let max = list.max_offset_for_scrollbar().y;
        if max <= px(0.) || height <= px(24.) {
            return None;
        }
        let thumb = (height * (height / (height + max))).max(px(24.));
        let travel = height - thumb;
        let progress = (-list.scroll_px_offset_for_scrollbar().y / max).clamp(0., 1.);
        Some(Self {
            top: viewport.top() + travel * progress,
            thumb,
            travel,
            max,
        })
    }
}

pub struct Popup {
    /// Dismiss on Mod release unless another key turns this press into a chord.
    pub(super) mod_tap: bool,
    pub(super) backdrops: Vec<gpui::WindowHandle<crate::shell::Backdrop>>,
    center_requested: Option<Instant>,
    sources: Sources,
    actions: UnboundedSender<ModuleAction>,
    profile: Entity<ProfileIcon>,
    battery: Entity<BatteryIndicator>,
    reveal: Reveal,
    elevation: Tween,
    tilt: [Tween; 2],
    clock_size: Reveal,
    inbox_width: Tween,
    list_scroll: ListState,
    scroll_grab: Option<Pixels>,
    slider_drag: Option<SliderDrag>,
    limit_bump: Option<(Module, Instant)>,
    device_menu: Option<Module>,
    menu_reveal: Reveal,
    capturing: bool,
    casts: Option<Task<()>>,
    blur: Option<Blur>,
    blur_bounds: Option<Bounds<gpui::Pixels>>,
    input_bounds: Option<Bounds<gpui::Pixels>>,
    view: View,
    history: Vec<View>,
    previous: Option<(View, Instant)>,
    focus: Option<FocusHandle>,
    level_timeout: Option<Task<()>>,
    closing: Option<Exit>,
}

impl Popup {
    pub fn new(
        sources: Sources,
        actions: UnboundedSender<ModuleAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        fn redraw<T: 'static>(source: &Entity<T>, cx: &mut Context<Popup>) {
            cx.observe(source, |_, _, cx| cx.notify()).detach();
        }
        redraw(&sources.clock, cx);
        redraw(&sources.system, cx);
        redraw(&sources.power, cx);
        redraw(&sources.battery, cx);
        redraw(&sources.volume, cx);
        redraw(&sources.microphone, cx);
        redraw(&sources.wifi, cx);
        redraw(&sources.bluetooth, cx);
        redraw(&sources.camera, cx);
        redraw(&sources.brightness, cx);
        cx.observe(&sources.notifications, |this, notifications, cx| {
            let count = notifications.read(cx).visible().len();
            if count == 0 {
                this.end_scrollbar_drag();
            }
            let old = this.list_scroll.item_count();
            let common = old.min(count);
            if old != count {
                this.list_scroll.splice(common..old, count - common);
            }
            // Keep measured heights as hints, and estimate new rows until they're visible.
            this.list_scroll
                .clone()
                .with_uniform_item_height(px(ROW_HEIGHT));
            cx.notify();
        })
        .detach();
        redraw(&sources.launcher, cx);

        let blur = Blur::new(window);
        let reveal = Reveal::new(false, Instant::now()).with_duration(REVEAL_DURATION);
        let count = sources.notifications.read(cx).visible().len();
        Self {
            mod_tap: false,
            backdrops: Vec::new(),
            center_requested: None,
            profile: cx.new(|cx| ProfileIcon::new(sources.power.clone(), cx)),
            battery: cx.new(|cx| BatteryIndicator::new(sources.battery.clone(), cx)),
            sources,
            actions,
            reveal,
            elevation: Tween::new(0., Instant::now()).with_duration(CARD_DURATION),
            tilt: std::array::from_fn(|_| {
                Tween::new(0., Instant::now()).with_duration(TILT_DURATION)
            }),
            clock_size: Reveal::new(false, Instant::now()).with_duration(CLOCK_DURATION),
            inbox_width: Tween::new(0., Instant::now()).with_duration(HERO_DURATION),
            list_scroll: ListState::new(count, ListAlignment::Top, px(120.))
                .with_uniform_item_height(px(ROW_HEIGHT)),
            scroll_grab: None,
            slider_drag: None,
            limit_bump: None,
            device_menu: None,
            menu_reveal: Reveal::new(false, Instant::now()).with_duration(fade::DURATION),
            capturing: false,
            casts: None,
            blur,
            blur_bounds: None,
            input_bounds: None,
            view: View::Dashboard,
            history: Vec::new(),
            previous: None,
            focus: None,
            level_timeout: None,
            closing: None,
        }
    }

    pub fn sticky(&self) -> bool {
        self.focus.is_some()
    }

    pub fn is_open(&self) -> bool {
        self.closing.is_none()
    }

    fn transition(&mut self, view: View, cx: &mut Context<Self>) {
        if self.view != view {
            let now = Instant::now();
            // Direct shortcuts open straight into their target, never showing the dashboard first.
            self.previous =
                (self.reveal.visible && !cx.reduce_motion()).then_some((self.view, now));
            self.end_scrollbar_drag();
            self.slider_drag = None;
            self.device_menu = None;
            self.menu_reveal = Reveal::new(false, now).with_duration(fade::DURATION);
            if view.has_inbox() {
                let expanded = if view == View::Notifications { 1. } else { 0. };
                if self.view.has_inbox() && self.previous.is_some() {
                    self.inbox_width.set(expanded, now);
                } else {
                    self.inbox_width.snap(expanded, now);
                }
            }
            self.clock_size
                .set(view == View::Clock, cx.reduce_motion(), now);
            self.view = view;
            cx.notify();
        }
    }

    pub fn show_level(&mut self, module: Module, window: &mut Window, cx: &mut Context<Self>) {
        // Repeated keys reuse the layer and replace its deadline, never taking focus.
        self.level_timeout = Some(cx.spawn_in(window, async move |this, cx| {
            async_io::Timer::after(Duration::from_millis(1500)).await;
            let _ = this.update_in(cx, Self::dismiss);
        }));
        self.transition(View::Level(module), cx);
    }

    fn pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let View::Level(module) = self.view {
            self.show_level(module, window, cx);
        } else if !self.sticky() {
            // Take Escape, but don't inhibit niri's desktop bindings.
            window.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            self.focus = Some(focus);
            cx.notify();
        }
    }

    pub fn center_on_shortcut(&mut self, cx: &mut Context<Self>) {
        self.center_requested = Some(Instant::now());
        cx.notify();
    }

    fn center_pointer(
        &mut self,
        center: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(requested) = self.center_requested.take() else {
            return;
        };
        if window.is_window_hovered() && crate::wayland::warp(window, center) != Some(false) {
            return;
        }
        // niri requires coordinates relative to the pointer-focused surface.
        // Outside the bottom-aligned card that's our full-output backdrop.
        let output = window.display(cx).map(|d| d.id());
        let from_bottom = window.viewport_size().height - center.y;
        for handle in &self.backdrops {
            let handled = handle.update(cx, |_, backdrop, cx| {
                if !backdrop.is_window_hovered() || backdrop.display(cx).map(|d| d.id()) != output {
                    return false;
                }
                let size = backdrop.viewport_size();
                crate::wayland::warp(
                    backdrop,
                    gpui::point(size.width / 2., size.height - from_bottom),
                ) != Some(false)
            });
            if handled.unwrap_or(false) {
                return;
            }
        }
        // A cold start can finish the reveal before the initial pointer enter.
        // Don't leave a pending warp around for a later mouse interaction.
        if requested.elapsed() < Duration::from_millis(250) {
            self.center_requested = Some(requested);
            window.request_animation_frame();
        }
    }

    /// A compositor shortcut is a new navigation root, even if holding Mod
    /// long enough to type the chord already revealed the dashboard.
    pub fn shortcut(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        // Typing a prefix or picking a button may have changed modes since opening.
        if let (View::Search(_), View::Search(mode)) = (self.view, view) {
            if mode == Mode::Auto || self.sources.launcher.read(cx).mode().0 == mode {
                return self.dismiss(window, cx);
            }
            self.sources
                .launcher
                .update(cx, |l, cx| l.set_mode(mode, cx));
            self.center_on_shortcut(cx);
            return;
        }
        let view = match (self.view, view) {
            // Repeating a detail shortcut returns to the dashboard without closing.
            (current, target) if current == target && target.detail() => View::Dashboard,
            (current, target) if current == target => return self.dismiss(window, cx),
            (_, target) => target,
        };
        if self.view.search() || self.history.iter().any(|v| v.search()) {
            self.sources.launcher.update(cx, |l, _| l.close());
        }
        self.history.clear();
        self.enter(view, window, cx);
        self.center_on_shortcut(cx);
    }

    fn switch(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        self.center_requested = None;
        if view == self.view {
            if view != View::Dashboard {
                self.back(window, cx);
            }
            return;
        }
        self.history.push(self.view);
        self.enter(view, window, cx);
    }

    fn enter(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        self.pin(window, cx);
        self.transition(view, cx);
        if let View::Search(mode) = view
            && !self.history.iter().any(|v| v.search())
        {
            self.sources.launcher.update(cx, |l, cx| {
                l.open(None, cx);
                if mode != Mode::Auto {
                    l.set_mode(mode, cx);
                }
            });
        }
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .menu_reveal
            .set(false, cx.reduce_motion(), Instant::now())
        {
            cx.notify();
            return;
        }
        let Some(view) = self.history.pop() else {
            self.dismiss(window, cx);
            return;
        };
        if self.view.search() && !view.search() && !self.history.iter().any(|v| v.search()) {
            self.sources.launcher.update(cx, |l, _| l.close());
        }
        self.transition(view, cx);
    }

    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_open() {
            return;
        }
        if self.view.search() || self.history.iter().any(|v| v.search()) {
            self.sources.launcher.update(cx, |l, _| l.close());
        }
        if cx.reduce_motion() || !self.reveal.visible {
            window.remove_window();
            return;
        }
        self.focus = None;
        self.slider_drag = None;
        for &handle in &self.backdrops {
            // An outside click may still be dispatching on this backdrop.
            cx.defer(move |cx| {
                let _ = handle.update(cx, crate::shell::Backdrop::hide);
            });
        }
        window.set_keyboard_interactivity(KeyboardInteractivity::None);
        window.set_input_region(Some(&[]));
        let start = Instant::now();
        self.closing = Some(Exit {
            start,
            from: self.reveal.progress(start),
            slide_from: self.reveal.linear(start),
            // A covered surface may stop getting frames. Normally the last frame removes it.
            _fallback: cx.spawn_in(window, async move |_, cx| {
                async_io::Timer::after(REVEAL_DURATION * 3).await;
                let _ = cx.update(|window, _| window.remove_window());
            }),
        });
        cx.notify();
    }

    fn choose(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        // Copy emoji rather than typing into whatever receives focus next.
        if let Some(Chosen::Copied(task)) = self
            .sources
            .launcher
            .update(cx, |l, cx| l.choose(index, true, cx))
        {
            task.detach();
        }
        self.dismiss(window, cx);
    }

    fn search_field(
        &self,
        focused: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let border = if focused {
            gpui::Rgba {
                a: 0.65,
                ..theme::CLOCK_ACCENT
            }
        } else {
            theme::SEPARATOR
        };
        let border = fade::color("search-focus", border, window, cx);
        self.sources
            .launcher
            .read(cx)
            .search_field(focused)
            .id("search")
            .absolute()
            .left_0()
            .right_0()
            .top(px(SEARCH_TOP))
            .rounded(px(12.))
            .border_1()
            .border_color(border)
            .cursor_text()
            .when(self.view == View::Dashboard, |field| {
                field.on_click(cx.listener(|this, _, window, cx| {
                    this.switch(View::Search(Mode::Auto), window, cx)
                }))
            })
    }

    fn results(&self, cx: &Context<Self>) -> Div {
        let launcher = self.sources.launcher.read(cx);
        div()
            .flex()
            .flex_col()
            .when(launcher.results().is_empty(), |list| {
                list.child(
                    div()
                        .p_3()
                        .text_color(theme::MUTED)
                        .child(if launcher.scanned {
                            "No matches"
                        } else {
                            "Loading…"
                        }),
                )
            })
            .children(
                launcher
                    .results()
                    .iter()
                    .enumerate()
                    .skip(launcher.scroll)
                    .take(VISIBLE)
                    .map(|(i, entry)| {
                        div()
                            .id(("result", i))
                            .relative()
                            .flex()
                            .items_center()
                            .gap_3()
                            .px_3()
                            .h(px(35.))
                            .cursor_pointer()
                            .child(
                                fade::background(("highlight", i))
                                    .selected(i == launcher.selected)
                                    .radius(px(8.)),
                            )
                            .child(entry.result_icon())
                            .child(div().truncate().child(entry.name.clone()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.choose(Some(i), window, cx)
                            }))
                    }),
            )
    }

    fn status(&self, now: Instant, clock: f32, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if self.view.search() {
            let launcher = &self.sources.launcher;
            let selected = launcher.read(cx).mode().0;
            return div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(STATUS_HEIGHT))
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .children(Mode::SELECTABLE.map(|mode| {
                    mode.selector_button(launcher, mode == selected)
                        .size(px(STATUS_HEIGHT))
                        .when(window.is_window_hovered(), |button| {
                            button.tooltip(popup_tooltip(mode.tooltip(), theme::CLOCK_ACCENT))
                        })
                }));
        }
        // The corner buttons themselves become the detail headers. Keep each
        // tween alive across reversals, even if the page beneath has changed.
        let notifications = self.sources.notifications.read(cx);
        let count = notifications.unread();
        let dnd_color = if notifications.do_not_disturb {
            theme::NOTIFICATION_ACCENT
        } else {
            theme::MUTED
        };
        let (bell, _, _) = crate::bar::bell(notifications);
        let mut animate = |id: &'static str, active: bool, initial: f32, duration| {
            let motion = window.use_keyed_state(id, cx, |_, _| {
                Tween::new(initial, now).with_duration(duration)
            });
            motion.update(cx, |motion, cx| {
                let to = if active { 1. } else { 0. };
                if cx.reduce_motion() {
                    motion.snap(to, now);
                } else {
                    motion.set(to, now);
                }
                if motion.animating(now) {
                    window.request_animation_frame();
                }
                motion.value(now)
            })
        };
        let power = animate(
            "power-expansion",
            self.view == View::Performance,
            0.,
            HERO_DURATION,
        );
        let inbox = animate(
            "inbox-expansion",
            self.view == View::Notifications,
            0.,
            HERO_DURATION,
        );
        let dnd_color = fade::color("dnd-color", dnd_color, window, cx);
        let compact = 1. - power.max(inbox);
        let time = self
            .sources
            .clock
            .read(cx)
            .state
            .target
            .as_ref()
            .map_or("--:--", |c| &c.time)
            .to_owned();
        let width = f32::from(window.viewport_size().width) - 2. * SHADOW_MARGIN - 32.;
        // Both buttons have a 1rem icon and a quarter-rem gap. Only the
        // battery reserves a constant number of cells, so the profile stays put.
        let fonts = window.text_system();
        let font = fonts.resolve_font(&gpui::font(theme::FONT));
        let button_width = |digits: usize, scale: f32| {
            let cell = f32::from(fonts.layout_width(font, px(14. * scale), '0'));
            2. * STATUS_PADDING + (1.25 * REM * scale + cell * digits as f32).ceil()
        };
        let battery = self.sources.battery.read(cx).state.target.as_ref();
        let battery_width = button_width("100%".len(), STATUS_SCALE);
        let battery_hit = button_width(battery.map_or(3, |b| b.percent.to_string().len() + 1), 2.6);
        let count = count.to_string();
        let notification_width = button_width(count.len(), STATUS_SCALE);
        let expanded_count_width = button_width(count.len(), 2.6);
        let hero = |target: View, amount: f32, content: Div| {
            let left = target == View::Performance;
            let compact_width = if left {
                battery_width
            } else {
                notification_width
            };
            let (id, accent) = if left {
                ("battery", theme::BATTERY_ACCENT)
            } else {
                ("notifications", theme::NOTIFICATION_ACCENT)
            };
            let radius = px(8. + 8. * amount);
            let active = self.view == target;
            let tile = div()
                .absolute()
                .top_0()
                .when(left, |tile| tile.left_0())
                .when(!left, |tile| tile.right_0().justify_end())
                .flex()
                .items_center()
                .overflow_hidden()
                .w(px(compact_width + (width - compact_width) * amount))
                .h(px(STATUS_HEIGHT + (DETAIL_HEIGHT - STATUS_HEIGHT) * amount))
                .px(px(STATUS_PADDING))
                .rounded(radius)
                .bg(gpui::Rgba {
                    a: 0.1 * amount,
                    ..accent
                })
                .opacity((if left { 1. - inbox } else { 1. - power }) * (1. - clock))
                .child(scaled(
                    STATUS_SCALE + (2.6 - STATUS_SCALE) * amount,
                    content.text_size(rems(0.875)),
                ))
                .when(left && amount > 0.65, |tile| {
                    tile.child(
                        div()
                            .absolute()
                            .left(px(battery_hit + STATUS_GAP))
                            .max_w(px(200.))
                            .truncate()
                            .whitespace_nowrap()
                            .text_size(px(13.))
                            .text_color(theme::MUTED)
                            .opacity((amount - 0.65) / 0.35)
                            .child(battery.map_or_else(|| "No battery".into(), |b| b.time_label())),
                    )
                });
            // The visual bounds move, but the destination is clickable immediately.
            let hit = div()
                .id(id)
                .absolute()
                .top_0()
                .cursor_pointer()
                .when(left, |hit| hit.left_0())
                .when(!left, |hit| hit.right_0())
                .w(px(if !active {
                    compact_width
                } else if left {
                    battery_hit
                } else {
                    expanded_count_width
                }))
                .h(px(if active { DETAIL_HEIGHT } else { STATUS_HEIGHT }))
                .child(fade::background("hover").radius(radius))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if active {
                        this.history.clear();
                        this.enter(View::Dashboard, window, cx);
                    } else {
                        this.switch(target, window, cx);
                    }
                }));
            div()
                .absolute()
                .inset_0()
                .child(tile)
                .when(active || !self.view.detail(), |layer| layer.child(hit))
        };
        div()
            .absolute()
            .inset_0()
            .child(hero(
                View::Performance,
                power,
                div().child(self.battery.clone()),
            ))
            .child(hero(
                View::Notifications,
                inbox,
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_color(theme::NOTIFICATION_ACCENT)
                    .child(count)
                    .child(static_icon(bell, theme::NOTIFICATION_ACCENT)),
            ))
            .when(inbox < 1. && clock < 1., |status| {
                let right = width - battery_width - STATUS_GAP - PROFILE_SIZE;
                status.child(self.profile_control(right, power, inbox.max(clock), cx))
            })
            .when(power < 1. && clock < 1., |status| {
                let start = width - notification_width - STATUS_GAP - PROFILE_SIZE;
                let left = start + (12. - start) * inbox;
                let size = PROFILE_SIZE + 12. * inbox;
                let controls = div()
                    .absolute()
                    .left(px(left))
                    .top(px((STATUS_HEIGHT
                        + (DETAIL_HEIGHT - STATUS_HEIGHT) * inbox
                        - size)
                        / 2.))
                    .flex()
                    .gap_2()
                    .opacity(1. - power.max(clock));
                let scale = STATUS_SCALE + 0.5 * inbox;
                let button = |id: &'static str| {
                    div()
                        .id(id)
                        .relative()
                        .size(px(size))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .child(fade::background("hover").radius(px(12.)))
                };
                status.child(
                    controls
                        .child(
                            button("dnd")
                                .child(scaled(scale, static_icon(Icon::BellOff, dnd_color)))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.pin(window, cx);
                                    let _ =
                                        this.actions.unbounded_send(ModuleAction::Notifications(
                                            NotificationAction::ToggleDoNotDisturb,
                                        ));
                                })),
                        )
                        .when(self.view == View::Notifications, |controls| {
                            controls.child(
                                button("mark-all-read")
                                    .child(scaled(
                                        scale,
                                        static_icon(Icon::CheckCheck, theme::NOTIFICATION_ACCENT),
                                    ))
                                    .opacity(inbox)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sources
                                            .notifications
                                            .update(cx, |n, cx| n.mark_all_read(cx));
                                    })),
                            )
                        }),
                )
            })
            .when(compact > 0., |status| {
                status.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(STATUS_HEIGHT + (DETAIL_HEIGHT - STATUS_HEIGHT) * clock))
                        .flex()
                        .justify_center()
                        .items_center()
                        .opacity(compact)
                        .child(
                            row()
                                .id("time")
                                .h_full()
                                .w(px(92. + (CLOCK_WIDTH - 32. - 92.) * clock))
                                .justify_center()
                                .rounded(px(8. + 8. * clock))
                                .bg(gpui::Rgba {
                                    a: 0.1 * clock,
                                    ..theme::CLOCK_ACCENT
                                })
                                .text_size(px(
                                    14. * STATUS_SCALE + (52. - 14. * STATUS_SCALE) * clock
                                ))
                                .line_height(px(
                                    STATUS_HEIGHT + (DETAIL_HEIGHT - STATUS_HEIGHT) * clock
                                ))
                                .relative()
                                .text_color(theme::CLOCK_ACCENT)
                                .child(time)
                                .when(!self.view.detail() || self.view == View::Clock, |clock| {
                                    clock
                                        .cursor_pointer()
                                        .child(fade::background("time-hover").radius(px(8.)))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.switch(View::Clock, window, cx)
                                        }))
                                }),
                        ),
                )
            })
    }

    fn profile_control(
        &self,
        compact_right: f32,
        power: f32,
        inbox: f32,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        // Anchor the icon's right edge so the label can fade in without moving it.
        let size = PROFILE_SIZE + (52. - PROFILE_SIZE) * power;
        div()
            .id("profile")
            .absolute()
            .right(px(compact_right + (14. - compact_right) * power))
            .top(px((STATUS_HEIGHT
                + (DETAIL_HEIGHT - STATUS_HEIGHT) * power
                - size)
                / 2.))
            .h(px(size))
            .opacity(1. - inbox)
            .flex()
            .items_center()
            .child(fade::background("profile-hover").radius(px(14.)))
            .when(power > 0.65, |button| {
                button.child(
                    div()
                        .pl(px(16.))
                        .pr(px(6.))
                        .opacity((power - 0.65) / 0.35)
                        .text_color(theme::POWER_ACCENT)
                        .text_size(px(20.))
                        .child(profile_icon::label(self.sources.power.read(cx)).to_owned()),
                )
            })
            .child(
                div()
                    .size(px(size))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(scaled(
                        STATUS_SCALE + (2. - STATUS_SCALE) * power,
                        self.profile.clone(),
                    )),
            )
            .when(self.view != View::Notifications, |button| {
                button
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.pin(window, cx);
                        let _ = this
                            .actions
                            .unbounded_send(ModuleAction::Click(Module::PowerProfile));
                    }))
            })
    }

    fn performance(&self, expanded: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if expanded {
            return card()
                .flex_col()
                .justify_between()
                .child(self.sources.history.clone())
                .child(div().h(px(1.)).bg(theme::SEPARATOR))
                .child(self.slider(Module::Brightness, window, cx));
        }
        let mut indicator =
            |metric: Metric| {
                let stats = self.sources.system.read(cx).state.target.as_ref();
                let reading = stats.and_then(|s| metric.reading(s));
                let color = fade::color(
                    metric.name(),
                    reading.map_or(theme::MUTED, |(_, tint)| tint),
                    window,
                    cx,
                );
                row()
                    .id(metric.name())
                    .gap_1()
                    .text_color(color)
                    .child(static_icon(metric.icon(), color))
                    .child(div().min_w(px(35.)).text_right().child(
                        reading.map_or_else(|| "—".into(), |(value, _)| metric.label(value)),
                    ))
                    .when(window.is_window_hovered(), |item| {
                        item.tooltip(popup_tooltip(metric.name(), color))
                    })
            };
        card()
            .flex_none()
            .h(px(74.))
            .flex_col()
            .justify_center()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .children([Metric::Cpu, Metric::Ram, Metric::Disk].map(&mut indicator)),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .children([Metric::Watches, Metric::Network].map(indicator)),
            )
    }

    fn clock(&self, cx: &Context<Self>) -> Div {
        let clock = self.sources.clock.read(cx).state.target.as_ref();
        let weekday = clock.map_or("…", |c| &c.weekday).to_owned();
        let date = clock.map_or("…", |c| &c.numeric_date).to_owned();
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .child(div().text_size(px(24.)).child(date))
            .child(
                div()
                    .text_size(px(18.))
                    .text_color(theme::MUTED)
                    .child(weekday),
            )
    }

    fn audio_state<'a>(
        &'a self,
        module: Module,
        cx: &'a Context<Self>,
    ) -> Option<&'a crate::data_source::volume::VolumeState> {
        match module {
            Module::Microphone => self.sources.microphone.read(cx).state.target.as_ref(),
            Module::Volume => self.sources.volume.read(cx).state.target.as_ref(),
            _ => None,
        }
    }

    fn audio_control(&self, module: Module, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let slider = self.slider(module, window, cx);
        let state = self.audio_state(module, cx);
        let available = state.is_some_and(|state| !state.devices.is_empty());
        let picker = div()
            .id(("picker", module as usize))
            .relative()
            .size(px(36.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                fade::background("device-hover")
                    .radius(px(6.))
                    .selected(self.device_menu == Some(module) && self.menu_reveal.visible),
            )
            .child(static_icon(
                Icon::Chevron,
                if available {
                    theme::FOREGROUND
                } else {
                    theme::MUTED
                },
            ))
            .when(available, |picker| {
                picker
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pin(window, cx);
                        let open = this.device_menu != Some(module) || !this.menu_reveal.visible;
                        this.device_menu = Some(module);
                        this.menu_reveal
                            .set(open, cx.reduce_motion(), Instant::now());
                        cx.notify();
                    }))
            });
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(slider.flex_1().min_w_0().h(px(40.)).gap_2().px_0())
            .child(picker)
    }

    fn device_picker(&self, module: Module, cx: &Context<Self>) -> Div {
        let input = module == Module::Microphone;
        let state = self.audio_state(module, cx);
        let devices = state.map_or(&[][..], |state| state.devices.as_slice());
        div()
            .absolute()
            .left_0()
            .right_0()
            .when(input, |list| list.bottom(px(44.)))
            .when(!input, |list| list.bottom(relative(1.)).mb_1())
            .max_h(px(if input { 112. } else { 84. }))
            .occlude()
            .rounded(px(8.))
            .border_1()
            .border_color(theme::SEPARATOR)
            .bg(theme::palette::BG0)
            .p_1()
            .flex()
            .flex_col()
            .child(
                div()
                    .id(("devices", module as usize))
                    .overflow_y_scroll()
                    .min_h_0()
                    .children(devices.iter().enumerate().map(|(i, device)| {
                        let name = device.name.clone();
                        let selected = state.is_some_and(|state| state.output_name == name);
                        div()
                            .id(("device", i))
                            .relative()
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .p_2()
                            .text_size(px(12.))
                            .child(fade::background("device").selected(selected).radius(px(6.)))
                            .child(div().flex_1().child(device.description.clone()))
                            .when(selected, |row| {
                                row.child(static_icon(Icon::Check, theme::CLOCK_ACCENT))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu_reveal
                                    .set(false, cx.reduce_motion(), Instant::now());
                                cx.notify();
                                if !selected {
                                    let name = name.clone();
                                    cx.background_spawn(async move {
                                        let action = if input {
                                            "set-default-source"
                                        } else {
                                            "set-default-sink"
                                        };
                                        if let Err(err) =
                                            crate::command::command("pactl", &[action, &name]).await
                                        {
                                            eprintln!("switching audio device: {err}");
                                        }
                                    })
                                    .detach();
                                }
                            }))
                    })),
            )
    }

    fn radios(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let wifi = self
            .sources
            .wifi
            .read(cx)
            .state
            .target
            .as_ref()
            .map(|s| s.enabled);
        let bluetooth = self.sources.bluetooth.read(cx).state.target;
        let buttons = [
            ("Wi-Fi", Icon::Wifi, wifi, theme::WIFI_ACCENT),
            (
                "Bluetooth",
                Icon::Bluetooth,
                bluetooth,
                theme::palette::BLUE,
            ),
        ];
        div()
            .flex()
            .gap_2()
            .children(buttons.map(|(label, icon, state, accent)| {
                let enabled = state == Some(true);
                let tint = fade::color(
                    label,
                    if enabled { accent } else { theme::MUTED },
                    window,
                    cx,
                );
                div()
                    .id(label)
                    .relative()
                    .flex_1()
                    .h(px(36.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .text_size(px(12.))
                    .text_color(tint)
                    .child(fade::background("toggle").radius(px(8.)).rest(gpui::Rgba {
                        a: if enabled { 0.14 } else { 0.04 },
                        ..tint
                    }))
                    .child(static_icon(icon, tint))
                    .child(label)
                    .when(state.is_none(), |button| button.opacity(0.5))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pin(window, cx);
                        match icon {
                            Icon::Wifi => {
                                let _ = this.actions.unbounded_send(ModuleAction::ToggleWifi);
                            }
                            Icon::Bluetooth => this
                                .sources
                                .bluetooth
                                .update(cx, |data, cx| data.toggle_enabled(cx)),
                            _ => unreachable!(),
                        }
                    }))
            }))
    }

    fn controls(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let now = Instant::now();
        let open = self.menu_reveal.progress(now);
        if self.menu_reveal.animating() {
            window.request_animation_frame();
        }
        let radios = self.radios(window, cx);
        let brightness = self.slider(Module::Brightness, window, cx);
        let mut content = div()
            .relative()
            .flex_1()
            .flex()
            .flex_col()
            .justify_between()
            .child(self.audio_control(Module::Volume, window, cx))
            .child(self.audio_control(Module::Microphone, window, cx));
        if let Some(module) = self.device_menu
            && !self.menu_reveal.hidden()
        {
            content = content.child(self.device_picker(module, cx).opacity(open));
        }
        let recording = self
            .audio_state(Module::Microphone, cx)
            .is_some_and(|s| s.recording);
        let camera = self.sources.camera.read(cx).state.known.unwrap_or(false);
        let indicators = [
            (
                "Screen sharing",
                self.capturing,
                Icon::Screen,
                Icon::ScreenOff,
            ),
            ("Camera", camera, Icon::Camera, Icon::CameraOff),
            ("Microphone", recording, Icon::Mic, Icon::MicOff),
        ];
        card()
            .flex_col()
            .gap_1()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if this
                    .menu_reveal
                    .set(false, cx.reduce_motion(), Instant::now())
                {
                    cx.notify();
                }
            }))
            .child(radios)
            .child(brightness.h(px(36.)).px_0().gap_2())
            .child(content)
            .child(div().h(px(1.)).bg(theme::SEPARATOR))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_around()
                    .h(px(36.))
                    .children(indicators.map(|(id, active, on, off)| {
                        let (icon, tint) = if active {
                            (on, theme::CRITICAL)
                        } else {
                            (off, theme::MUTED)
                        };
                        let indicator = window.use_keyed_state(id, cx, |_, _| {
                            crate::animated_icon::AnimatedIcon::new(icon, tint)
                        });
                        indicator.update(cx, |view, cx| view.set(icon, tint, cx));
                        let status = if active { "active" } else { "inactive" };
                        div()
                            .id(id)
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(36.))
                            .child(scaled(1.25, indicator))
                            .when(window.is_window_hovered(), |button| {
                                button.tooltip(popup_tooltip(format!("{id}: {status}"), tint))
                            })
                    })),
            )
    }

    fn activate_notification(
        &mut self,
        id: i32,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let token = window.request_activation_token();
        let acted = self.sources.notifications.update(cx, |notifications, cx| {
            notifications.act(id, key, token, cx)
        });
        if acted {
            self.dismiss(window, cx);
        }
    }

    fn mark_read(&mut self, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        self.pin(window, cx);
        self.sources
            .notifications
            .update(cx, |notifications, cx| notifications.mark_read(id, cx));
    }

    fn notification_row(
        entry: &Notification,
        notifications: &Notifications,
        now: i64,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let id = entry.id;
        let actions = notifications.actions(id);
        let has_default = actions.iter().any(|action| action.key == DEFAULT_ACTION);
        let mut buttons = actions
            .iter()
            .filter(|action| action.key != DEFAULT_ACTION)
            .enumerate()
            .peekable();
        let title = div()
            .min_w_0()
            .flex()
            .when(!entry.app_name.is_empty(), |row| {
                row.child(
                    div()
                        .max_w(relative(0.45))
                        .flex_shrink_0()
                        .truncate()
                        .text_color(theme::NOTIFICATION_ACCENT)
                        .child(entry.app_name.clone()),
                )
                .when(!entry.summary.is_empty(), |row| {
                    row.child(div().flex_shrink_0().text_color(theme::MUTED).child(" - "))
                })
            })
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .child(entry.summary.clone()),
            );
        let age = div()
            .text_size(px(12.))
            .text_color(theme::MUTED)
            .child(notification_age(now.saturating_sub(entry.received_at)));
        let read = div()
            .id(("read", id as usize))
            .relative()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .w(px(40.))
            .h(px(40.))
            .cursor_pointer()
            .child(fade::background("mark-read").radius(px(8.)))
            .child(static_icon(Icon::Check, theme::FOREGROUND))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.mark_read(id, window, cx);
            }));
        let mut text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(title)
            .child(age);
        if buttons.peek().is_some() {
            text = text.child(
                div()
                    .mt_1()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(buttons.map(|(index, action)| {
                        let key = action.key.clone();
                        let label = action.label.replace('\n', " ");
                        div()
                            .id(("action", index))
                            .relative()
                            .cursor_pointer()
                            .max_w_full()
                            .px_2()
                            .py_1()
                            .text_size(px(12.))
                            .child(fade::background("hover").rest(theme::CARD).radius(px(6.)))
                            .child(div().truncate().child(if label.is_empty() {
                                key.clone()
                            } else {
                                label
                            }))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.activate_notification(id, &key, window, cx);
                            }))
                    })),
            );
        }
        div()
            .id(("notification", id as usize))
            .relative()
            .cursor_pointer()
            .w_full()
            .min_h(px(ROW_HEIGHT))
            .py(px(10.))
            .pl_2()
            .flex()
            .items_center()
            .gap_2()
            .child(fade::background("row-hover").radius(px(8.)))
            .child(text)
            .child(read)
            .on_click(cx.listener(move |this, _, window, cx| {
                if has_default {
                    this.activate_notification(id, DEFAULT_ACTION, window, cx);
                } else {
                    this.mark_read(id, window, cx);
                }
            }))
    }

    fn drag_scrollbar(&self, y: Pixels, cx: &mut Context<Self>) {
        if let Some(grab) = self.scroll_grab
            && let Some(bar) = Scrollbar::new(&self.list_scroll)
        {
            let progress = (y - self.list_scroll.viewport_bounds().top() - grab) / bar.travel;
            self.list_scroll
                .set_offset_from_scrollbar(gpui::point(px(0.), -bar.max * progress.clamp(0., 1.)));
            cx.notify();
        }
    }

    fn end_scrollbar_drag(&mut self) {
        if self.scroll_grab.take().is_some() {
            self.list_scroll.scrollbar_drag_ended();
        }
    }

    fn scrollbar(&self, count: usize, more: bool, cx: &Context<Self>) -> Div {
        let scroll = self.list_scroll.clone();
        let actions = self.actions.clone();
        div()
            .absolute()
            .right_0()
            .top_0()
            .bottom_0()
            .w(px(14.))
            .child(
                canvas(
                    |_, _, _| (),
                    move |area, _, window, _| {
                        // Check after layout: the list also renders off-screen rows for overdraw.
                        let threshold = count.saturating_sub(LOAD_AHEAD + 1);
                        if more
                            && (scroll.logical_scroll_top().item_ix >= threshold
                                || scroll.item_is_below_viewport(threshold) == Some(false))
                        {
                            let _ = actions.unbounded_send(ModuleAction::Notifications(
                                NotificationAction::LoadMore,
                            ));
                        }
                        if let Some(bar) = Scrollbar::new(&scroll) {
                            let bounds = Bounds::new(
                                gpui::point(area.left() + px(5.), bar.top),
                                gpui::size(px(4.), bar.thumb),
                            );
                            window.paint_quad(
                                gpui::fill(bounds, theme::SCROLLBAR).corner_radii(px(2.)),
                            );
                        }
                    },
                )
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    let Some(bar) = Scrollbar::new(&this.list_scroll) else {
                        return;
                    };
                    this.pin(window, cx);
                    let offset = event.position.y - bar.top;
                    this.scroll_grab = Some(if offset >= px(0.) && offset < bar.thumb {
                        offset
                    } else {
                        bar.thumb / 2.
                    });
                    this.list_scroll.scrollbar_drag_started();
                    this.drag_scrollbar(event.position.y, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.end_scrollbar_drag()),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.end_scrollbar_drag()),
            )
    }

    fn notifications(&self, now: Instant, window: &mut Window, cx: &Context<Self>) -> Div {
        let expansion = self.inbox_width.value(now);
        if self.inbox_width.animating(now) {
            window.request_animation_frame();
        }
        let notifications = self.sources.notifications.read(cx);
        let count = notifications.visible().len();
        card()
            .absolute()
            .left(px(LIST_INSET * (1. - expansion)))
            .right_0()
            .top(px(
                (SEARCH_TOP + 48.) * (1. - expansion) + (DETAIL_HEIGHT + 12.) * expansion
            ))
            .bottom_0()
            .overflow_hidden()
            .occlude()
            .flex_col()
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.drag_scrollbar(event.position.y, cx)
            }))
            .when(count == 0, |card| {
                card.child(
                    div()
                        .flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .text_color(theme::MUTED)
                        .child(if notifications.unread() == 0 {
                            "All caught up"
                        } else {
                            "Loading…"
                        }),
                )
            })
            .when(count > 0, |card| {
                let first = self.list_scroll.logical_scroll_top().item_ix;
                let now = crate::store::now();
                card.child(
                    list(
                        self.list_scroll.clone(),
                        cx.processor(move |this, index: usize, _, cx| {
                            let notifications = this.sources.notifications.read(cx);
                            let visible = notifications.visible();
                            // Keep the read buttons aligned at the right edge while
                            // the visible rows fan out behind the expanding panel.
                            let i = index.saturating_sub(first).min(5);
                            let lag = 4. * expansion * (1. - expansion) * i as f32 * 9.;
                            Self::notification_row(&visible[index], notifications, now, cx)
                                .pl(px(8. + lag))
                                .into_any_element()
                        }),
                    )
                    .flex_1()
                    .w_full(),
                )
                .child(self.scrollbar(
                    count,
                    notifications.unread() > count && notifications.wants_more(),
                    cx,
                ))
            })
    }

    fn page(&self, view: View, window: &mut Window, cx: &mut Context<Self>) -> Div {
        match view {
            View::Level(module) => self.slider(module, window, cx),
            View::Clock => div().size_full().child(
                self.clock(cx)
                    .id("clock-view")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
            ),
            View::Search(_) => self.results(cx),
            View::Performance => self.performance(true, window, cx),
            // The inbox is a single persistent layer shared by both views.
            View::Notifications => div(),
            View::Dashboard => div()
                .w(px(LEFT_WIDTH))
                .h_full()
                .flex()
                .flex_col()
                .gap_3()
                .child(self.performance(false, window, cx))
                .child(self.controls(window, cx)),
        }
    }

    fn content(
        &mut self,
        now: Instant,
        clock: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut pages = div().relative().size_full();
        let layer = |view: View| {
            let top = match view {
                View::Level(_) => 0.,
                View::Clock => DETAIL_HEIGHT + 8.,
                View::Dashboard | View::Search(_) => SEARCH_TOP + 48.,
                View::Performance | View::Notifications => DETAIL_HEIGHT + 12.,
            };
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(top))
                .flex()
                .flex_col()
                .when(view == View::Clock, |layer| {
                    layer.h(px(CLOCK_HEIGHT - 32. - top))
                })
                .when(view != View::Clock, |layer| layer.bottom_0())
        };
        let mut opacity = 1.;
        if let Some((previous, start)) = self.previous {
            let duration = if self.view == View::Clock || previous == View::Clock {
                CLOCK_DURATION
            } else if self.view.detail() || previous.detail() {
                HERO_DURATION
            } else {
                fade::DURATION
            };
            let t = now.duration_since(start).as_secs_f32() / duration.as_secs_f32();
            if t < 1. {
                opacity = t * t * (3. - 2. * t);
                window.request_animation_frame();
                // Both pages may contain the same slider or profile button. Keep their
                // keyed state separate and let only the incoming page receive input.
                let outgoing = window
                    .with_element_namespace("outgoing", |window| self.page(previous, window, cx));
                pages = pages.child(
                    layer(previous)
                        .id("outgoing")
                        .opacity(1. - opacity)
                        .child(outgoing),
                );
            } else {
                self.previous = None;
            }
        }
        let incoming = layer(self.view)
            .id("current")
            .occlude()
            .opacity(opacity)
            .child(self.page(self.view, window, cx));
        let mut layout = pages.child(incoming);
        if matches!(self.view, View::Level(_)) {
            return layout;
        }
        // Keep one stationary field outside the page crossfade. Only fade the
        // field itself when entering or leaving a detail page without search.
        let from = self.previous.map_or(self.view, |(view, _)| view);
        let inbox_opacity = match (from.has_inbox(), self.view.has_inbox()) {
            (true, true) => 1.,
            (true, false) => 1. - opacity,
            (false, true) => opacity,
            _ => 0.,
        };
        if inbox_opacity > 0. {
            let inbox = self.notifications(now, window, cx).opacity(inbox_opacity);
            if self.view.has_inbox() {
                layout = layout.child(inbox);
            } else {
                layout = div().relative().size_full().child(inbox).child(layout);
            }
        }
        let field_opacity = match (from.detail(), self.view.detail()) {
            (false, false) => 1.,
            (false, true) => 1. - opacity,
            (true, false) => opacity,
            (true, true) => 0.,
        };
        if field_opacity > 0. {
            let focused = if self.view.detail() {
                from.search()
            } else {
                self.view.search()
            };
            layout = layout.child(
                self.search_field(focused, window, cx)
                    .opacity(field_opacity),
            );
        }
        layout.child(self.status(now, clock, window, cx))
    }
}

fn notification_age(elapsed_ms: i64) -> String {
    let minutes = elapsed_ms / 60_000;
    let (count, unit) = match minutes {
        ..1 => return "Just now".into(),
        1..60 => (minutes, "minute"),
        60..1440 => (minutes / 60, "hour"),
        _ => (minutes / 1440, "day"),
    };
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{plural} ago")
}

fn card() -> Div {
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .px(px(16.))
        .py(px(12.))
        .rounded(px(12.))
        .border_1()
        .border_color(theme::SEPARATOR)
        .bg(theme::CARD)
}

fn row() -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .h(px(26.))
        .px(px(4.))
}

fn percent_label(percent: Option<u32>) -> String {
    percent.map_or_else(|| "—".into(), |n| format!("{n}%"))
}

struct Slider {
    fill: Tween,
    track: Cell<Bounds<gpui::Pixels>>,
    // Don't carry fractional touchpad motion from one control to another.
    scroll: Cell<f32>,
}

struct SliderDrag {
    module: Module,
    track: Bounds<Pixels>,
    last: Option<Adjustment>,
}

impl Popup {
    pub fn bump_limit(&mut self, module: Module, steps: i32, cx: &mut Context<Self>) {
        if !self.is_open() || cx.reduce_motion() {
            return;
        }
        let level = match module {
            Module::Volume | Module::Microphone => self.audio_state(module, cx).map(|s| s.percent),
            Module::Brightness => self
                .sources
                .brightness
                .read(cx)
                .state
                .target
                .as_ref()
                .map(|s| s.percent),
            _ => None,
        };
        if matches!((level, steps.signum()), (Some(0), -1) | (Some(100), 1)) {
            // Let each pulse finish even with a fast keyboard repeat rate.
            if !self
                .limit_bump
                .is_some_and(|(m, start)| m == module && start.elapsed() < fade::DURATION)
            {
                self.limit_bump = Some((module, Instant::now()));
                cx.notify();
            }
        } else {
            self.limit_bump = None;
        }
    }

    fn drag_slider(&mut self, x: Pixels) {
        let Some(drag) = &mut self.slider_drag else {
            return;
        };
        let adjustment = Adjustment::at_fraction((x - drag.track.left()) / drag.track.size.width);
        if drag.last != Some(adjustment) {
            drag.last = Some(adjustment);
            let _ = self
                .actions
                .unbounded_send(ModuleAction::Adjust(drag.module, adjustment));
        }
    }

    fn slider(&self, module: Module, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (icon, color, percent) = match module {
            Module::Brightness => {
                let state = self.sources.brightness.read(cx).state.target.as_ref();
                (
                    Icon::Sun,
                    theme::BRIGHTNESS_ACCENT,
                    state.map(|b| b.percent),
                )
            }
            Module::Volume | Module::Microphone => {
                let state = self
                    .audio_state(module, cx)
                    .filter(|s| !s.output_name.is_empty());
                let muted = state.is_none_or(|v| v.muted);
                let icon = match (module, muted) {
                    (Module::Microphone, true) => Icon::MicOff,
                    (Module::Microphone, false) => Icon::Mic,
                    (_, true) => Icon::Muted,
                    (_, false) => Icon::Speaker,
                };
                let color = if muted {
                    theme::MUTED
                } else {
                    theme::VOLUME_ACCENT
                };
                (icon, color, state.map(|v| v.percent))
            }
            _ => unreachable!("only brightness and audio have sliders"),
        };
        let name = module.name();
        let now = Instant::now();
        let target = percent.unwrap_or_default().min(100) as f32 / 100.;
        let slider = window.use_keyed_state(name, cx, |_, _| Slider {
            fill: Tween::new(target, now).spring(),
            track: Cell::default(),
            scroll: Cell::default(),
        });
        let width = slider.update(cx, |slider, cx| {
            let tween = &mut slider.fill;
            if cx.reduce_motion() {
                tween.snap(target, now);
            } else {
                tween.set(target, now);
            }
            if tween.animating(now) {
                window.request_animation_frame();
            }
            tween.value(now).clamp(0., 1.)
        });
        let color = fade::color((gpui::ElementId::from(name), "color"), color, window, cx);
        // Stretch the painted track and handle, never the hit region or the hardware value.
        let mut stretch = 0.;
        if let Some((bumped, start)) = self.limit_bump
            && bumped == module
            && matches!(percent, Some(0 | 100))
            && !cx.reduce_motion()
        {
            let t = now.duration_since(start).as_secs_f32() / fade::DURATION.as_secs_f32();
            if t < 1. {
                stretch = 8. * (std::f32::consts::PI * t).sin() * (1. - t);
                window.request_animation_frame();
            }
        }
        let measured = slider.clone();
        let clicked = slider.clone();
        let track = div()
            .flex_1()
            // Include the entire handle in the hit target even at the endpoints.
            .mx(px(-6.))
            .px(px(6.))
            .h_full()
            .flex()
            .items_center()
            .cursor_pointer()
            .on_children_prepainted(move |children, _, cx| measured.read(cx).track.set(children[0]))
            .child(
                div().relative().w_full().h(px(6.)).child(
                    div()
                        .absolute()
                        .inset_0()
                        .when(target == 0., |track| track.left(px(-stretch)))
                        .when(target == 1., |track| track.right(px(-stretch)))
                        .rounded_full()
                        .bg(theme::SELECTED)
                        .child(div().h_full().w(relative(width)).rounded_full().bg(color))
                        .child(
                            div()
                                .absolute()
                                .top(px(-3.))
                                .left(relative(width))
                                .ml(px(-6.))
                                .size(px(12.))
                                .rounded_full()
                                .bg(color),
                        ),
                ),
            )
            .id(("track", module as usize))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let track = clicked.read(cx).track.get();
                    if track.size.width <= px(0.) || percent.is_none() {
                        return;
                    }
                    this.pin(window, cx);
                    // Keep a transient level display alive until the button is released.
                    this.level_timeout = None;
                    this.slider_drag = Some(SliderDrag {
                        module,
                        track,
                        last: None,
                    });
                    this.drag_slider(event.position.x);
                    cx.stop_propagation();
                }),
            );
        row()
            .on_scroll_wheel(
                cx.listener(move |this, event: &ScrollWheelEvent, window, cx| {
                    let scroll = &slider.read(cx).scroll;
                    let delta = scroll.get() + f32::from(event.delta.pixel_delta(px(24.)).y) / 24.;
                    let steps = delta.trunc() as i32;
                    scroll.set(delta - steps as f32);
                    if steps != 0 {
                        this.pin(window, cx);
                        let _ = this
                            .actions
                            .unbounded_send(ModuleAction::Adjust(module, Adjustment::Steps(steps)));
                    }
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .id(("icon", module as usize))
                    .relative()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(if self.view == View::Dashboard {
                        36.
                    } else {
                        24.
                    }))
                    .child(fade::background(("icon-hover", module as usize)))
                    .child(static_icon(icon, color))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pin(window, cx);
                        let _ = this.actions.unbounded_send(ModuleAction::Click(module));
                    })),
            )
            .child(track)
            .child(
                div()
                    .w(px(42.))
                    .text_right()
                    .text_color(color)
                    .child(percent_label(percent)),
            )
    }
}

impl Render for Popup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        // Avoid processing compositor events while the indicators aren't on screen.
        if self.view != View::Dashboard {
            self.casts = None;
        } else if self.casts.is_none() {
            self.casts = Some(cx.spawn(async |this, cx| {
                let events = crate::niri::screen_capture();
                futures::pin_mut!(events);
                while let Some(Ok(active)) = events.next().await {
                    let _ = this.update(cx, |this, cx| {
                        if this.capturing != active {
                            this.capturing = active;
                            cx.notify();
                        }
                    });
                }
            }));
        }
        self.menu_reveal.settle(now);
        let (progress, slide_progress) = if let Some(exit) = &self.closing {
            let t = now.duration_since(exit.start).as_secs_f32() / REVEAL_DURATION.as_secs_f32();
            if t >= 1. {
                window.defer(cx, |window, _| window.remove_window());
                return div();
            }
            // Accelerate away instead of losing almost all opacity on the first frame.
            (
                exit.from * (1. - t * t * (3. - 2. * t)),
                exit.slide_from * (1. - t),
            )
        } else {
            self.reveal.set(true, cx.reduce_motion(), now);
            self.reveal.settle(now);
            (self.reveal.progress(now), self.reveal.linear(now))
        };
        // Ease both ends so a slow first frame doesn't skip most of the resize.
        // The panel, clock face and blur all follow the same reversible progress.
        self.clock_size.settle(now);
        let t = self.clock_size.linear(now);
        let compact = t * t * (3. - 2. * t);
        // Clock mode has its own size transition.
        let scale = if self.view == View::Clock || compact > 0. {
            1.
        } else {
            0.8 + 0.2 * progress
        };
        // Keep the bottom edge anchored when switching to the compact clock.
        let margin = px(if matches!(self.view, View::Level(_)) {
            0.
        } else {
            SHADOW_MARGIN
        });
        let surface = window.viewport_size();
        let viewport = gpui::size(surface.width - margin * 2., surface.height - margin * 2.);
        if self.clock_size.animating() {
            window.request_animation_frame();
        }
        let inset_x = (viewport.width - px(CLOCK_WIDTH)) * (compact / 2.);
        let inset_y = (viewport.height - px(CLOCK_HEIGHT)) * compact;
        let slide = if matches!(self.view, View::Level(_)) {
            px(0.)
        } else {
            // The opacity curve is deliberately fast; let the slide settle more gradually.
            px(36. * (1. - slide_progress).powi(2))
        };
        let panel = Bounds::from_corners(
            gpui::point(margin + inset_x, margin + inset_y + slide),
            gpui::point(
                margin + viewport.width - inset_x,
                margin + viewport.height + slide,
            ),
        );
        if self.is_open() && !self.reveal.animating() && !self.clock_size.animating() {
            self.center_pointer(panel.center(), window, cx);
        }
        // Keep the card solid through the exit fade, even after releasing focus.
        if self.is_open() {
            let target = f32::from(self.sticky());
            if cx.reduce_motion() {
                self.elevation.snap(target, now);
            } else {
                self.elevation.set(target, now);
            }
        }
        let elevation = self.elevation.value(now);
        let follow = !matches!(self.view, View::Level(_)) && !cx.reduce_motion();
        let pointer = window.mouse_position();
        let target = if follow && window.is_window_hovered() && panel.contains(&pointer) {
            let offset = pointer - panel.center();
            [
                2. * (offset.x / panel.size.width),
                2. * (offset.y / panel.size.height),
            ]
        } else {
            [0.; 2]
        };
        let mut perspective = [0.; 2];
        for (i, axis) in self.tilt.iter_mut().enumerate() {
            if cx.reduce_motion() {
                axis.snap(0., now);
            } else {
                axis.set(target[i], now);
            }
            perspective[i] = PERSPECTIVE * axis.value(now);
        }
        if progress < 1. || perspective != [0.; 2] {
            window.set_frame_effect(
                scale,
                progress,
                px(3. * (1. - progress)),
                perspective,
                panel.center(),
            );
        }
        if self.closing.is_some()
            || self.reveal.animating()
            || self.elevation.animating(now)
            || self.tilt.iter().any(|axis| axis.animating(now))
        {
            window.request_animation_frame();
        }
        // The compositor blurs the desktop independently of the content shader.
        let bounds = Bounds::centered_at(
            panel.center(),
            gpui::size(panel.size.width * scale, panel.size.height * scale),
        );
        let blur_bounds = (elevation < 1.).then_some(bounds);
        if self.blur_bounds != blur_bounds {
            if let Some(blur) = &mut self.blur {
                blur.set_region(
                    blur_bounds
                        .map_or_else(Vec::new, |bounds| rounded_rows(bounds, RADIUS * scale)),
                );
            }
            self.blur_bounds = blur_bounds;
        }
        if self.input_bounds != Some(panel) {
            if self.is_open() {
                window.set_input_region(Some(&[panel]));
            }
            self.input_bounds = Some(panel);
        }
        let background = theme::BACKGROUND;
        let outline = panel.dilate(px(CARD_BORDER));
        let panel = div()
            .absolute()
            .left(panel.origin.x)
            .top(panel.origin.y)
            .w(panel.size.width)
            .h(panel.size.height)
            .overflow_hidden()
            .rounded(px(RADIUS))
            .bg(gpui::Rgba {
                a: background.a + (1. - background.a) * elevation,
                ..background
            })
            .when(elevation > 0., |card| {
                card.shadow(vec![
                    BoxShadow::new(
                        px(0.),
                        px(7. * elevation),
                        gpui::black().opacity(0.35 * elevation),
                    )
                    .blur_radius(px(18.)),
                ])
            })
            .font_family(theme::FONT)
            .text_size(px(14.))
            .text_color(theme::FOREGROUND)
            .when_some(self.focus.as_ref(), |root, focus| root.track_focus(focus))
            .on_modifiers_changed(
                cx.listener(|this, event: &gpui::ModifiersChangedEvent, _, _| {
                    let m = event.modifiers;
                    if m.platform && (m.shift || m.control || m.alt || m.function) {
                        this.mod_tap = false;
                    }
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.mod_tap = false;
                match (this.view, event.keystroke.key.as_str()) {
                    (_, "escape") if event.keystroke.modifiers.platform => this.dismiss(window, cx),
                    (_, "escape") if !event.is_held => this.back(window, cx),
                    (_, "escape") => {}
                    (View::Search(_), "enter") => this.choose(None, window, cx),
                    (View::Search(_), _) => Launcher::edit(&this.sources.launcher, event, cx),
                    _ => {}
                }
            }))
            .child(
                div()
                    .absolute()
                    .left(-inset_x)
                    .top_0()
                    .w(viewport.width)
                    .h(viewport.height)
                    .p(px(16.))
                    .child(self.content(now, compact, window, cx)),
            );
        div()
            .size_full()
            .relative()
            .when(elevation > 0., |root| {
                // Paint outside the panel without changing its layout or hit targets.
                root.child(
                    div()
                        .absolute()
                        .left(outline.origin.x)
                        .top(outline.origin.y)
                        .w(outline.size.width)
                        .h(outline.size.height)
                        .rounded(px(RADIUS + CARD_BORDER))
                        .border(px(CARD_BORDER))
                        .border_color(theme::FOREGROUND.opacity(0.55 * elevation)),
                )
            })
            .child(panel)
            .map(|root| {
                // Capture across children and outside the track, even with motion disabled.
                let popup = cx.weak_entity();
                root.child(
                    canvas(
                        |_, _, _| (),
                        move |_, _, window, _| {
                            let moving = popup.clone();
                            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                                if phase == DispatchPhase::Capture && (follow || event.dragging()) {
                                    let _ = moving.update(cx, |this, cx| {
                                        if event.dragging() {
                                            this.drag_slider(event.position.x);
                                        }
                                        if follow {
                                            cx.notify();
                                        }
                                    });
                                }
                            });
                            window.on_mouse_event(
                                move |event: &MouseUpEvent, phase, window, cx| {
                                    if phase == DispatchPhase::Capture
                                        && event.button == MouseButton::Left
                                    {
                                        let _ = popup.update(cx, |this, cx| {
                                            if this.slider_drag.is_some() {
                                                this.drag_slider(event.position.x);
                                                this.slider_drag = None;
                                                if let View::Level(module) = this.view {
                                                    this.show_level(module, window, cx);
                                                }
                                            }
                                        });
                                    }
                                },
                            );
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            })
    }
}
