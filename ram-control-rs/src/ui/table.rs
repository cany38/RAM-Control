//! Toolbar, sortable header, virtualized process rows and the custom scrollbar.

use super::*;

impl AppState {
    pub(super) fn paint_toolbar(
        &mut self,
        dc: HDC,
        layout: &Layout,
        snap: Option<&Snapshot>,
        groups: &[&Group],
    ) {
        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        let bar = layout.toolbar;
        fill_rect(dc, bar, theme::PANEL);
        hline(dc, 0, layout.client.r, bar.b - 1, theme::LINE, 1);

        let search_w = if layout.list.w() >= px(900.0) {
            px(280.0)
        } else {
            px(200.0)
        };
        let search = Rect::new(
            bar.l + px(14.0),
            bar.t + px(10.0),
            bar.l + px(14.0) + search_w,
            bar.t + px(42.0),
        );
        let border = if self.search_focus {
            theme::BLUE
        } else {
            theme::LINE2
        };
        round_rect(dc, search, px(7.0), Some(theme::BG), Some((border, 1)));
        let cy = search.t + search.h() / 2;
        circle(
            dc,
            search.l + px(14.0),
            cy,
            px(5.0),
            None,
            Some((theme::MUTED, 1)),
        );
        line(
            dc,
            search.l + px(18.0),
            cy + px(4.0),
            search.l + px(22.0),
            cy + px(8.0),
            theme::MUTED,
            1,
        );
        let text_x = search.l + px(30.0);
        let text_right = search.r - px(32.0);
        if self.query.is_empty() {
            text(
                dc,
                "Search apps",
                Rect::new(text_x, search.t, text_right, search.b),
                self.fonts.ui12,
                theme::DIM,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        } else {
            text(
                dc,
                &self.query,
                Rect::new(text_x, search.t, text_right, search.b),
                self.fonts.ui12,
                theme::TEXT,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }
        if self.search_focus && self.caret_on {
            let width = text_width(dc, &self.query, self.fonts.ui12);
            let caret_x = (text_x + width).min(text_right - px(2.0));
            vline(dc, caret_x, cy - px(7.0), cy + px(7.0), theme::TEXT, 1);
        }
        if self.query.is_empty() && !self.search_focus {
            let key_rect = Rect::new(
                search.r - px(10.0) - px(18.0),
                cy - px(9.0),
                search.r - px(10.0),
                cy + px(9.0),
            );
            round_rect(
                dc,
                key_rect,
                px(4.0),
                Some(theme::PANEL),
                Some((theme::LINE2, 1)),
            );
            text(
                dc,
                "/",
                key_rect,
                self.fonts.mono9,
                theme::DIM,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }
        self.hits.push((search, Hit::Search));

        let total = snap.map(|snapshot| snapshot.groups.len()).unwrap_or(0);
        let apps = snap
            .map(|snapshot| {
                snapshot
                    .groups
                    .iter()
                    .filter(|group| !group.level.is_system())
                    .count()
            })
            .unwrap_or(0);
        let system = total.saturating_sub(apps);
        let items = [
            (Filter::All, "All", total),
            (Filter::Apps, "Apps", apps),
            (Filter::System, "System", system),
        ];
        let mut widths = [0i32; 3];
        for (index, (_, label, count)) in items.iter().enumerate() {
            widths[index] = (text_width(dc, label, self.fonts.ui11)
                + px(6.0)
                + text_width(dc, &fmt_int(*count as u64), self.fonts.mono9)
                + px(20.0))
            .max(px(64.0));
        }
        let seg_width = widths.iter().sum::<i32>() + px(4.0);
        let seg = Rect::new(
            search.r + px(10.0),
            bar.t + px(10.0),
            search.r + px(10.0) + seg_width,
            bar.t + px(42.0),
        );
        round_rect(dc, seg, px(7.0), Some(theme::BG), Some((theme::LINE2, 1)));
        let mut x = seg.l + px(2.0);
        for (index, (filter, label, count)) in items.iter().enumerate() {
            let button = Rect::new(x, seg.t + px(2.0), x + widths[index], seg.b - px(2.0));
            let active = self.filter == *filter;
            let hovered = self.hover == Some(Hit::Filter(*filter));
            if active {
                round_rect(
                    dc,
                    button,
                    px(5.0),
                    Some(theme::PANEL2),
                    Some((blend(theme::LINE2, theme::BLUE, 0.25), 1)),
                );
            }
            text(
                dc,
                label,
                Rect::new(button.l + px(8.0), button.t, button.r, button.b),
                self.fonts.ui11,
                if active {
                    theme::STRONG
                } else if hovered {
                    theme::TEXT
                } else {
                    theme::MUTED
                },
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
            let count_x = button.l + px(8.0) + text_width(dc, label, self.fonts.ui11) + px(6.0);
            text(
                dc,
                &fmt_int(*count as u64),
                Rect::new(count_x, button.t, button.r - px(4.0), button.b),
                self.fonts.mono9,
                if active { theme::BLUE2 } else { theme::DIM },
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
            self.hits.push((button, Hit::Filter(*filter)));
            x += widths[index];
        }

        let narrow = layout.list.w() < px(940.0);
        let multi_label = if narrow { "Grouped" } else { "Grouped on" };
        let multi_width = text_width(dc, multi_label, self.fonts.ui11) + px(38.0);
        let multi = Rect::new(
            seg.r + px(10.0),
            bar.t + px(10.0),
            seg.r + px(10.0) + multi_width,
            bar.t + px(42.0),
        );
        if self.multi {
            round_rect(
                dc,
                multi,
                px(7.0),
                Some(theme::BLUE_SOFT),
                Some((theme::BLUE, 1)),
            );
        } else {
            round_rect(dc, multi, px(7.0), Some(theme::BG), Some((theme::LINE2, 1)));
        }
        let icon_color = if self.multi {
            theme::BLUE2
        } else {
            theme::MUTED
        };
        let icon_x = multi.l + px(10.0);
        let icon_y = multi.t + multi.h() / 2 - px(6.0);
        round_rect(
            dc,
            Rect::new(
                icon_x + px(3.0),
                icon_y,
                icon_x + px(12.0),
                icon_y + px(9.0),
            ),
            px(2.0),
            None,
            Some((icon_color, 1)),
        );
        round_rect(
            dc,
            Rect::new(
                icon_x,
                icon_y + px(3.0),
                icon_x + px(9.0),
                icon_y + px(12.0),
            ),
            px(2.0),
            None,
            Some((icon_color, 1)),
        );
        text(
            dc,
            multi_label,
            Rect::new(multi.l + px(26.0), multi.t, multi.r, multi.b),
            self.fonts.ui11,
            if self.multi {
                theme::BLUE2
            } else if self.hover == Some(Hit::Multi) {
                theme::TEXT
            } else {
                theme::MUTED
            },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        self.hits.push((multi, Hit::Multi));

        let count_area = Rect::new(multi.r + px(14.0), bar.t, layout.list.r - px(14.0), bar.b);
        if count_area.w() > px(150.0) {
            let ram: u64 = groups.iter().map(|group| group.ram).sum();
            let label = crate::i18n::format(
                "{} apps · {}",
                &[&groups.len().to_string(), &fmt_bytes(ram)],
            );
            text(
                dc,
                &label,
                count_area,
                self.fonts.ui11,
                theme::DIM,
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
            );
        }
    }

    pub(super) fn paint_table(
        &mut self,
        dc: HDC,
        layout: &Layout,
        snap: Option<&Snapshot>,
        groups: &[&Group],
    ) {
        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        let thead = layout.thead;
        fill_rect(dc, thead, theme::PANEL);
        hline(dc, 0, layout.client.r, thead.b - 1, theme::LINE, 1);
        let cols = layout.cols;

        let headers = [
            (SortKey::Title, "App", cols.app, 0u8),
            (SortKey::Count, "Count", cols.count, 1),
            (SortKey::Ram, "RAM", cols.ram, 2),
            (SortKey::Private, "Commit", cols.private, 2),
            (SortKey::Cpu, "CPU", cols.cpu, 2),
        ];
        for (key, label, column, align) in headers {
            let active = self.sort == key;
            let hovered = self.hover == Some(Hit::Header(key));
            let color = if active {
                theme::STRONG
            } else if hovered {
                theme::TEXT
            } else {
                theme::MUTED
            };
            let rect = Rect::new(column.l, thead.t, column.r, thead.b);
            let width = text_width(dc, label, self.fonts.ui10s);
            match align {
                0 => {
                    text(
                        dc,
                        label,
                        Rect::new(rect.l, rect.t, rect.l + width + px(4.0), rect.b),
                        self.fonts.ui10s,
                        color,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                    );
                    if active {
                        draw_triangle(
                            dc,
                            rect.l + width + px(8.0),
                            rect.t + rect.h() / 2,
                            px(3.0),
                            self.sort_dir > 0,
                            color,
                        );
                    }
                }
                1 => {
                    let cx = (rect.l + rect.r) / 2;
                    text(
                        dc,
                        label,
                        Rect::new(cx - px(30.0), rect.t, cx + px(30.0), rect.b),
                        self.fonts.ui10s,
                        color,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                    if active {
                        draw_triangle(
                            dc,
                            cx + px(30.0) + px(2.0),
                            rect.t + rect.h() / 2,
                            px(3.0),
                            self.sort_dir > 0,
                            color,
                        );
                    }
                }
                _ => {
                    text(
                        dc,
                        label,
                        Rect::new(rect.r - width, rect.t, rect.r, rect.b),
                        self.fonts.ui10s,
                        color,
                        DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
                    );
                    if active {
                        draw_triangle(
                            dc,
                            rect.r - width - px(8.0),
                            rect.t + rect.h() / 2,
                            px(3.0),
                            self.sort_dir > 0,
                            color,
                        );
                    }
                }
            }
            self.hits.push((rect, Hit::Header(key)));
        }

        let rows = layout.rows;
        let row_h = px(50.0);
        self.row_h = row_h;
        self.list_view_h = rows.h();
        let content_h = groups.len() as i32 * row_h;
        let max_scroll = (content_h - rows.h()).max(0);
        self.list_max_scroll = max_scroll;
        self.scroll_list = self.scroll_list.clamp(0, max_scroll);

        let saved = clip_push(dc, rows);
        let max_ram = groups
            .iter()
            .map(|group| group.ram)
            .max()
            .unwrap_or(1)
            .max(1);
        if groups.is_empty() {
            let message = if snap.is_none() {
                "Collecting data...".to_string()
            } else if !self.query.trim().is_empty() {
                crate::i18n::format("No app matches \"{}\".", &[self.query.trim()])
            } else {
                "Nothing matches this filter.".to_string()
            };
            text(
                dc,
                &message,
                rows,
                self.fonts.ui12,
                theme::MUTED,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        } else {
            let start = (self.scroll_list / row_h).max(0) as usize;
            let offset = self.scroll_list % row_h;
            let mut index = start;
            while index < groups.len() {
                let y = rows.t + (index as i32 - start as i32) * row_h - offset;
                if y >= rows.b {
                    break;
                }
                let row = Rect::new(layout.list.l, y, layout.list.r, y + row_h);
                self.paint_row(dc, layout, groups[index], row, max_ram);
                index += 1;
            }
        }
        clip_pop(dc, saved);

        self.paint_scrollbar(dc, layout, content_h);
    }

    fn paint_row(&mut self, dc: HDC, layout: &Layout, group: &Group, row: Rect, max_ram: u64) {
        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        let cols = layout.cols;
        let selected = self.selected.as_deref() == Some(group.key.as_str());
        let hovered = match &self.hover {
            Some(Hit::Row(key)) | Some(Hit::RowClose(key)) => key == &group.key,
            _ => false,
        };
        let system = group.level.is_system();

        if system {
            let base = if selected {
                blend(theme::SEL, theme::RED, 0.24)
            } else if hovered {
                blend(theme::BG, theme::RED, 0.20)
            } else {
                blend(theme::BG, theme::RED, 0.11)
            };
            fill_rect(dc, row, base);
        } else if selected {
            fill_rect(dc, row, theme::SEL);
        } else if hovered {
            fill_rect(dc, row, theme::HOVER);
        }
        hline(dc, row.l, row.r, row.b - 1, theme::LINE, 1);
        if selected {
            fill_rect(
                dc,
                Rect::new(row.l, row.t, row.l + px(2.0), row.b),
                theme::BLUE,
            );
        } else if system {
            fill_rect(
                dc,
                Rect::new(row.l, row.t + px(8.0), row.l + px(2.0), row.b - px(8.0)),
                theme::RED,
            );
        }

        let icon = Rect::new(
            cols.app.l,
            row.t + px(11.0),
            cols.app.l + px(28.0),
            row.t + px(39.0),
        );
        self.draw_app_icon(dc, group, icon);

        let title_x = icon.r + px(10.0);
        let title_right = cols.count.l - px(12.0);
        let flag = flag_for(group);
        let flag_w = flag
            .map(|(label, _, _, icon)| {
                text_width(dc, label, self.fonts.ui10s) + px(12.0) + if icon { px(10.0) } else { 0 }
            })
            .unwrap_or(0);
        let max_title_w =
            (title_right - title_x - if flag_w > 0 { flag_w + px(7.0) } else { 0 }).max(px(20.0));
        let full_w = text_width(dc, &group.title, self.fonts.ui13s);
        let used_w = full_w.min(max_title_w);
        text(
            dc,
            &group.title,
            Rect::new(
                title_x,
                row.t + px(8.0),
                title_x + max_title_w,
                row.t + px(27.0),
            ),
            self.fonts.ui13s,
            theme::STRONG,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        if let Some((label, fg, bg, icon)) = flag {
            self.flag_chip(
                dc,
                title_x + used_w + px(7.0),
                row.t + px(9.0),
                label,
                fg,
                bg,
                icon,
            );
        }

        let subtitle = Rect::new(title_x, row.t + px(27.0), title_right, row.t + px(43.0));
        text(
            dc,
            &group.name,
            subtitle,
            self.fonts.mono10,
            theme::DIM,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        if let Some(path) = &group.exe {
            self.tip_hits.push((subtitle, path.clone()));
        }

        let count_cx = (cols.count.l + cols.count.r) / 2;
        let count_rect = Rect::new(
            count_cx - px(17.0),
            row.t + px(15.0),
            count_cx + px(17.0),
            row.t + px(35.0),
        );
        round_rect(
            dc,
            count_rect,
            px(10.0),
            Some(if group.count > 1 {
                theme::LINE2
            } else {
                theme::PANEL2
            }),
            None,
        );
        text(
            dc,
            &format!("×{}", group.count),
            count_rect,
            self.fonts.mono10,
            if group.count > 1 {
                theme::STRONG
            } else {
                theme::MUTED
            },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        let ram = fmt_bytes(group.ram);
        text(
            dc,
            &ram,
            Rect::new(cols.ram.l, row.t + px(7.0), cols.ram.r, row.t + px(24.0)),
            self.fonts.mono12s,
            theme::STRONG,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
        );
        let bar_y = row.t + px(32.0);
        let bar_h = px(4.0);
        round_rect(
            dc,
            Rect::new(cols.ram.l, bar_y, cols.ram.r, bar_y + bar_h),
            px(2.0),
            Some(theme::LINE),
            None,
        );
        let filled = (((group.ram as f32 / max_ram as f32) * cols.ram.w() as f32).round() as i32)
            .max(px(2.0));
        if filled > 0 {
            round_rect(
                dc,
                Rect::new(
                    cols.ram.l,
                    bar_y,
                    cols.ram.l + filled.min(cols.ram.w()),
                    bar_y + bar_h,
                ),
                px(2.0),
                Some(if system { theme::DIM } else { theme::BLUE }),
                None,
            );
        }

        text(
            dc,
            &fmt_bytes(group.private),
            Rect::new(cols.private.l, row.t, cols.private.r, row.b),
            self.fonts.mono10,
            theme::MUTED,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
        );
        text(
            dc,
            &format_cpu(group.cpu),
            Rect::new(cols.cpu.l, row.t, cols.cpu.r, row.b),
            self.fonts.mono10,
            theme::MUTED,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
        );

        let button = Rect::new(
            cols.action.r - px(64.0),
            row.t + px(11.0),
            cols.action.r,
            row.t + px(39.0),
        );
        let busy = self.busy.contains(&group.key);
        if busy {
            self.draw_spinner(
                dc,
                (button.l + button.r) / 2,
                (button.t + button.b) / 2,
                px(9.0),
                theme::BLUE2,
            );
        } else if group.level == Level::Critical {
            draw_lock(dc, button.l + px(8.0), button.t + px(8.0), theme::DIM);
            text(
                dc,
                "Locked",
                Rect::new(button.l + px(22.0), button.t, button.r, button.b),
                self.fonts.ui10,
                theme::DIM,
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
            );
        } else if group.level == Level::SelfApp {
            draw_lock(dc, button.l + px(8.0), button.t + px(8.0), theme::DIM);
            text(
                dc,
                "Itself",
                Rect::new(button.l + px(22.0), button.t, button.r, button.b),
                self.fonts.ui10,
                theme::DIM,
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
            );
        } else {
            let close_hover = self.hover == Some(Hit::RowClose(group.key.clone()));
            let danger = group.level == Level::System;
            if close_hover {
                round_rect(dc, button, px(6.0), Some(theme::RED), Some((theme::RED, 1)));
            } else {
                round_rect(
                    dc,
                    button,
                    px(6.0),
                    None,
                    Some((
                        if danger {
                            theme::RED_LINE
                        } else {
                            theme::LINE2
                        },
                        1,
                    )),
                );
            }
            text(
                dc,
                "Close",
                button,
                self.fonts.ui11,
                if close_hover {
                    theme::WHITE
                } else if danger {
                    theme::RED
                } else {
                    theme::TEXT
                },
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }

        let hit_top = row.t.max(layout.rows.t);
        let hit_bottom = row.b.min(layout.rows.b);
        if hit_bottom > hit_top {
            self.hits.push((
                Rect::new(row.l, hit_top, row.r, hit_bottom),
                Hit::Row(group.key.clone()),
            ));
            if group.closable && !busy {
                self.hits.push((button, Hit::RowClose(group.key.clone())));
            }
        }
    }

    fn paint_scrollbar(&mut self, dc: HDC, layout: &Layout, content_h: i32) {
        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        let rows = layout.rows;
        if content_h <= rows.h() {
            self.scroll_track = Rect::new(0, 0, 0, 0);
            self.scroll_thumb = Rect::new(0, 0, 0, 0);
            self.scroll_max = 0;
            return;
        }
        let track = Rect::new(
            layout.list.r - px(5.0),
            rows.t + px(4.0),
            layout.list.r - px(2.0),
            rows.b - px(4.0),
        );
        self.scroll_track = track;
        self.scroll_max = self.list_max_scroll;
        round_rect(
            dc,
            track,
            px(2.0),
            Some(blend(theme::PANEL, theme::LINE, 0.55)),
            None,
        );
        let thumb_h =
            ((track.h() as f32 * rows.h() as f32 / content_h as f32).round() as i32).max(px(28.0));
        let travel = (track.h() - thumb_h).max(1);
        let offset = if self.list_max_scroll > 0 {
            (self.scroll_list as f32 / self.list_max_scroll as f32 * travel as f32).round() as i32
        } else {
            0
        };
        let thumb = Rect::new(
            track.l - px(2.0),
            track.t + offset,
            track.r + px(2.0),
            track.t + offset + thumb_h,
        );
        self.scroll_thumb = thumb;
        let color = if self.hover == Some(Hit::ScrollThumb) {
            theme::MUTED
        } else {
            theme::LINE2
        };
        round_rect(dc, thumb, px(2.0), Some(color), None);
        self.hits.push((thumb, Hit::ScrollThumb));
    }
}
