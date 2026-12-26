use super::pages::{BORDER, SURFACE, Workspace};
use super::*;
use crate::draw::rgb;
use crate::metrics::{Device, DeviceKind, Sample, byte_rate, net_rate, percent};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;

const CPU: u32 = rgb(62, 177, 210);
const MEMORY: u32 = rgb(69, 139, 235);
const DISK: u32 = rgb(133, 188, 60);
const NETWORK: u32 = rgb(232, 95, 140);
const GPU: u32 = rgb(191, 101, 214);
const COMMIT: u32 = rgb(255, 165, 61);
const MUTED: u32 = rgb(126, 126, 126);
const LABEL: u32 = rgb(198, 198, 198);
const TITLE: u32 = rgb(245, 245, 245);
const MINUTE: Duration = Duration::from_secs(60);

pub(super) struct Point {
    at: Instant,
    a: Option<f64>,
    b: Option<f64>,
}

impl Workspace {
    pub(super) fn record_plots(&mut self, snapshot: &Snapshot, sample: &Sample) {
        let now = Instant::now();
        let mut push = |key: &str, a: Option<f64>, b: Option<f64>| {
            let plot = self.plots.entry(key.into()).or_default();
            plot.push_back(Point { at: now, a, b });
            while plot
                .front()
                .is_some_and(|p| now.duration_since(p.at) > MINUTE)
            {
                plot.pop_front();
            }
        };
        push("cpu", sample.cpu, None);
        let commit = (snapshot.summary.commit_limit > 0).then(|| {
            snapshot.summary.commit_total as f64 / snapshot.summary.commit_limit as f64 * 100.0
        });
        push("memory", Some(snapshot.summary.percent as f64), commit);
        for d in &sample.devices {
            if d.kind == DeviceKind::Network {
                push(&d.key, d.input, d.output);
            } else {
                push(&d.key, d.percent, None);
            }
        }
        self.plots.retain(|_, points| {
            points
                .back()
                .is_some_and(|p| now.duration_since(p.at) <= MINUTE)
        });
    }
}

impl AppState {
    pub(super) fn paint_performance(&mut self, dc: HDC, area: Rect) {
        let snapshot = self.snap.clone();
        let dev = self
            .workspace
            .sample
            .devices
            .iter()
            .find(|d| d.key == self.workspace.device);
        if self.workspace.device != "cpu"
            && self.workspace.device != "memory"
            && dev.is_none()
            && snapshot.is_some()
        {
            self.workspace.device = "memory".into();
        }
        let left = Rect::new(
            area.l + self.px(10.0),
            area.t + self.px(12.0),
            area.l + self.px(186.0),
            area.b - self.px(12.0),
        );
        let cards = self.workspace.sample.devices.len() + 2;
        let card_h = self.px(58.0);
        self.workspace.perf_offset = self
            .workspace
            .perf_offset
            .min((cards as i32 * card_h - left.h()).max(0));
        let clip = clip_push(dc, left);
        let used = snapshot
            .as_ref()
            .map(|s| data::fmt1(s.summary.used as f64 / data::GB as f64))
            .unwrap_or_else(|| "n/a".into());
        let total = snapshot
            .as_ref()
            .map(|s| fmt_bytes(s.summary.total))
            .unwrap_or_else(|| "n/a".into());
        let cpu_mhz = self
            .workspace
            .sample
            .cpu_mhz
            .map(|v| format!(" {} GHz", data::fmt1(v / 1000.0)))
            .unwrap_or_default();
        let mut cards = vec![
            (
                "cpu".to_string(),
                "CPU".to_string(),
                format!("{}{cpu_mhz}", percent(self.workspace.sample.cpu)),
                String::new(),
                CPU,
            ),
            (
                "memory".to_string(),
                "Memory".to_string(),
                format!(
                    "{used}/{total} ({})",
                    percent(snapshot.as_ref().map(|s| s.summary.percent as f64))
                ),
                String::new(),
                MEMORY,
            ),
        ];
        cards.extend(self.workspace.sample.devices.iter().map(|d| {
            let status = if d.kind == DeviceKind::Network {
                crate::i18n::format(
                    "U: {}  D: {}",
                    &[&rate_number(d.output), &net_rate(d.input)],
                )
            } else {
                percent(d.percent)
            };
            let detail = if d.kind == DeviceKind::Disk {
                d.detail.split(" · ").next().unwrap_or(&d.detail).into()
            } else {
                d.detail.clone()
            };
            (
                d.key.clone(),
                d.name.clone(),
                status,
                detail,
                device_color(d.kind),
            )
        }));
        for (i, (key, title, status, detail, color)) in cards.iter().enumerate() {
            let y = left.t + i as i32 * card_h - self.workspace.perf_offset;
            let r = Rect::new(left.l, y, left.r, y + card_h - self.px(3.0));
            if r.b <= left.t || r.t >= left.b {
                continue;
            }
            let hit = Hit::Device(key.clone());
            if self.workspace.device == *key || self.hover.as_ref() == Some(&hit) {
                fill_rect(dc, r, rgb(41, 41, 41));
            }
            let chart = Rect::new(
                r.l + self.px(2.0),
                r.t + self.px(5.0),
                r.l + self.px(59.0),
                r.b - self.px(5.0),
            );
            let samples = self.workspace.plots.get(key);
            draw_plot(
                dc,
                chart,
                samples,
                *color,
                if *color == NETWORK {
                    net_scale(samples)
                } else {
                    100.0
                },
                false,
                None,
                true,
            );
            let x = chart.r + self.px(8.0);
            self.label(
                dc,
                title,
                Rect::new(x, r.t + self.px(2.0), r.r - 3, r.t + self.px(23.0)),
                self.fonts.ui15s,
                TITLE,
                false,
            );
            if !detail.is_empty() {
                self.label(
                    dc,
                    detail,
                    Rect::new(x, r.t + self.px(22.0), r.r - 3, r.t + self.px(37.0)),
                    self.fonts.ui10,
                    LABEL,
                    false,
                );
            }
            let top = r.t + self.px(if detail.is_empty() { 23.0 } else { 37.0 });
            self.label(
                dc,
                status,
                Rect::new(x, top, r.r - 3, r.b),
                self.fonts.ui10,
                LABEL,
                false,
            );
            self.hits
                .push((Rect::new(r.l, r.t.max(left.t), r.r, r.b.min(left.b)), hit));
        }
        clip_pop(dc, clip);

        let key = self.workspace.device.as_str();
        let details = self.workspace.sample.devices.iter().find(|d| d.key == key);
        let (title, subtitle, chart_title, color) = match details {
            Some(d) => (
                d.name.as_str(),
                d.detail.clone(),
                match d.kind {
                    DeviceKind::Disk => "Active time",
                    DeviceKind::Network => "Transfer rate",
                    DeviceKind::Gpu => "Busiest GPU engine",
                },
                device_color(d.kind),
            ),
            None if key == "cpu" => (
                "CPU",
                self.workspace.cpu_name.clone(),
                "Usage percent",
                CPU,
            ),
            _ => {
                let size = if self.workspace.sample.installed == 0 {
                    total
                } else {
                    fmt_bytes(self.workspace.sample.installed)
                };
                let kind = self.workspace.memory_hardware.kind;
                (
                    "Memory",
                    if kind.is_empty() {
                        size
                    } else {
                        format!("{size} {kind}")
                    },
                    "Memory usage",
                    MEMORY,
                )
            }
        };
        let right = Rect::new(
            left.r + self.px(22.0),
            left.t + self.px(1.0),
            area.r - self.px(23.0),
            area.b - self.px(17.0),
        );
        let title_rect = Rect::new(right.l, right.t, right.r, right.t + self.px(39.0));
        self.label(dc, title, title_rect, self.fonts.ui28, TITLE, false);
        self.label(
            dc,
            &subtitle,
            Rect::new(right.l + right.w() / 4, title_rect.t, right.r, title_rect.b),
            self.fonts.ui13,
            TITLE,
            true,
        );
        let plot_top = title_rect.b + self.px(17.0);
        let footer = if key == "memory" {
            let rows = 10usize.div_ceil(self.stat_columns(right));
            self.px(91.0 + 41.0 * rows as f32)
        } else {
            self.px(126.0)
        };
        let plot = Rect::new(
            right.l,
            plot_top,
            right.r,
            (right.b - footer).max(plot_top + self.px(115.0)),
        );
        let samples = self.workspace.plots.get(key);
        let scale = if color == NETWORK {
            net_scale(samples)
        } else {
            100.0
        };
        let axis = if color == NETWORK {
            net_rate(Some(scale))
        } else if key == "memory" {
            snapshot
                .as_ref()
                .map(|s| fmt_bytes(s.summary.total))
                .unwrap_or_default()
        } else {
            "100%".into()
        };
        self.label(
            dc,
            chart_title,
            Rect::new(right.l, title_rect.b, right.r, plot.t),
            self.fonts.ui11,
            LABEL,
            false,
        );
        self.label(
            dc,
            &axis,
            Rect::new(right.l, title_rect.b, right.r, plot.t),
            self.fonts.ui11,
            LABEL,
            true,
        );
        draw_plot(
            dc,
            plot,
            samples,
            color,
            scale,
            true,
            (key == "memory").then_some(COMMIT),
            true,
        );
        let time_label = Rect::new(
            plot.l,
            plot.b + self.px(2.0),
            plot.r,
            plot.b + self.px(20.0),
        );
        self.label(dc, "60 seconds", time_label, self.fonts.ui10, LABEL, false);
        self.label(dc, "0", time_label, self.fonts.ui10, LABEL, true);
        if key == "memory" && plot.w() > self.px(260.0) {
            let mid = plot.l + plot.w() / 2;
            let cy = (time_label.t + time_label.b) / 2;
            hline(dc, mid - self.px(58.0), mid - self.px(44.0), cy, MEMORY, 2);
            self.label(
                dc,
                "RAM",
                Rect::new(
                    mid - self.px(39.0),
                    time_label.t,
                    mid - self.px(8.0),
                    time_label.b,
                ),
                self.fonts.ui10,
                LABEL,
                false,
            );
            hline(dc, mid + self.px(8.0), mid + self.px(22.0), cy, COMMIT, 2);
            self.label(
                dc,
                "Commit",
                Rect::new(
                    mid + self.px(27.0),
                    time_label.t,
                    mid + self.px(80.0),
                    time_label.b,
                ),
                self.fonts.ui10,
                LABEL,
                false,
            );
        }
        let y = time_label.b + self.px(4.0);
        match details {
            Some(device) => self.device_stats(dc, right, y, device),
            None if key == "cpu" => {
                let speed = self
                    .workspace
                    .sample
                    .cpu_mhz
                    .map(|value| format!("{} GHz", data::fmt1(value / 1000.0)))
                    .unwrap_or_else(|| "n/a".into());
                let (processes, threads, handles) = snapshot.as_ref().map_or((0, 0, 0), |s| {
                    (
                        s.summary.proc_count as u64,
                        s.summary.threads,
                        s.summary.handles,
                    )
                });
                self.stats(
                    dc,
                    right,
                    y,
                    &[
                        ("Usage", percent(self.workspace.sample.cpu)),
                        ("Speed", speed),
                        ("Processes", fmt_int(processes)),
                        ("Threads", fmt_int(threads)),
                        ("Handles", fmt_int(handles)),
                        ("Uptime", uptime(unsafe { GetTickCount64() } / 1000)),
                    ],
                );
            }
            None => {
                if let Some(snapshot) = snapshot.as_ref() {
                    let s = &snapshot.summary;
                    let available = s.total.saturating_sub(s.used);
                    self.label(
                        dc,
                        "Memory composition",
                        Rect::new(right.l, y, right.r, y + self.px(17.0)),
                        self.fonts.ui11,
                        LABEL,
                        false,
                    );
                    let composition =
                        Rect::new(right.l, y + self.px(19.0), right.r, y + self.px(57.0));
                    round_rect(dc, composition, 0, None, Some((MEMORY, 1)));
                    if s.total > 0 {
                        let edge = composition.l
                            + 1
                            + ((composition.w() - 2) as f64 * s.used as f64 / s.total as f64)
                                .round() as i32;
                        fill_rect(
                            dc,
                            Rect::new(
                                composition.l + 1,
                                composition.t + 1,
                                edge,
                                composition.b - 1,
                            ),
                            blend(SURFACE, MEMORY, 0.18),
                        );
                        vline(
                            dc,
                            edge.min(composition.r - 1),
                            composition.t,
                            composition.b,
                            MEMORY,
                            1,
                        );
                    }
                    let compressed = snapshot
                        .groups
                        .iter()
                        .find(|g| matches!(g.key.as_str(), "memory compression" | "memcompression"))
                        .map(|g| g.ram);
                    let used = compressed.map_or_else(
                        || fmt_bytes(s.used),
                        |v| format!("{} ({})", fmt_bytes(s.used), fmt_bytes(v)),
                    );
                    let hardware = &self.workspace.memory_hardware;
                    let slots = if hardware.slots == 0 {
                        "n/a".into()
                    } else {
                        format!("{} / {}", hardware.installed, hardware.slots)
                    };
                    let speed = if hardware.speed == 0 {
                        "n/a".into()
                    } else {
                        format!("{} MT/s", hardware.speed)
                    };
                    self.stats(
                        dc,
                        right,
                        y + self.px(67.0),
                        &[
                            ("In use (compressed)", used),
                            ("Available", fmt_bytes(available)),
                            (
                                "Committed",
                                format!(
                                    "{}/{}",
                                    fmt_bytes(s.commit_total),
                                    fmt_bytes(s.commit_limit)
                                ),
                            ),
                            ("Cached", fmt_bytes(s.cache)),
                            ("Paged pool", fmt_bytes(s.paged)),
                            ("Nonpaged pool", fmt_bytes(s.nonpaged)),
                            (
                                "Hardware reserved",
                                if self.workspace.sample.installed > 0 {
                                    fmt_bytes(
                                        self.workspace.sample.installed.saturating_sub(s.total),
                                    )
                                } else {
                                    "n/a".into()
                                },
                            ),
                            ("Speed", speed),
                            ("Used slots", slots),
                            (
                                "Form factor",
                                if hardware.form.is_empty() {
                                    "n/a"
                                } else {
                                    hardware.form
                                }
                                .into(),
                            ),
                        ],
                    );
                }
            }
        }
    }

    /// Compact live chart above the process table: RAM and commit over the last five minutes.
    pub(super) fn paint_ram_strip(&mut self, dc: HDC, r: Rect) {
        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        let snap = self.snap.clone();
        let last = self.history.last();
        let legend_y = r.t + px(5.0);
        let legend_b = legend_y + px(18.0);
        let cy = (legend_y + legend_b) / 2;
        let swatch = |dc: HDC, x: i32, color: u32| {
            hline(dc, x, x + px(14.0), cy, color, px(2.0).max(1));
        };
        let saved = clip_push(dc, r);
        let mut x = r.l + px(12.0);
        swatch(dc, x, MEMORY);
        x += px(19.0);
        let ram_text = match (snap.as_ref(), last) {
            (Some(snapshot), Some(point)) => crate::i18n::format(
                "Memory {} / {} GB ({}%)",
                &[
                    &data::fmt1(snapshot.summary.used as f64 / data::GB as f64),
                    &data::fmt1(snapshot.summary.total as f64 / data::GB as f64),
                    &data::fmt1(point.ram as f64),
                ],
            ),
            _ => "Memory n/a".to_string(),
        };
        let w1 = text_width(dc, &ram_text, self.fonts.ui11s);
        self.label(
            dc,
            &ram_text,
            Rect::new(x, legend_y, x + w1 + px(4.0), legend_b),
            self.fonts.ui11s,
            theme::BLUE2,
            false,
        );
        x += w1 + px(18.0);
        swatch(dc, x, COMMIT);
        x += px(19.0);
        let commit_text = match (snap.as_ref(), last) {
            (Some(snapshot), Some(point)) if snapshot.summary.commit_limit > 0 => {
                crate::i18n::format(
                    "Commit {} / {} GB ({}%)",
                    &[
                        &data::fmt1(snapshot.summary.commit_total as f64 / data::GB as f64),
                        &data::fmt1(snapshot.summary.commit_limit as f64 / data::GB as f64),
                        &data::fmt1(point.commit.unwrap_or(0.0) as f64),
                    ],
                )
            }
            _ => "Commit n/a".to_string(),
        };
        let w2 = text_width(dc, &commit_text, self.fonts.ui11s);
        self.label(
            dc,
            &commit_text,
            Rect::new(x, legend_y, x + w2 + px(4.0), legend_b),
            self.fonts.ui11s,
            COMMIT,
            false,
        );
        if r.w() > px(560.0) {
            self.label(
                dc,
                "last 5 min",
                Rect::new(r.l + px(12.0), legend_y, r.r - px(12.0), legend_b),
                self.fonts.ui10,
                MUTED,
                true,
            );
        }
        let plot = Rect::new(
            r.l + px(10.0),
            legend_b + px(2.0),
            r.r - px(10.0),
            r.b - px(6.0),
        );
        let plot_bg = rgb(20, 20, 20);
        round_rect(dc, plot, px(4.0), Some(plot_bg), None);
        if plot.w() > 8 && plot.h() > 8 {
            let inner = plot.inset(1, 1);
            for frac in [0.25f32, 0.5, 0.75] {
                let gy = inner.b - ((inner.h() - 1) as f32 * frac).round() as i32;
                hline(dc, inner.l, inner.r, gy, rgb(34, 34, 34), 1);
            }
            if self.history.len() > 1 {
                if let Some(last_point) = self.history.last() {
                    let last_at = last_point.at;
                    let w = (inner.w() - 2) as f64;
                    let h = (inner.h() - 4) as f64;
                    let span = HISTORY.as_secs_f64();
                    let map = |point: &HistoryPoint, value: f32| -> POINT {
                        let age = last_at
                            .duration_since(point.at)
                            .as_secs_f64()
                            .clamp(0.0, span);
                        let x = inner.r - 1 - (w * age / span).round() as i32;
                        let y = inner.b
                            - 2
                            - (h * (value as f64 / 100.0).clamp(0.0, 1.0)).round() as i32;
                        POINT { x, y }
                    };
                    let ram_points: Vec<POINT> =
                        self.history.iter().map(|p| map(p, p.ram)).collect();
                    if ram_points.len() >= 2 {
                        let mut area = Vec::with_capacity(ram_points.len() + 2);
                        area.push(POINT {
                            x: ram_points[0].x,
                            y: inner.b - 1,
                        });
                        area.extend_from_slice(&ram_points);
                        area.push(POINT {
                            x: ram_points[ram_points.len() - 1].x,
                            y: inner.b - 1,
                        });
                        fill_polygon(dc, &area, blend(plot_bg, MEMORY, 0.24));
                        draw_polyline(dc, &ram_points, MEMORY, px(2.0).max(1));
                    }
                    let commit_points: Vec<POINT> = self
                        .history
                        .iter()
                        .filter_map(|p| p.commit.map(|c| map(p, c)))
                        .collect();
                    if commit_points.len() >= 2 {
                        draw_polyline(dc, &commit_points, COMMIT, px(2.0).max(1));
                    }
                    let dot = px(3.0).max(2);
                    if let Some(p) = commit_points.last().filter(|p| p.x >= inner.l) {
                        circle(dc, p.x, p.y, dot, Some(COMMIT), None);
                    }
                    if let Some(p) = ram_points.last().filter(|p| p.x >= inner.l) {
                        circle(
                            dc,
                            p.x,
                            p.y,
                            dot,
                            Some(MEMORY),
                            Some((rgb(240, 246, 255), 1)),
                        );
                    }
                }
            } else {
                text(
                    dc,
                    "Collecting data...",
                    plot,
                    self.fonts.ui11,
                    MUTED,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
        }
        clip_pop(dc, saved);
        hline(dc, r.l, r.r, r.b - 1, BORDER, 1);
    }

    fn device_stats(&self, dc: HDC, area: Rect, top: i32, device: &Device) {
        match device.kind {
            DeviceKind::Disk => self.stats(
                dc,
                area,
                top,
                &[
                    ("Active time", percent(device.percent)),
                    ("Read speed", byte_rate(device.input)),
                    ("Write speed", byte_rate(device.output)),
                ],
            ),
            DeviceKind::Network => self.stats(
                dc,
                area,
                top,
                &[
                    ("Send", net_rate(device.output)),
                    ("Receive", net_rate(device.input)),
                    ("Link utilization", percent(device.percent)),
                ],
            ),
            DeviceKind::Gpu => self.stats(
                dc,
                area,
                top,
                &[
                    ("Usage", percent(device.percent)),
                    (
                        "Dedicated GPU memory",
                        device.activity.map_or("n/a".into(), |used| {
                            let used = fmt_bytes(used as u64);
                            if let Some(cap) = device.capacity.filter(|&v| v > 0.0) {
                                format!("{used}/{}", fmt_bytes(cap as u64))
                            } else {
                                used
                            }
                        }),
                    ),
                ],
            ),
        }
    }

    fn stats(&self, dc: HDC, area: Rect, top: i32, labels: &[(&str, String)]) {
        let columns = self.stat_columns(area);
        let width = (area.w() / columns as i32).min(self.px(171.0));
        for (i, (label, value)) in labels.iter().enumerate() {
            let y = top + self.px(41.0) * (i / columns) as i32;
            let x = area.l + width * (i % columns) as i32;
            self.label(
                dc,
                label,
                Rect::new(x, y, x + width - 3, y + self.px(15.0)),
                self.fonts.ui11,
                LABEL,
                false,
            );
            self.label(
                dc,
                value,
                Rect::new(x, y + self.px(15.0), x + width - 3, y + self.px(38.0)),
                self.fonts.ui16s,
                TITLE,
                false,
            );
        }
    }

    fn stat_columns(&self, area: Rect) -> usize {
        if area.w() > self.px(670.0) { 4 } else { 3 }
    }
}

fn draw_polyline(dc: HDC, points: &[POINT], color: u32, width: i32) {
    if points.len() < 2 {
        return;
    }
    unsafe {
        let pen = CreatePen(PS_SOLID, width, color);
        let previous = SelectObject(dc, pen);
        Polyline(dc, points.as_ptr(), points.len() as i32);
        SelectObject(dc, previous);
        DeleteObject(pen);
    }
}

fn device_color(kind: DeviceKind) -> u32 {
    match kind {
        DeviceKind::Disk => DISK,
        DeviceKind::Network => NETWORK,
        DeviceKind::Gpu => GPU,
    }
}

fn rate_number(value: Option<f64>) -> String {
    value.map_or("n/a".into(), |x| data::fmt1(x * 8.0 / 1e6))
}

fn uptime(seconds: u64) -> String {
    format!(
        "{}:{:02}:{:02}:{:02}",
        seconds / 86_400,
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}

fn net_scale(samples: Option<&std::collections::VecDeque<Point>>) -> f64 {
    let maximum = samples
        .into_iter()
        .flatten()
        .flat_map(|p| [p.a, p.b])
        .flatten()
        .fold(0.0, f64::max);
    // Keep an idle interface on a 1 Mb/s scale.
    ((maximum / 125_000.0).ceil().max(1.0)) * 125_000.0
}

fn draw_plot(
    dc: HDC,
    r: Rect,
    samples: Option<&std::collections::VecDeque<Point>>,
    color: u32,
    max: f64,
    grid: bool,
    secondary_color: Option<u32>,
    frame: bool,
) {
    if r.w() < 3 || r.h() < 3 {
        return;
    }
    let grid_color = rgb(37, 37, 37);
    if grid {
        for x in 1..20 {
            vline(dc, r.l + r.w() * x / 20, r.t, r.b, grid_color, 1);
        }
        for y in 1..10 {
            hline(dc, r.l, r.r, r.t + r.h() * y / 10, grid_color, 1);
        }
    }
    if let Some(samples) = samples {
        if let Some(now) = samples.back().map(|p| p.at) {
            let second = secondary_color.unwrap_or_else(|| blend(color, theme::WHITE, 0.48));
            for secondary in [false, true] {
                let line = if secondary { second } else { color };
                let mut points = Vec::new();
                for p in samples {
                    if let Some(value) = if secondary { p.b } else { p.a } {
                        let age = now.duration_since(p.at).as_secs_f64().min(60.0);
                        let x = r.r - 1 - ((r.w() - 2) as f64 * age / 60.0).round() as i32;
                        let y = r.b
                            - 2
                            - ((r.h() - 3) as f64 * (value / max).clamp(0.0, 1.0)).round() as i32;
                        points.push(POINT { x, y });
                    } else {
                        plot_segment(dc, r, &mut points, color, line, secondary);
                    }
                }
                plot_segment(dc, r, &mut points, color, line, secondary);
            }
        }
    }
    if frame {
        round_rect(
            dc,
            r,
            0,
            None,
            Some((if grid { BORDER } else { rgb(76, 76, 76) }, 1)),
        );
    }
}

fn plot_segment(
    dc: HDC,
    r: Rect,
    points: &mut Vec<POINT>,
    color: u32,
    line_color: u32,
    secondary: bool,
) {
    if points.len() >= 2 {
        let len = points.len();
        if !secondary {
            points.push(POINT {
                x: points[len - 1].x,
                y: r.b - 1,
            });
            points.push(POINT {
                x: points[0].x,
                y: r.b - 1,
            });
            fill_polygon(dc, points, blend(SURFACE, color, 0.18));
            points.truncate(len);
        }
        unsafe {
            let pen = CreatePen(PS_SOLID, 1, line_color);
            let previous = SelectObject(dc, pen);
            Polyline(dc, points.as_ptr(), len as i32);
            SelectObject(dc, previous);
            DeleteObject(pen);
        }
    } else if let Some(p) = points.first() {
        unsafe { SetPixelV(dc, p.x, p.y, line_color) };
    }
    points.clear();
}
