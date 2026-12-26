//! Top bar, live memory scope, and status line.

use super::*;
use crate::data::{GB, fmt1};
use crate::draw::{dashed_hline, dashed_vline};

impl AppState {
    pub(super) fn paint_topbar(&mut self, dc: HDC, layout: &Layout, snap: Option<&Snapshot>) {
        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        let bar = layout.topbar;
        fill_rect(dc, bar, theme::PANEL);
        hline(dc, 0, layout.client.r, bar.b - 1, theme::LINE, 1);

        let mark = Rect::new(px(18.0), bar.t + px(17.0), px(48.0), bar.t + px(47.0));
        round_rect(dc, mark, px(7.0), Some(theme::BLUE), None);
        round_rect(
            dc,
            mark,
            px(7.0),
            None,
            Some((blend(theme::BLUE, theme::WHITE, 0.22), 1)),
        );
        let bar_bottom = mark.b - px(7.0);
        for (index, height) in [11.0f32, 8.0, 16.0, 6.0].iter().enumerate() {
            let x = mark.l + px(6.0 + index as f32 * 5.0);
            round_rect(
                dc,
                Rect::new(x, bar_bottom - px(*height), x + px(3.0), bar_bottom),
                1,
                Some(theme::WHITE),
                None,
            );
        }
        vline(
            dc,
            px(58.0),
            bar.t + px(14.0),
            bar.b - px(14.0),
            theme::LINE,
            1,
        );

        let summary = snap.map(|snapshot| &snapshot.summary);
        let mut x = px(72.0);
        let top = bar.t;

        let used_width = px(218.0);
        self.stat_label(dc, x, top, "RAM in use", None);
        let (main, suffix) = match summary {
            Some(summary) => (
                fmt1(summary.used as f64 / GB as f64),
                format!(" / {} GB", fmt1(summary.total as f64 / GB as f64)),
            ),
            None => ("n/a".to_string(), String::new()),
        };
        self.stat_value(dc, x, top + px(24.0), &main, &suffix);
        if let Some(summary) = summary {
            self.meter(
                dc,
                x,
                top + px(48.0),
                px(150.0),
                summary.percent,
                theme::BLUE,
            );
        }
        self.stat_separator(dc, x + used_width - px(10.0), bar);
        x += used_width;

        let commit_width = px(198.0);
        self.stat_label(
            dc,
            x,
            top,
            "Commit",
            Some("Total memory reserved by programs (RAM plus page file). Close to the limit, the system slows down and apps can crash."),
        );
        let (main, suffix) = match summary {
            Some(summary) if summary.commit_limit > 0 => (
                fmt1(summary.commit_total as f64 / GB as f64),
                format!(" / {} GB", fmt1(summary.commit_limit as f64 / GB as f64)),
            ),
            _ => ("n/a".to_string(), String::new()),
        };
        self.stat_value(dc, x, top + px(24.0), &main, &suffix);
        if let Some(summary) = summary {
            if summary.commit_limit > 0 {
                let percent = summary.commit_total as f32 / summary.commit_limit as f32 * 100.0;
                let color = if percent > 85.0 {
                    theme::RED
                } else {
                    theme::ORANGE
                };
                self.meter(dc, x, top + px(48.0), px(150.0), percent, color);
            }
        }
        self.stat_separator(dc, x + commit_width - px(10.0), bar);
        x += commit_width;

        let show_extra = layout.client.w() >= px(1220.0);
        if show_extra {
            let cache_width = px(128.0);
            self.stat_label(
                dc,
                x,
                top,
                "Cache",
                Some("Files Windows keeps to speed things up. Treated as free: it is released at once when an app needs RAM."),
            );
            let value = summary
                .map(|summary| fmt_bytes(summary.cache))
                .unwrap_or_else(|| "n/a".to_string());
            self.stat_value(dc, x, top + px(24.0), &value, "");
            self.stat_separator(dc, x + cache_width - px(10.0), bar);
            x += cache_width;

            let proc_width = px(136.0);
            self.stat_label(dc, x, top, "Processes / Apps", None);
            let (main, suffix) = match summary {
                Some(summary) => (
                    fmt_int(summary.proc_count as u64),
                    format!(" / {}", fmt_int(summary.group_count as u64)),
                ),
                None => ("n/a".to_string(), String::new()),
            };
            self.stat_value(dc, x, top + px(24.0), &main, &suffix);
            self.stat_separator(dc, x + proc_width - px(10.0), bar);
        }

        let online = !self.offline && self.last_snap.is_some();
        let live_text = if online { "Live" } else { "Disconnected" };
        let live_width = px(16.0)
            + text_width(dc, live_text, self.fonts.ui11)
            + if online {
                px(9.0) + text_width(dc, "4 s", self.fonts.mono9)
            } else {
                0
            };
        let live_x = layout.client.r - px(18.0) - live_width;
        vline(
            dc,
            live_x - px(16.0),
            bar.t + px(16.0),
            bar.b - px(16.0),
            theme::LINE,
            1,
        );
        let cy = bar.t + bar.h() / 2;
        let dot_color = if online { theme::GREEN } else { theme::RED };
        let halo = if online {
            theme::GREEN_SOFT
        } else {
            theme::RED_SOFT
        };
        circle(dc, live_x + px(4.0), cy, px(7.0), Some(halo), None);
        circle(dc, live_x + px(4.0), cy, px(3.0), Some(dot_color), None);
        let text_x = live_x + px(16.0);
        text(
            dc,
            live_text,
            Rect::new(text_x, bar.t, text_x + px(110.0), bar.b),
            self.fonts.ui11,
            theme::MUTED,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        if online {
            let second_x = text_x + text_width(dc, live_text, self.fonts.ui11) + px(9.0);
            text(
                dc,
                &crate::i18n::format("{} s", &[&(self.workspace.interval_ms / 1000).to_string()]),
                Rect::new(second_x, bar.t, second_x + px(40.0), bar.b),
                self.fonts.mono9,
                theme::DIM,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        }
    }

    fn stat_label(&mut self, dc: HDC, x: i32, top: i32, label: &str, tip: Option<&str>) {
        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        let rect = Rect::new(x, top + px(9.0), x + px(210.0), top + px(24.0));
        text(
            dc,
            label,
            rect,
            self.fonts.ui10,
            theme::MUTED,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        if let Some(tip) = tip {
            let width = text_width(dc, label, self.fonts.ui10);
            let cx = x + width + px(8.0);
            let cy = top + px(16.0);
            circle(dc, cx, cy, px(5.5), None, Some((theme::DIM, 1)));
            text(
                dc,
                "?",
                Rect::new(cx - px(4.0), cy - px(7.0), cx + px(4.0), cy + px(7.0)),
                self.fonts.ui10,
                theme::DIM,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            self.tip_hits.push((
                Rect::new(cx - px(7.0), cy - px(7.0), cx + px(7.0), cy + px(7.0)),
                tip.to_string(),
            ));
        }
    }

    fn stat_value(&self, dc: HDC, x: i32, y: i32, main: &str, suffix: &str) {
        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        text(
            dc,
            main,
            Rect::new(x, y, x + px(160.0), y + px(20.0)),
            self.fonts.ui15s,
            theme::STRONG,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        if !suffix.is_empty() {
            let width = text_width(dc, main, self.fonts.ui15s);
            text(
                dc,
                suffix,
                Rect::new(
                    x + width + px(3.0),
                    y + px(2.0),
                    x + width + px(190.0),
                    y + px(20.0),
                ),
                self.fonts.ui11,
                theme::MUTED,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        }
    }

    fn meter(&self, dc: HDC, x: i32, y: i32, width: i32, percent: f32, color: u32) {
        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        let height = px(4.0);
        round_rect(
            dc,
            Rect::new(x, y, x + width, y + height),
            px(2.0),
            Some(theme::LINE),
            None,
        );
        let filled = ((percent.clamp(0.0, 100.0) / 100.0) * width as f32).round() as i32;
        if filled > 0 {
            round_rect(
                dc,
                Rect::new(x, y, x + filled.max(px(2.0)), y + height),
                px(2.0),
                Some(color),
                None,
            );
        }
    }

    fn stat_separator(&self, dc: HDC, x: i32, bar: Rect) {
        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        vline(dc, x, bar.t + px(12.0), bar.b - px(12.0), theme::LINE, 1);
    }

    pub(super) fn paint_chart(&mut self, dc: HDC, layout: &Layout) {
        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        let chart = layout.chart;
        fill_rect(dc, chart, theme::PANEL);
        gradient_v(
            dc,
            chart,
            blend(theme::PANEL, theme::BLUE, 0.035),
            theme::PANEL,
            255,
            255,
        );
        hline(dc, 0, layout.client.r, chart.b - 1, theme::LINE, 1);

        let area = Rect::new(
            chart.l + px(18.0),
            chart.t + px(36.0),
            chart.r - px(72.0),
            chart.b - px(14.0),
        );
        self.chart_rect = area;
        let history = &self.history;
        if history.is_empty() {
            text(
                dc,
                "Collecting data...",
                area,
                self.fonts.ui11,
                theme::MUTED,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            return;
        }

        let y_for = |percent: f32| {
            area.t + (area.h() as f32 * (1.0 - percent.clamp(0.0, 100.0) / 100.0)).round() as i32
        };
        for value in [0, 25, 50, 75, 100] {
            let y = y_for(value as f32);
            if value == 0 || value == 100 {
                hline(dc, area.l, area.r, y, theme::LINE, 1);
            } else {
                dashed_hline(dc, area.l, area.r, y, theme::LINE, 2, 4);
            }
            text(
                dc,
                &format!("{value}%"),
                Rect::new(
                    area.r + px(12.0),
                    y - px(7.0),
                    chart.r - px(8.0),
                    y + px(7.0),
                ),
                self.fonts.mono10,
                theme::DIM,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        }
        vline(dc, area.r + 1, chart.t, chart.b, theme::LINE, 1);

        let len = history.len();
        let last = &history[len - 1];
        let xs: Vec<i32> = history
            .iter()
            .map(|point| {
                let fraction =
                    last.at.duration_since(point.at).as_secs_f32() / HISTORY.as_secs_f32();
                area.r - (fraction * area.w() as f32).round() as i32
            })
            .collect();
        let ys: Vec<i32> = history.iter().map(|point| y_for(point.ram)).collect();

        if len > 1 {
            let mut area_points: Vec<POINT> = Vec::with_capacity(len + 2);
            area_points.push(POINT {
                x: xs[0],
                y: area.b,
            });
            for index in 0..len {
                area_points.push(POINT {
                    x: xs[index],
                    y: ys[index],
                });
            }
            area_points.push(POINT {
                x: xs[len - 1],
                y: area.b,
            });
            let region = unsafe {
                CreatePolygonRgn(area_points.as_ptr(), area_points.len() as i32, WINDING)
            };
            if !region.is_null() {
                unsafe {
                    let saved = SaveDC(dc);
                    SelectClipRgn(dc, region);
                    gradient_v(
                        dc,
                        area,
                        blend(theme::PANEL, theme::BLUE, 0.35),
                        theme::PANEL,
                        255,
                        255,
                    );
                    RestoreDC(dc, saved);
                    DeleteObject(region as HGDIOBJ);
                }
            }

            let points: Vec<POINT> = (0..len)
                .map(|index| POINT {
                    x: xs[index],
                    y: ys[index],
                })
                .collect();
            unsafe {
                let pen = CreatePen(PS_SOLID, px(2.0).max(1), theme::BLUE);
                let old = SelectObject(dc, pen as HGDIOBJ);
                Polyline(dc, points.as_ptr(), points.len() as i32);
                SelectObject(dc, old);
                DeleteObject(pen as HGDIOBJ);
            }

            let mut run: Vec<POINT> = Vec::new();
            for index in 0..len {
                if let Some(commit) = history[index].commit {
                    run.push(POINT {
                        x: xs[index],
                        y: y_for(commit),
                    });
                } else {
                    if run.len() > 1 {
                        unsafe {
                            let pen = CreatePen(PS_SOLID, 1, theme::ORANGE);
                            let old = SelectObject(dc, pen as HGDIOBJ);
                            Polyline(dc, run.as_ptr(), run.len() as i32);
                            SelectObject(dc, old);
                            DeleteObject(pen as HGDIOBJ);
                        }
                    }
                    run.clear();
                }
            }
            if run.len() > 1 {
                unsafe {
                    let pen = CreatePen(PS_SOLID, 1, theme::ORANGE);
                    let old = SelectObject(dc, pen as HGDIOBJ);
                    Polyline(dc, run.as_ptr(), run.len() as i32);
                    SelectObject(dc, old);
                    DeleteObject(pen as HGDIOBJ);
                }
            }
        }

        circle(
            dc,
            xs[len - 1],
            ys[len - 1],
            px(9.0),
            Some(theme::BLUE_DARK),
            None,
        );
        circle(
            dc,
            xs[len - 1],
            ys[len - 1],
            px(5.0),
            Some(theme::BLUE),
            None,
        );
        circle(
            dc,
            xs[len - 1],
            ys[len - 1],
            px(2.0),
            Some(theme::WHITE),
            None,
        );

        let mut shown_index = len - 1;
        if let Some(mx) = self.chart_hover {
            if mx >= area.l && mx <= area.r && len > 1 {
                let index = xs
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, x)| (*x - mx).abs())
                    .map_or(len - 1, |(i, _)| i);
                shown_index = index;
                let x = xs[index];
                dashed_vline(dc, x, area.t - px(6.0), area.b, theme::MUTED, 3, 4);
                circle(
                    dc,
                    x,
                    ys[index],
                    px(4.0),
                    Some(theme::BLUE),
                    Some((theme::WHITE, 1)),
                );
            }
        }
        let shown = &history[shown_index];

        let tag_top = area.t + px(9.0);
        let tag_bottom = area.b - px(9.0);
        let ram_tag_y = ys[len - 1].clamp(tag_top, tag_bottom);
        let mut commit_tag_y = last
            .commit
            .map(|value| y_for(value).clamp(tag_top, tag_bottom));
        if let Some(commit_y) = commit_tag_y {
            if (commit_y - ram_tag_y).abs() < px(22.0) {
                let gap = px(22.0);
                let candidate = if ram_tag_y - gap >= tag_top {
                    ram_tag_y - gap
                } else if ram_tag_y + gap <= tag_bottom {
                    ram_tag_y + gap
                } else {
                    ram_tag_y - gap
                };
                commit_tag_y = Some(candidate.clamp(tag_top, tag_bottom));
            }
        }
        if let Some(y) = commit_tag_y {
            axis_tag(
                dc,
                area.r - px(60.0),
                y,
                &format!("{}%", fmt1(last.commit.unwrap_or(0.0) as f64)),
                theme::ORANGE,
                rgb_dark(),
                self.fonts.ui10s,
                s,
            );
        }
        axis_tag(
            dc,
            area.r - px(60.0),
            ram_tag_y,
            &format!("{}%", fmt1(last.ram as f64)),
            theme::BLUE,
            theme::WHITE,
            self.fonts.ui10s,
            s,
        );

        let mut x = chart.l + px(18.0);
        let legend_y = chart.t + px(10.0);
        hline(dc, x, x + px(10.0), legend_y + px(8.0), theme::BLUE, 2);
        x += px(16.0);
        text(
            dc,
            "RAM",
            Rect::new(x, legend_y, x + px(40.0), legend_y + px(16.0)),
            self.fonts.ui11,
            theme::MUTED,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        x += text_width(dc, "RAM", self.fonts.ui11) + px(6.0);
        let ram_value = format!("{}%", fmt1(shown.ram as f64));
        text(
            dc,
            &ram_value,
            Rect::new(x, legend_y, x + px(60.0), legend_y + px(16.0)),
            self.fonts.ui11s,
            theme::BLUE2,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        x += text_width(dc, &ram_value, self.fonts.ui11s) + px(6.0);
        let used = fmt_bytes(shown.used);
        text(
            dc,
            &used,
            Rect::new(x, legend_y, x + px(70.0), legend_y + px(16.0)),
            self.fonts.ui11,
            theme::MUTED,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        x += text_width(dc, &used, self.fonts.ui11) + px(14.0);

        if let Some(commit) = shown.commit {
            hline(dc, x, x + px(10.0), legend_y + px(8.0), theme::ORANGE, 2);
            x += px(16.0);
            text(
                dc,
                "Commit",
                Rect::new(x, legend_y, x + px(55.0), legend_y + px(16.0)),
                self.fonts.ui11,
                theme::MUTED,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
            x += text_width(dc, "Commit", self.fonts.ui11) + px(6.0);
            let commit_value = format!("{}%", fmt1(commit as f64));
            text(
                dc,
                &commit_value,
                Rect::new(x, legend_y, x + px(60.0), legend_y + px(16.0)),
                self.fonts.ui11s,
                theme::ORANGE,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
            x += text_width(dc, &commit_value, self.fonts.ui11s) + px(6.0);
            let bytes = fmt_bytes(shown.commit_bytes);
            text(
                dc,
                &bytes,
                Rect::new(x, legend_y, x + px(80.0), legend_y + px(16.0)),
                self.fonts.ui11,
                theme::MUTED,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
            x += text_width(dc, &bytes, self.fonts.ui11) + px(14.0);
        }

        let time_width = text_width(dc, &shown.time, self.fonts.mono10);
        if x + time_width < chart.r - px(80.0) {
            text(
                dc,
                &shown.time,
                Rect::new(x, legend_y, x + px(80.0), legend_y + px(16.0)),
                self.fonts.mono10,
                theme::DIM,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        }
        text(
            dc,
            "last 5 min",
            Rect::new(
                chart.l + px(18.0),
                chart.b - px(13.0),
                chart.l + px(90.0),
                chart.b - px(2.0),
            ),
            self.fonts.mono9,
            theme::DIM,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
    }

    pub(super) fn paint_status(&mut self, dc: HDC, layout: &Layout, snap: Option<&Snapshot>) {
        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        let status = layout.status;
        fill_rect(dc, status, theme::PANEL);
        hline(dc, 0, layout.client.r, status.t, theme::LINE, 1);
        let x = px(14.0);
        let y = status.t;
        if let Some(snapshot) = snap {
            if self.offline {
                text(
                    dc,
                    "Disconnected",
                    Rect::new(x, y, x + px(120.0), status.b),
                    self.fonts.ui10,
                    theme::RED,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
            } else {
                let label = crate::i18n::format("Last update {}", &[&snapshot.summary.time_text]);
                text(
                    dc,
                    &label,
                    Rect::new(x, y, x + px(190.0), status.b),
                    self.fonts.ui10,
                    theme::DIM,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
                let next_x = x + text_width(dc, &label, self.fonts.ui10) + px(14.0);
                text(
                    dc,
                    &crate::i18n::format(
                        "Refreshes every {} s",
                        &[&(self.workspace.interval_ms / 1000).to_string()],
                    ),
                    Rect::new(next_x, y, next_x + px(180.0), status.b),
                    self.fonts.ui10,
                    theme::DIM,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
            }
        } else {
            text(
                dc,
                "Collecting data...",
                Rect::new(x, y, x + px(160.0), status.b),
                self.fonts.ui10,
                theme::DIM,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        }

        let right = if self.modal.is_some() {
            ("Waiting for confirmation · press Esc to cancel", theme::BLUE2)
        } else if layout.client.w() < px(1150.0) {
            ("Close: a second try ends an app that stays open", theme::DIM)
        } else {
            (
                "Close: asks the app to quit first, only a second try forces one that keeps its window open",
                theme::DIM,
            )
        };
        text(
            dc,
            right.0,
            Rect::new(
                layout.client.r - px(600.0),
                y,
                layout.client.r - px(14.0),
                status.b,
            ),
            self.fonts.ui10,
            right.1,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
        );
    }
}

fn axis_tag(dc: HDC, x: i32, y: i32, label: &str, bg: u32, fg: u32, font: HFONT, scale: f32) {
    let px = |value: f32| (value * scale).round() as i32;
    let width = px(54.0);
    let height = px(18.0);
    let rect = Rect::new(x, y - height / 2, x + width, y + height / 2);
    round_rect(dc, rect, px(4.0), Some(bg), None);
    text(
        dc,
        label,
        rect,
        font,
        fg,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
}

fn rgb_dark() -> u32 {
    theme::BG
}
