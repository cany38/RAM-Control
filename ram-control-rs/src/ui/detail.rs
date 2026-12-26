//! Inspector panel: selected app details, process list, and the overview state.

use super::*;
use crate::draw::rgb;

impl AppState {
    pub(super) fn paint_detail(&mut self, dc: HDC, layout: &Layout, snap: Option<&Snapshot>) {
        let r = layout.detail;
        fill_rect(dc, r, theme::PANEL);
        vline(dc, r.l, r.t, r.b, theme::LINE, 1);
        let Some(snapshot) = snap else {
            text(
                dc,
                "Collecting data...",
                r,
                self.fonts.ui11,
                theme::MUTED,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            return;
        };
        let selected = self.selected.clone();
        let group = selected
            .as_deref()
            .and_then(|key| snapshot.groups.iter().find(|group| group.key == key));
        if let Some(group) = group {
            if group.level.is_system() {
                fill_rect(dc, r.inset(1, 0), blend(theme::PANEL, theme::RED, 0.08));
            }
            self.paint_group_detail(dc, r, group);
        } else {
            self.paint_overview(dc, r, snapshot);
        }
    }

    fn paint_group_detail(&mut self, dc: HDC, r: Rect, group: &Group) {
        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        let icon = Rect::new(
            r.l + px(18.0),
            r.t + px(20.0),
            r.l + px(62.0),
            r.t + px(64.0),
        );
        self.draw_app_icon(dc, group, icon);

        let close = Rect::new(
            r.r - px(18.0) - px(26.0),
            r.t + px(18.0),
            r.r - px(18.0),
            r.t + px(44.0),
        );
        if self.hover == Some(Hit::DetailClose) {
            round_rect(dc, close, px(5.0), Some(theme::HOVER), None);
        }
        draw_x_icon(dc, close.inset(px(7.0), px(7.0)), theme::MUTED);
        self.hits.push((close, Hit::DetailClose));

        let title_x = icon.r + px(12.0);
        let title_right = close.l - px(8.0);
        text(
            dc,
            &group.title,
            Rect::new(title_x, r.t + px(19.0), title_right, r.t + px(41.0)),
            self.fonts.ui16s,
            theme::STRONG,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        let flag = flag_for(group);
        if let Some((label, fg, bg, flag_icon)) = flag {
            self.flag_chip(dc, title_x, r.t + px(45.0), label, fg, bg, flag_icon);
        }
        let path_y = if flag.is_some() {
            r.t + px(64.0)
        } else {
            r.t + px(47.0)
        };
        let path_rect = Rect::new(title_x, path_y, r.r - px(18.0), path_y + px(16.0));
        let path_text = group
            .exe
            .clone()
            .unwrap_or_else(|| crate::i18n::format("{} (path unavailable)", &[&group.name]));
        text(
            dc,
            &path_text,
            path_rect,
            self.fonts.mono10,
            theme::DIM,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        self.tip_hits.push((path_rect, path_text));
        hline(dc, r.l, r.r, r.t + px(92.0), theme::LINE, 1);

        let content = Rect::new(r.l, r.t + px(92.0), r.r, r.b - px(74.0));
        if content.h() <= px(20.0) {
            return;
        }
        let inner_w = r.w() - px(36.0);
        let note = note_for(group);
        let note_text_width = inner_w - px(46.0);
        let note_h = note
            .as_ref()
            .map(|(_, body, _)| {
                (px(20.0)
                    + px(14.0)
                    + px(3.0)
                    + measure_text(dc, body, note_text_width, self.fonts.ui11, DT_WORDBREAK))
                .max(px(42.0))
            })
            .unwrap_or(0);
        let proc_list_h = px(28.0) + group.procs.len() as i32 * px(32.0) + 1;
        let content_h = px(14.0)
            + note_h
            + if note.is_some() { px(14.0) } else { 0 }
            + px(96.0)
            + px(18.0)
            + px(16.0)
            + px(20.0)
            + proc_list_h
            + px(18.0);
        self.detail_view_h = content.h();
        self.detail_max_scroll = (content_h - content.h()).max(0);
        self.scroll_detail = self.scroll_detail.clamp(0, self.detail_max_scroll);

        let saved = clip_push(dc, content);
        let mut y = content.t + px(14.0) - self.scroll_detail;

        if let Some((title, body, kind)) = note {
            let card = Rect::new(r.l + px(18.0), y, r.r - px(18.0), y + note_h);
            let (bg, border, title_color, body_color) = match kind {
                NoteKind::Red => (
                    theme::RED_SOFT,
                    theme::RED_LINE,
                    theme::RED,
                    rgb(255, 179, 185),
                ),
                NoteKind::Orange => (
                    theme::ORANGE_SOFT,
                    theme::ORANGE_LINE,
                    theme::ORANGE,
                    rgb(255, 215, 155),
                ),
                NoteKind::Blue => (
                    theme::BLUE_SOFT,
                    blend(theme::BLUE, theme::PANEL, 0.45),
                    theme::BLUE2,
                    rgb(185, 203, 255),
                ),
            };
            round_rect(dc, card, px(8.0), Some(bg), Some((border, 1)));
            if kind == NoteKind::Red {
                draw_lock(dc, card.l + px(12.0), card.t + px(13.0), title_color);
            } else if kind == NoteKind::Orange {
                draw_flag_icon(dc, card.l + px(13.0), card.t + px(12.0), title_color);
            } else {
                circle(
                    dc,
                    card.l + px(18.0),
                    card.t + px(18.0),
                    px(4.0),
                    Some(title_color),
                    None,
                );
            }
            text(
                dc,
                title,
                Rect::new(
                    card.l + px(34.0),
                    card.t + px(8.0),
                    card.r - px(10.0),
                    card.t + px(24.0),
                ),
                self.fonts.ui11s,
                title_color,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
            text(
                dc,
                &body,
                Rect::new(
                    card.l + px(34.0),
                    card.t + px(24.0),
                    card.r - px(10.0),
                    card.b - px(8.0),
                ),
                self.fonts.ui11,
                body_color,
                DT_LEFT | DT_TOP | DT_WORDBREAK,
            );
            y += note_h + px(14.0);
        }

        let grid = Rect::new(r.l + px(18.0), y, r.r - px(18.0), y + px(96.0));
        round_rect(
            dc,
            grid,
            px(8.0),
            Some(theme::PANEL),
            Some((theme::LINE, 1)),
        );
        let mid_x = grid.l + grid.w() / 2;
        let mid_y = grid.t + grid.h() / 2;
        vline(dc, mid_x, grid.t + 1, grid.b - 1, theme::LINE, 1);
        hline(dc, grid.l + 1, grid.r - 1, mid_y, theme::LINE, 1);
        let cells = [
            (grid.l, grid.t, "PROCESSES", group.count.to_string()),
            (mid_x, grid.t, "CPU", format_cpu(group.cpu)),
            (grid.l, mid_y, "RAM", fmt_bytes(group.ram)),
            (mid_x, mid_y, "COMMIT", fmt_bytes(group.private)),
        ];
        for (cell_x, cell_y, label, value) in cells {
            text(
                dc,
                label,
                Rect::new(
                    cell_x + px(12.0),
                    cell_y + px(9.0),
                    mid_x + px(90.0),
                    cell_y + px(24.0),
                ),
                self.fonts.ui10,
                theme::MUTED,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
            text(
                dc,
                &value,
                Rect::new(
                    cell_x + px(12.0),
                    cell_y + px(25.0),
                    mid_x + px(90.0),
                    cell_y + px(47.0),
                ),
                self.fonts.ui15s,
                theme::STRONG,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        }
        y += px(96.0) + px(18.0);

        text(
            dc,
            "PROCESSES",
            Rect::new(r.l + px(18.0), y, r.r - px(80.0), y + px(16.0)),
            self.fonts.ui10s,
            theme::DIM,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        text(
            dc,
            &group.procs.len().to_string(),
            Rect::new(r.r - px(60.0), y, r.r - px(18.0), y + px(16.0)),
            self.fonts.ui10,
            theme::DIM,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
        );
        y += px(20.0);

        let list_rect = Rect::new(r.l + px(18.0), y, r.r - px(18.0), y + proc_list_h);
        round_rect(
            dc,
            list_rect,
            px(8.0),
            Some(theme::PANEL),
            Some((theme::LINE, 1)),
        );
        let header = Rect::new(
            list_rect.l + 1,
            list_rect.t + 1,
            list_rect.r - 1,
            list_rect.t + px(28.0),
        );
        fill_rect(dc, header, theme::PANEL2);
        let pid_x = list_rect.l + px(10.0);
        let close_w = px(22.0);
        let close_x = list_rect.r - px(10.0) - close_w;
        let private_w = px(88.0);
        let private_x = close_x - px(8.0) - private_w;
        let ram_w = px(88.0);
        let ram_x = private_x - px(8.0) - ram_w;
        text(
            dc,
            "PID",
            Rect::new(pid_x, header.t, pid_x + px(70.0), header.b),
            self.fonts.mono9,
            theme::DIM,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        text(
            dc,
            "RAM",
            Rect::new(ram_x, header.t, ram_x + ram_w, header.b),
            self.fonts.mono9,
            theme::DIM,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
        );
        text(
            dc,
            "Commit",
            Rect::new(private_x, header.t, private_x + private_w, header.b),
            self.fonts.mono9,
            theme::DIM,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
        );

        for (index, proc) in group.procs.iter().enumerate() {
            let row_y = list_rect.t + px(28.0) + index as i32 * px(32.0);
            if row_y > content.b || row_y + px(32.0) < content.t {
                continue;
            }
            if index > 0 {
                hline(dc, list_rect.l + 1, list_rect.r - 1, row_y, theme::LINE, 1);
            }
            text(
                dc,
                &proc.pid.to_string(),
                Rect::new(pid_x, row_y, pid_x + px(64.0), row_y + px(32.0)),
                self.fonts.mono10,
                theme::MUTED,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
            if proc.is_self {
                let chip_x =
                    pid_x + text_width(dc, &proc.pid.to_string(), self.fonts.mono10) + px(6.0);
                let chip = Rect::new(chip_x, row_y + px(9.0), chip_x + px(30.0), row_y + px(23.0));
                round_rect(dc, chip, px(3.0), Some(theme::BLUE_SOFT), None);
                text(
                    dc,
                    "this",
                    chip,
                    self.fonts.mono9,
                    theme::BLUE2,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
            text(
                dc,
                &fmt_bytes(proc.ram),
                Rect::new(ram_x, row_y, ram_x + ram_w, row_y + px(32.0)),
                self.fonts.mono11,
                theme::TEXT,
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
            );
            text(
                dc,
                &fmt_bytes(proc.private),
                Rect::new(private_x, row_y, private_x + private_w, row_y + px(32.0)),
                self.fonts.mono10,
                theme::MUTED,
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
            );
            if group.closable && !proc.is_self && !self.busy.contains(&group.key) {
                let button = Rect::new(
                    close_x,
                    row_y + px(5.0),
                    close_x + close_w,
                    row_y + px(27.0),
                );
                let hovered = self.hover == Some(Hit::ProcClose(proc.pid));
                if hovered {
                    round_rect(dc, button, px(4.0), Some(theme::RED), None);
                }
                draw_x_icon(
                    dc,
                    button.inset(px(5.0), px(5.0)),
                    if hovered { theme::WHITE } else { theme::DIM },
                );
                if row_y + px(32.0) <= content.b {
                    self.hits.push((button, Hit::ProcClose(proc.pid)));
                }
            }
        }
        clip_pop(dc, saved);

        let footer_top = r.b - px(74.0);
        hline(dc, r.l, r.r, footer_top, theme::LINE, 1);
        let action = Rect::new(
            r.l + px(18.0),
            footer_top + px(16.0),
            r.r - px(18.0),
            footer_top + px(58.0),
        );
        let busy = self.busy.contains(&group.key);
        if busy {
            round_rect(dc, action, px(6.0), Some(theme::PANEL2), None);
            self.draw_spinner(
                dc,
                action.l + px(28.0),
                (action.t + action.b) / 2,
                px(9.0),
                theme::BLUE2,
            );
            text(
                dc,
                "Closing...",
                Rect::new(action.l + px(48.0), action.t, action.r, action.b),
                self.fonts.ui12s,
                theme::MUTED,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        } else if group.level == Level::Critical {
            round_rect(dc, action, px(6.0), Some(theme::PANEL2), None);
            draw_lock(dc, action.l + px(18.0), action.t + px(15.0), theme::DIM);
            text(
                dc,
                "Cannot be closed",
                Rect::new(action.l + px(36.0), action.t, action.r, action.b),
                self.fonts.ui12s,
                theme::DIM,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        } else if group.level == Level::SelfApp {
            round_rect(dc, action, px(6.0), Some(theme::PANEL2), None);
            draw_lock(dc, action.l + px(18.0), action.t + px(15.0), theme::DIM);
            text(
                dc,
                "Closes with the window",
                Rect::new(action.l + px(36.0), action.t, action.r, action.b),
                self.fonts.ui12s,
                theme::DIM,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        } else {
            let targets = group.closable_procs().count();
            let freed: u64 = group.closable_procs().map(|proc| proc.ram).sum();
            let hovered = self.hover == Some(Hit::DetailCloseAll);
            round_rect(
                dc,
                action,
                px(6.0),
                Some(if hovered {
                    theme::RED_HOVER
                } else {
                    theme::RED
                }),
                None,
            );
            let label = crate::i18n::format(
                "Close all · {} processes · ~{}",
                &[&targets.to_string(), &fmt_bytes(freed)],
            );
            text(
                dc,
                &label,
                action,
                self.fonts.ui12s,
                theme::WHITE,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            self.hits.push((action, Hit::DetailCloseAll));
        }
    }

    fn paint_overview(&mut self, dc: HDC, r: Rect, snapshot: &Snapshot) {
        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        let content = Rect::new(r.l, r.t, r.r, r.b - px(18.0));
        let top: Vec<&Group> = snapshot
            .groups
            .iter()
            .filter(|group| group.level == Level::Normal)
            .take(6)
            .collect();
        let legends = [
            (
                "CRITICAL",
                theme::RED,
                theme::RED_SOFT,
                true,
                "Part of Windows. Closing it causes a blue screen, sign out or a freeze. The button is locked.",
            ),
            (
                "SYSTEM",
                theme::RED,
                theme::RED_SOFT,
                true,
                "Runs for Windows or a service. Closing it needs extra confirmation.",
            ),
            (
                "WINDOWS",
                theme::ORANGE,
                theme::ORANGE_SOFT,
                false,
                "A program that ships with Windows (like Notepad). Usually safe.",
            ),
            (
                "×6",
                theme::STRONG,
                theme::LINE2,
                false,
                "How many processes the same program has. Close ends all of them.",
            ),
        ];
        let legend_w = r.w() - px(36.0) - px(92.0);
        let legend_heights: Vec<i32> = legends
            .iter()
            .map(|(_, _, _, _, text)| {
                (measure_text(dc, text, legend_w, self.fonts.ui11, DT_WORDBREAK)).max(px(20.0))
                    + px(10.0)
            })
            .collect();
        let content_h = px(20.0)
            + if top.is_empty() {
                px(30.0)
            } else {
                top.len() as i32 * px(46.0)
            }
            + px(22.0)
            + px(16.0)
            + px(22.0)
            + legend_heights.iter().sum::<i32>()
            + px(18.0)
            + px(20.0);
        self.detail_view_h = content.h();
        self.detail_max_scroll = (content_h - content.h()).max(0);
        self.scroll_detail = self.scroll_detail.clamp(0, self.detail_max_scroll);

        let saved = clip_push(dc, content);
        let mut y = content.t + px(20.0) - self.scroll_detail;
        text(
            dc,
            "TOP RAM USERS",
            Rect::new(r.l + px(18.0), y, r.r - px(18.0), y + px(16.0)),
            self.fonts.ui10s,
            theme::DIM,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        y += px(22.0);

        if top.is_empty() {
            text(
                dc,
                "Waiting for data...",
                Rect::new(r.l + px(18.0), y, r.r - px(18.0), y + px(24.0)),
                self.fonts.ui11,
                theme::MUTED,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
            y += px(30.0);
        } else {
            for group in top {
                let item = Rect::new(r.l + px(12.0), y, r.r - px(12.0), y + px(46.0));
                let hovered = matches!(
                    &self.hover,
                    Some(Hit::OverviewPick(key)) | Some(Hit::OverviewClose(key))
                        if key == &group.key
                );
                if hovered {
                    round_rect(dc, item, px(7.0), Some(theme::HOVER), None);
                }
                let icon = Rect::new(
                    item.l + px(8.0),
                    item.t + px(9.0),
                    item.l + px(36.0),
                    item.t + px(37.0),
                );
                self.draw_app_icon(dc, group, icon);
                let text_x = icon.r + px(10.0);
                text(
                    dc,
                    &group.title,
                    Rect::new(
                        text_x,
                        item.t + px(6.0),
                        item.r - px(78.0),
                        item.t + px(24.0),
                    ),
                    self.fonts.ui12s,
                    theme::STRONG,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                text(
                    dc,
                    &format!("×{} · {}", group.count, fmt_bytes(group.ram)),
                    Rect::new(
                        text_x,
                        item.t + px(24.0),
                        item.r - px(78.0),
                        item.t + px(40.0),
                    ),
                    self.fonts.mono10,
                    theme::DIM,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
                let button = Rect::new(
                    item.r - px(8.0) - px(60.0),
                    item.t + px(10.0),
                    item.r - px(8.0),
                    item.t + px(36.0),
                );
                let close_hovered = self.hover == Some(Hit::OverviewClose(group.key.clone()));
                if close_hovered {
                    round_rect(dc, button, px(5.0), Some(theme::RED), None);
                } else {
                    round_rect(dc, button, px(5.0), None, Some((theme::LINE2, 1)));
                }
                text(
                    dc,
                    "Close",
                    button,
                    self.fonts.ui11,
                    if close_hovered {
                        theme::WHITE
                    } else {
                        theme::TEXT
                    },
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                self.hits.push((item, Hit::OverviewPick(group.key.clone())));
                self.hits
                    .push((button, Hit::OverviewClose(group.key.clone())));
                y += px(46.0);
            }
        }

        y += px(22.0);
        text(
            dc,
            "LEGEND",
            Rect::new(r.l + px(18.0), y, r.r - px(18.0), y + px(16.0)),
            self.fonts.ui10s,
            theme::DIM,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        y += px(22.0);
        for (index, (label, fg, bg, icon, text_value)) in legends.iter().enumerate() {
            self.flag_chip(dc, r.l + px(18.0), y + px(2.0), label, *fg, *bg, *icon);
            let text_rect = Rect::new(
                r.l + px(18.0) + px(92.0),
                y,
                r.r - px(18.0),
                y + legend_heights[index] - px(10.0),
            );
            text(
                dc,
                text_value,
                text_rect,
                self.fonts.ui11,
                theme::MUTED,
                DT_LEFT | DT_TOP | DT_WORDBREAK,
            );
            y += legend_heights[index];
        }
        y += px(18.0);
        text(
            dc,
            "Runs locally · no data is sent",
            Rect::new(r.l + px(18.0), y, r.r - px(18.0), y + px(20.0)),
            self.fonts.ui10,
            theme::DIM,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        clip_pop(dc, saved);
    }
}
