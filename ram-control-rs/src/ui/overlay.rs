//! Confirmation dialog, toasts and hover tooltips.

use super::*;
use crate::draw::rgb;

impl AppState {
    pub(super) fn paint_modal(&mut self, dc: HDC, client: Rect) {
        let Some(modal) = self.modal.as_ref() else {
            return;
        };
        let title = modal.title.clone();
        let key = modal.key.clone();
        let single_pid = if modal.single_process && modal.targets.len() == 1 {
            Some(modal.targets[0].0)
        } else {
            None
        };
        let danger = modal.danger;
        let agree = modal.agree;
        let exe = modal.exe.clone();
        let count = modal.count;
        let freed = modal.freed;
        let reason = modal.reason.clone();
        let self_skipped = modal.self_skipped;
        let force = !modal.asked.is_empty();

        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        alpha_rect(dc, client, rgb(4, 7, 12), 200);

        let card_w = px(470.0).min(client.w() - px(32.0));
        // Same rounding as the drawing rectangles; a wider measure would cut the last line off.
        let inner_w = card_w - 2 * px(22.0);
        let main_text = if let Some(pid) = single_pid {
            crate::i18n::format(
                "Closing {} (process {}). About {} of RAM is freed.",
                &[&title, &pid.to_string(), &fmt_bytes(freed)],
            )
        } else {
            crate::i18n::format(
                "Closing {} ({} processes). About {} of RAM is freed.",
                &[&title, &count.to_string(), &fmt_bytes(freed)],
            )
        };
        let mut small_text = crate::i18n::localize(if force {
            "This app stayed open after the last close request. If it does not close in 2 to 3 seconds this time, it is ended forcibly and unsaved work is lost."
        } else {
            "Windows are asked to close first. After 2 to 3 seconds an app with a window still open (such as a save prompt) is left alone, and processes without a window are ended forcibly."
        })
        .to_string();
        if self_skipped {
            small_text.push_str(crate::i18n::localize(" The RAM Control window is skipped."));
        }
        let main_h = measure_text(dc, &main_text, inner_w, self.fonts.ui13, DT_WORDBREAK);
        let small_h = measure_text(dc, &small_text, inner_w, self.fonts.ui11, DT_WORDBREAK);
        let warn_h = if danger {
            measure_text(
                dc,
                &reason,
                inner_w - 2 * px(10.0),
                self.fonts.ui11,
                DT_WORDBREAK,
            )
        } else {
            0
        };
        let header_h = px(36.0);
        let card_h = px(22.0)
            + header_h
            + px(14.0)
            + main_h
            + px(10.0)
            + small_h
            + if danger {
                px(14.0) + warn_h + px(20.0) + px(10.0) + px(24.0)
            } else {
                0
            }
            + px(18.0)
            + px(34.0)
            + px(20.0);
        let card = Rect::new(
            client.l + (client.w() - card_w) / 2,
            client.t + ((client.h() - card_h) / 2).max(px(16.0)),
            client.l + (client.w() - card_w) / 2 + card_w,
            client.t + ((client.h() - card_h) / 2).max(px(16.0)) + card_h,
        );
        for offset in [px(18.0), px(12.0), px(6.0)] {
            round_rect(
                dc,
                Rect::new(card.l, card.t + offset, card.r, card.b + offset),
                px(14.0),
                Some(rgb(4, 7, 12)),
                None,
            );
        }
        round_rect(
            dc,
            card,
            px(12.0),
            Some(theme::ELEV),
            Some((theme::LINE2, 1)),
        );

        let icon = Rect::new(
            card.l + px(22.0),
            card.t + px(22.0),
            card.l + px(58.0),
            card.t + px(58.0),
        );
        if let Some(hicon) = self.icon(&exe) {
            draw_icon(dc, hicon, icon);
        } else {
            round_rect(dc, icon, px(8.0), Some(avatar_color(&key)), None);
            text(
                dc,
                &initial(&title),
                icon,
                self.fonts.ui16s,
                theme::WHITE,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }
        text(
            dc,
            &crate::i18n::format("Close {}?", &[&title]),
            Rect::new(
                icon.r + px(12.0),
                card.t + px(22.0),
                card.r - px(22.0),
                card.t + px(58.0),
            ),
            self.fonts.ui16s,
            theme::STRONG,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        let mut y = card.t + px(22.0) + header_h + px(14.0);
        text(
            dc,
            &main_text,
            Rect::new(card.l + px(22.0), y, card.r - px(22.0), y + main_h),
            self.fonts.ui13,
            theme::TEXT,
            DT_LEFT | DT_TOP | DT_WORDBREAK,
        );
        y += main_h + px(10.0);
        text(
            dc,
            &small_text,
            Rect::new(card.l + px(22.0), y, card.r - px(22.0), y + small_h),
            self.fonts.ui11,
            theme::MUTED,
            DT_LEFT | DT_TOP | DT_WORDBREAK,
        );
        y += small_h;

        if danger {
            y += px(14.0);
            let warn = Rect::new(
                card.l + px(22.0),
                y,
                card.r - px(22.0),
                y + warn_h + px(20.0),
            );
            round_rect(
                dc,
                warn,
                px(7.0),
                Some(theme::RED_SOFT),
                Some((theme::RED_LINE, 1)),
            );
            text(
                dc,
                &reason,
                Rect::new(
                    warn.l + px(10.0),
                    warn.t + px(10.0),
                    warn.r - px(10.0),
                    warn.b - px(10.0),
                ),
                self.fonts.ui11,
                rgb(255, 179, 185),
                DT_LEFT | DT_TOP | DT_WORDBREAK,
            );
            y = warn.b + px(10.0);
            let check = Rect::new(card.l + px(22.0), y, card.r - px(22.0), y + px(24.0));
            let box_rect = Rect::new(check.l, y + px(4.0), check.l + px(16.0), y + px(20.0));
            if agree {
                round_rect(dc, box_rect, px(4.0), Some(theme::RED), None);
                draw_check_icon(dc, box_rect, theme::WHITE);
            } else {
                round_rect(
                    dc,
                    box_rect,
                    px(4.0),
                    Some(theme::BG),
                    Some((theme::RED_LINE, 1)),
                );
            }
            text(
                dc,
                "I understand this is a system process and want to close it anyway.",
                Rect::new(check.l + px(24.0), check.t, check.r, check.b),
                self.fonts.ui12s,
                theme::STRONG,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            self.hits.push((check, Hit::ModalCheck));
        }

        let footer_y = card.b - px(20.0) - px(34.0);
        let ok = Rect::new(
            card.r - px(22.0) - px(88.0),
            footer_y,
            card.r - px(22.0),
            footer_y + px(34.0),
        );
        let cancel = Rect::new(
            ok.l - px(8.0) - px(84.0),
            footer_y,
            ok.l - px(8.0),
            footer_y + px(34.0),
        );
        let cancel_hovered = self.hover == Some(Hit::ModalCancel);
        round_rect(
            dc,
            cancel,
            px(6.0),
            if cancel_hovered {
                Some(theme::HOVER)
            } else {
                None
            },
            Some((theme::LINE2, 1)),
        );
        text(
            dc,
            "Cancel",
            cancel,
            self.fonts.ui12s,
            theme::TEXT,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        self.hits.push((cancel, Hit::ModalCancel));

        let enabled = !danger || agree;
        let ok_hovered = self.hover == Some(Hit::ModalOk);
        if enabled {
            round_rect(
                dc,
                ok,
                px(6.0),
                Some(if ok_hovered {
                    theme::RED_HOVER
                } else {
                    theme::RED
                }),
                None,
            );
            text(
                dc,
                "Close",
                ok,
                self.fonts.ui12s,
                theme::WHITE,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            self.hits.push((ok, Hit::ModalOk));
        } else {
            round_rect(dc, ok, px(6.0), Some(theme::PANEL2), None);
            text(
                dc,
                "Close",
                ok,
                self.fonts.ui12s,
                theme::DIM,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }
    }

    pub(super) fn paint_toasts(&mut self, dc: HDC, layout: &Layout) {
        if self.toasts.is_empty() {
            return;
        }
        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        let now = Instant::now();
        let mut y = layout.status.t - px(12.0);
        for toast in self.toasts.iter().rev() {
            let width = px(330.0);
            let inner = width - px(14.0) - px(12.0);
            let text_h = measure_text(dc, &toast.text, inner, self.fonts.ui11, DT_WORDBREAK);
            let height = px(12.0) + px(16.0) + px(3.0) + text_h + px(12.0);
            y -= height;
            let age = now.duration_since(toast.born).as_millis() as f32;
            let slide = if age < 180.0 {
                (1.0 - age / 180.0) * px(8.0) as f32
            } else {
                0.0
            };
            let x = px(16.0);
            let top = y + slide.round() as i32;
            let card = Rect::new(x, top, x + width, top + height);
            round_rect(
                dc,
                card.offset(0, px(4.0)),
                px(8.0),
                Some(rgb(4, 7, 12)),
                None,
            );
            round_rect(
                dc,
                card,
                px(8.0),
                Some(theme::ELEV),
                Some((theme::LINE2, 1)),
            );
            let accent = if toast.err { theme::RED } else { theme::GREEN };
            round_rect(
                dc,
                Rect::new(card.l, card.t + px(1.0), card.l + px(3.0), card.b - px(1.0)),
                px(1.0),
                Some(accent),
                None,
            );
            text(
                dc,
                &toast.title,
                Rect::new(
                    card.l + px(14.0),
                    card.t + px(10.0),
                    card.r - px(12.0),
                    card.t + px(27.0),
                ),
                self.fonts.ui12s,
                theme::STRONG,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            text(
                dc,
                &toast.text,
                Rect::new(
                    card.l + px(14.0),
                    card.t + px(27.0),
                    card.r - px(12.0),
                    card.b - px(10.0),
                ),
                self.fonts.ui11,
                theme::MUTED,
                DT_LEFT | DT_TOP | DT_WORDBREAK,
            );
            y -= px(8.0);
        }
    }

    pub(super) fn paint_tooltip(&mut self, dc: HDC, client: Rect) {
        let Some(tip) = self.hover_tip.clone() else {
            return;
        };
        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        let width = px(300.0);
        let inner = width - px(22.0);
        let line_h = measure_text(dc, "Ag", inner, self.fonts.ui11, DT_SINGLELINE).max(px(14.0));
        let lines = wrap_tip(dc, &tip, inner, self.fonts.ui11);
        let height = lines.len() as i32 * line_h + px(14.0);
        let mut x = self.mouse.0 + px(14.0);
        let mut y = self.mouse.1 + px(20.0);
        if x + width > client.r {
            x = self.mouse.0 - width - px(10.0);
        }
        if y + height > client.b {
            y = self.mouse.1 - height - px(10.0);
        }
        x = x.max(px(4.0));
        y = y.max(px(4.0));
        let card = Rect::new(x, y, x + width, y + height);
        round_rect(
            dc,
            card.offset(0, px(3.0)),
            px(6.0),
            Some(rgb(4, 7, 12)),
            None,
        );
        round_rect(dc, card, px(6.0), Some(theme::BG), Some((theme::LINE2, 1)));
        for (index, line) in lines.iter().enumerate() {
            let top = card.t + px(7.0) + index as i32 * line_h;
            text(
                dc,
                line,
                Rect::new(card.l + px(11.0), top, card.r - px(11.0), top + line_h),
                self.fonts.ui11,
                theme::TEXT,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        }
    }

    pub(super) fn paint_context_menu(&mut self, dc: HDC, client: Rect) {
        let Some(menu) = self.menu.as_ref() else {
            return;
        };
        let anchor = (menu.x, menu.y);
        let items: Vec<(String, bool, bool, bool)> = menu
            .items
            .iter()
            .map(|item| {
                (
                    item.label.clone(),
                    item.hit.is_some(),
                    item.enabled,
                    item.danger,
                )
            })
            .collect();
        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        let pad = px(6.0);
        let item_h = px(30.0);
        let sep_h = px(9.0);
        let font = self.fonts.ui12;
        let mut width = px(176.0);
        for (label, is_item, _, _) in &items {
            if *is_item {
                width = width.max(text_width(dc, label, font) + px(46.0));
            }
        }
        let mut height = pad * 2;
        for (_, is_item, _, _) in &items {
            height += if *is_item { item_h } else { sep_h };
        }
        let mut mx = anchor.0;
        let mut my = anchor.1;
        if mx + width > client.r - px(4.0) {
            mx = anchor.0 - width;
        }
        if my + height > client.b - px(4.0) {
            my = anchor.1 - height;
        }
        let mx = mx.clamp(px(4.0), (client.r - width - px(4.0)).max(px(4.0)));
        let my = my.clamp(px(4.0), (client.b - height - px(4.0)).max(px(4.0)));
        let card = Rect::new(mx, my, mx + width, my + height);
        for offset in [px(10.0), px(6.0), px(3.0)] {
            round_rect(
                dc,
                card.offset(0, offset),
                px(8.0),
                Some(rgb(4, 7, 12)),
                None,
            );
        }
        round_rect(
            dc,
            card,
            px(6.0),
            Some(rgb(32, 32, 32)),
            Some((theme::LINE2, 1)),
        );
        let mut cursor_y = my + pad;
        for (index, (label, is_item, enabled, danger)) in items.iter().enumerate() {
            if !*is_item {
                hline(
                    dc,
                    card.l + px(8.0),
                    card.r - px(8.0),
                    cursor_y + sep_h / 2,
                    theme::LINE2,
                    1,
                );
                cursor_y += sep_h;
                continue;
            }
            let item_rect = Rect::new(
                card.l + px(4.0),
                cursor_y,
                card.r - px(4.0),
                cursor_y + item_h,
            );
            let hovered = self.hover == Some(Hit::MenuItem(index)) && *enabled;
            if hovered {
                round_rect(
                    dc,
                    item_rect,
                    px(4.0),
                    Some(if *danger { theme::RED } else { rgb(54, 54, 54) }),
                    None,
                );
            }
            let color = if !*enabled {
                rgb(112, 112, 112)
            } else if *danger {
                if hovered {
                    theme::WHITE
                } else {
                    rgb(255, 122, 132)
                }
            } else if hovered {
                theme::WHITE
            } else {
                rgb(236, 236, 236)
            };
            text(
                dc,
                label,
                Rect::new(
                    item_rect.l + px(12.0),
                    item_rect.t,
                    item_rect.r - px(8.0),
                    item_rect.b,
                ),
                font,
                color,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            self.hits.push((item_rect, Hit::MenuItem(index)));
            cursor_y += item_h;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_long_text_without_losing_characters() {
        let dc = unsafe { CreateCompatibleDC(null_mut()) };
        let mut fonts = crate::draw::Fonts::new(1.0);
        let inner = 280;
        let samples = [
            r"C:\Users\user\AppData\Local\Programs\Microsoft VS Code\Code.exe",
            r"C:\Program Files (x86)\Microsoft\EdgeWebView\Application\159.0.4402\msedgewebview2.exe",
            "Total memory reserved by programs (RAM plus page file). Close to the limit, the system slows down and apps can crash.",
        ];
        for sample in samples {
            let lines = wrap_tip(dc, sample, inner, fonts.ui11);
            assert!(lines.len() >= 2, "should wrap: {lines:?}");
            let joined: String = lines
                .concat()
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            let expected: String = sample.chars().filter(|c| !c.is_whitespace()).collect();
            assert_eq!(joined, expected);
            for line in &lines {
                assert!(
                    text_width(dc, line, fonts.ui11) <= inner,
                    "line too wide ({} > {inner}): {line}",
                    text_width(dc, line, fonts.ui11)
                );
            }
        }
        fonts.destroy();
        unsafe { DeleteDC(dc) };
    }
}

/// Greedy line wrapper that also breaks long unbroken paths at `\` and `/`.
fn wrap_tip(dc: HDC, value: &str, width: i32, font: HFONT) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for para in value.split('\n') {
        let mut tokens: Vec<String> = Vec::new();
        let mut token = String::new();
        for ch in para.chars() {
            token.push(ch);
            if ch == '\\' || ch == '/' || ch == ' ' || ch == ',' || ch == ')' {
                tokens.push(std::mem::take(&mut token));
            }
        }
        if !token.is_empty() {
            tokens.push(token);
        }
        let mut current = String::new();
        for token in tokens {
            let candidate = format!("{current}{token}");
            if !current.trim().is_empty() && text_width(dc, candidate.trim_end(), font) > width {
                lines.push(current.trim_end().to_string());
                current = token.trim_start().to_string();
            } else {
                current = candidate;
            }
            while text_width(dc, current.trim_end(), font) > width && !current.is_empty() {
                let chars: Vec<char> = current.chars().collect();
                let mut fit = 1;
                for count in (1..=chars.len()).rev() {
                    let prefix: String = chars[..count].iter().collect();
                    if text_width(dc, prefix.trim_end(), font) <= width {
                        fit = count;
                        break;
                    }
                }
                let head: String = chars[..fit].iter().collect();
                let tail: String = chars[fit..].iter().collect();
                lines.push(head.trim_end().to_string());
                current = tail.trim_start().to_string();
            }
        }
        if !current.trim().is_empty() || para.is_empty() {
            lines.push(current.trim_end().to_string());
        }
    }
    if lines.is_empty() {
        lines.push(value.to_string());
    }
    lines
}
