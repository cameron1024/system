//! The shell owns the performance samples, not the short-lived popup.
use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Instant;

use gpui::Bounds;
use gpui::Context;
use gpui::Div;
use gpui::Entity;
use gpui::IntoElement;
use gpui::MouseMoveEvent;
use gpui::PathBuilder;
use gpui::Pixels;
use gpui::Render;
use gpui::Rgba;
use gpui::Window;
use gpui::canvas;
use gpui::div;
use gpui::point;
use gpui::prelude::*;
use gpui::px;

use crate::animated_icon::Icon;
use crate::animated_icon::static_icon;
use crate::data_source::Data;
use crate::data_source::battery::Battery;
use crate::data_source::clock::Clock;
use crate::data_source::power_profile::PowerProfile;
use crate::data_source::power_profile::Profile;
use crate::data_source::system::System;
use crate::data_source::system::SystemStats;
use crate::data_source::system::rate_label;
use crate::fade;
use crate::profile_icon;
use crate::theme;
use crate::tooltip::popup_tooltip;

const TICKS: [u32; 5] = [100, 75, 50, 25, 0];
const PLOT_HEIGHT: f32 = 168.;
const LABEL_HEIGHT: f32 = 16.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    Battery,
    Cpu,
    Ram,
    Disk,
    Watches,
    Network,
}

impl Metric {
    pub fn name(self) -> &'static str {
        match self {
            Self::Battery => "Battery",
            Self::Cpu => "CPU",
            Self::Ram => "RAM",
            Self::Disk => "Disk",
            Self::Watches => "File watches",
            Self::Network => "Network (upload + download)",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Battery => Icon::BatteryMedium,
            Self::Cpu => Icon::Cpu,
            Self::Ram => Icon::Memory,
            Self::Disk => Icon::Disk,
            Self::Watches => Icon::FileSearch,
            Self::Network => Icon::Network,
        }
    }

    pub fn reading(self, stats: &SystemStats) -> Option<(u64, Rgba)> {
        let percent = match self {
            Self::Cpu => stats.cpu,
            Self::Ram => stats.memory,
            Self::Disk => stats.disk,
            Self::Watches => {
                let (count, limit) = stats.watches?;
                return Some((count, theme::usage((count * 100 / limit.max(1)) as u32)));
            }
            Self::Network => return Some((stats.bandwidth?, theme::palette::BLUE)),
            Self::Battery => unreachable!("battery has its own sampling interval"),
        };
        Some((percent.into(), theme::usage(percent)))
    }

    pub fn label(self, value: u64) -> String {
        match self {
            Self::Watches => value.to_string(),
            Self::Network => rate_label(value),
            _ => format!("{value}%"),
        }
    }

    fn ceiling(self, peak: u64) -> u64 {
        match self {
            Self::Network | Self::Watches => {
                let step = 10_u64.pow(peak.max(1).ilog10().saturating_sub(1)) * 4;
                peak.max(1).div_ceil(step) * step
            }
            _ => 100,
        }
    }
}

struct Sample {
    at: i64,
    percent: u32,
    profile: Profile,
    rate: Option<u64>,
}

impl Sample {
    fn tint(&self) -> Rgba {
        match self.profile {
            Profile::PowerSaver => theme::palette::GREEN,
            Profile::Balanced => theme::palette::YELLOW,
            Profile::Performance => theme::palette::PURPLE,
            Profile::Unknown(_) => theme::MUTED,
        }
    }
}

pub struct PowerHistory {
    clock: Entity<Data<Clock>>,
    battery: Entity<Data<Battery>>,
    power: Entity<Data<PowerProfile>>,
    samples: Vec<Sample>,
    usage: VecDeque<(i64, SystemStats)>,
    selected: Metric,
    previous: Option<(Metric, Instant)>,
    rate: Option<u64>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    hover: Option<f32>,
}

impl PowerHistory {
    pub fn new(
        clock: &Entity<Data<Clock>>,
        power: &Entity<Data<PowerProfile>>,
        battery: &Entity<Data<Battery>>,
        system: &Entity<Data<System>>,
        cx: &mut Context<Self>,
    ) -> Self {
        // Fifteen minutes at the system source's existing two-second cadence
        // gives roughly one sample per horizontal pixel. No extra polling.
        cx.observe(system, |this, system, cx| {
            let Some(stats) = system.read(cx).state.known.clone() else {
                return;
            };
            let at = jiff::Timestamp::now().as_second();
            while this.usage.front().is_some_and(|(t, _)| *t < at - 15 * 60) {
                this.usage.pop_front();
            }
            while this.usage.back().is_some_and(|(t, _)| *t >= at) {
                this.usage.pop_back();
            }
            this.usage.push_back((at, stats));
            cx.notify();
        })
        .detach();
        // Reuse the clock's minute tick. Power events between ticks are recorded too.
        cx.observe(clock, |this, _, cx| this.sample_panel(cx))
            .detach();
        cx.observe(power, |this, _, cx| this.record(cx)).detach();
        cx.observe(battery, |this, _, cx| {
            if this.samples.is_empty() {
                this.sample_panel(cx);
            }
            this.record(cx);
        })
        .detach();
        Self {
            clock: clock.clone(),
            power: power.clone(),
            battery: battery.clone(),
            samples: Vec::new(),
            usage: VecDeque::new(),
            selected: Metric::Battery,
            previous: None,
            rate: None,
            bounds: Rc::default(),
            hover: None,
        }
    }

    fn sample_panel(&self, cx: &mut Context<Self>) {
        if self.battery.read(cx).state.known.is_some() {
            cx.spawn(async |this, cx| {
                let rate = crate::niri::panel_rate().await;
                let _ = this.update(cx, |this, cx| {
                    this.rate = rate;
                    this.record(cx);
                });
            })
            .detach();
        }
    }

    fn record(&mut self, cx: &mut Context<Self>) {
        let Some(battery) = &self.battery.read(cx).state.known else {
            return;
        };
        let Some(profile) = &self.power.read(cx).state.known else {
            return;
        };
        let at = jiff::Timestamp::now().as_second();
        self.samples.retain(|s| s.at >= at - 6 * 3600 && s.at < at);
        if self.samples.last().is_some_and(|s| {
            s.at / 60 == at / 60
                && s.percent == battery.percent
                && s.profile == *profile
                && s.rate == self.rate
        }) {
            return;
        }
        self.samples.push(Sample {
            at,
            percent: battery.percent,
            profile: profile.clone(),
            rate: self.rate,
        });
        cx.notify();
    }

    fn selector(
        &self,
        metric: Metric,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let reading = match metric {
            Metric::Battery => self
                .battery
                .read(cx)
                .state
                .target
                .as_ref()
                .map(|b| (u64::from(b.percent), theme::BATTERY_ACCENT)),
            _ => self
                .usage
                .back()
                .and_then(|(_, stats)| metric.reading(stats)),
        };
        let tint = reading.map_or(theme::MUTED, |(_, tint)| tint);
        let tint = fade::color(metric.name(), tint, window, cx);
        div()
            .id(metric.name())
            .relative()
            .cursor_pointer()
            .h(px(33.))
            .text_size(px(13.))
            .when(window.is_window_hovered(), |button| {
                button.tooltip(popup_tooltip(metric.name(), tint))
            })
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .child(
                fade::background("highlight")
                    .selected(metric == self.selected)
                    .radius(px(8.)),
            )
            .child(static_icon(metric.icon(), tint))
            .child(
                div()
                    .flex_1()
                    .text_right()
                    .text_color(tint)
                    .child(reading.map_or_else(|| "—".into(), |(value, _)| metric.label(value))),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.selected != metric {
                    this.previous = (!cx.reduce_motion()).then(|| (this.selected, Instant::now()));
                    this.selected = metric;
                    this.hover = None;
                    cx.notify();
                }
            }))
    }

    fn graph(&self, metric: Metric, cx: &Context<Self>) -> Div {
        let graph = div().absolute().inset_0().flex().flex_col().gap_2();
        let readings: Vec<_> = match metric {
            Metric::Battery => self
                .samples
                .iter()
                .enumerate()
                .map(|(i, s)| (s.at, u64::from(s.percent), s.tint(), i))
                .collect(),
            _ => self
                .usage
                .iter()
                .enumerate()
                .filter_map(|(i, (at, stats))| {
                    let (value, tint) = metric.reading(stats)?;
                    Some((*at, value, tint, i))
                })
                .collect(),
        };
        let (Some(&(start, ..)), Some(&(end, ..))) = (readings.first(), readings.last()) else {
            return graph
                .items_center()
                .justify_center()
                .text_color(theme::MUTED)
                .child(format!("Waiting for {} data…", metric.name()));
        };
        let span = (end - start).max(1);
        let ceiling = metric.ceiling(readings.iter().map(|s| s.1).max().unwrap());
        let zone = self
            .clock
            .read(cx)
            .state
            .target
            .as_ref()
            .map_or(jiff::tz::TimeZone::UTC, |clock| clock.zone.clone());
        let time = |at| {
            jiff::Timestamp::from_second(at)
                .unwrap()
                .to_zoned(zone.clone())
                .strftime("%H:%M")
                .to_string()
        };
        let hovered = self.hover.and_then(|x| {
            let at = start + (x * span as f32).round() as i64;
            readings.iter().min_by_key(|s| s.0.abs_diff(at))
        });
        let label = div()
            .flex()
            .items_center()
            .gap_2()
            .h(px(18.))
            .text_size(px(13.))
            .text_color(theme::MUTED);
        let label = if let Some(&(at, value, tint, index)) = hovered {
            let label = label.child(time(at)).child(metric.label(value));
            if metric == Metric::Battery {
                let sample = &self.samples[index];
                label
                    .child(static_icon(profile_icon::icon(Some(&sample.profile)), tint))
                    .child(
                        div()
                            .text_color(sample.tint())
                            .child(sample.profile.label().to_owned()),
                    )
                    .when_some(sample.rate, |label, rate| {
                        label.child(format!("{:.0} Hz", rate as f64 / 1000.))
                    })
            } else {
                let stats = &self.usage[index].1;
                let detail = match metric {
                    Metric::Cpu => stats.cpu_temperature_label(),
                    Metric::Ram => stats.memory_label(),
                    Metric::Disk => format!("{} free", stats.disk_free_label()),
                    Metric::Watches => format!("of {} watches", stats.watches.unwrap().1),
                    Metric::Network => metric.name().to_owned(),
                    Metric::Battery => unreachable!(),
                };
                label.child(div().text_color(tint).child(detail))
            }
        } else {
            label
                .justify_between()
                .child(time(start))
                .child(static_icon(metric.icon(), theme::MUTED))
                .child(time(end))
        };
        let x = |at| (at - start) as f32 / span as f32;
        let marker = hovered.map(|s| x(s.0));
        let points: Vec<_> = readings
            .into_iter()
            .map(|(at, value, tint, _)| (x(at), value as f32 / ceiling as f32, tint))
            .collect();
        let bounds = self.bounds.clone();
        let plot = canvas(
            move |area, _, _| bounds.set(area),
            move |area, _, window, _| {
                let pos = |x: f32, y: f32| {
                    point(
                        area.left() + area.size.width * x,
                        area.bottom() - area.size.height * y,
                    )
                };
                let mut line = |from, to, width, colour: Rgba| {
                    let mut path = PathBuilder::stroke(px(width));
                    path.move_to(from);
                    path.line_to(to);
                    if let Ok(path) = path.build() {
                        window.paint_path(path, colour);
                    }
                };
                for tick in TICKS {
                    let y = tick as f32 / 100.;
                    line(pos(0., y), pos(1., y), 1., theme::MODULE_HOVER);
                }
                if let Some(x) = marker {
                    line(pos(x, 0.), pos(x, 1.), 1., theme::FOREGROUND);
                }
                let &(x, y, tint) = points.last().unwrap();
                line(
                    pos(x, y) - point(px(2.), px(0.)),
                    pos(x, y) + point(px(2.), px(0.)),
                    4.,
                    tint,
                );
                // Tessellate each run of the same colour once.
                let mut start = 0;
                while start + 1 < points.len() {
                    let (x, y, tint) = points[start];
                    let mut path = PathBuilder::stroke(px(2.));
                    let mut fill = PathBuilder::fill();
                    fill.move_to(pos(x, 0.));
                    fill.line_to(pos(x, y));
                    path.move_to(pos(x, y));
                    while start + 1 < points.len() && points[start].2 == tint {
                        start += 1;
                        let next = pos(points[start].0, points[start].1);
                        path.line_to(next);
                        fill.line_to(next);
                    }
                    fill.line_to(pos(points[start].0, 0.));
                    fill.close();
                    if let Ok(fill) = fill.build() {
                        window.paint_path(fill, tint.opacity(0.18));
                    }
                    if let Ok(path) = path.build() {
                        window.paint_path(path, tint);
                    }
                }
            },
        )
        .w_full()
        .h(px(PLOT_HEIGHT));
        let axis = div()
            .h(px(PLOT_HEIGHT + LABEL_HEIGHT))
            .flex()
            .flex_col()
            .justify_between()
            .text_size(px(12.))
            .line_height(px(LABEL_HEIGHT))
            .text_color(theme::MUTED)
            .children(TICKS.map(|tick| {
                div()
                    .text_right()
                    .child(metric.label(ceiling * u64::from(tick) / 100))
            }));
        graph.flex_row().gap_3().child(axis).child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap_2()
                .mt(px(LABEL_HEIGHT / 2.))
                .child(plot)
                .child(label),
        )
    }
}

impl Render for PowerHistory {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let controls = div()
            .w(px(112.))
            .flex()
            .flex_col()
            .justify_between()
            .children(
                [
                    Metric::Battery,
                    Metric::Cpu,
                    Metric::Ram,
                    Metric::Disk,
                    Metric::Watches,
                    Metric::Network,
                ]
                .map(|metric| self.selector(metric, window, cx)),
            );
        let mut graph = div()
            .id("history")
            .relative()
            .flex_1()
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let area = this.bounds.get();
                let x = (event.position.x - area.left()) / area.size.width.max(px(1.));
                this.hover = Some(x.clamp(0., 1.));
                cx.notify();
            }))
            .on_hover(cx.listener(|this, hovered, _, cx| {
                if !hovered {
                    this.hover = None;
                    cx.notify();
                }
            }));
        let mut opacity = 1.;
        if let Some((previous, start)) = self.previous {
            let t = start.elapsed().as_secs_f32() / fade::DURATION.as_secs_f32();
            if t < 1. {
                opacity = t * t * (3. - 2. * t);
                graph = graph.child(self.graph(previous, cx).opacity(1. - opacity));
                window.request_animation_frame();
            } else {
                self.previous = None;
            }
        }
        div()
            .flex()
            .h(px(PLOT_HEIGHT + LABEL_HEIGHT / 2. + 28.))
            .gap_3()
            .child(controls)
            .child(graph.child(self.graph(self.selected, cx).opacity(opacity)))
    }
}
