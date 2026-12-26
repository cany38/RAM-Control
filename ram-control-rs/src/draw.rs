//! Tiny GDI drawing layer: colors, fonts, shapes, text and the double buffer.

use std::ffi::c_void;
use std::ptr::{null_mut};

use windows_sys::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{DI_NORMAL, DrawIconEx, HICON};

use crate::data::wide;

pub const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    r as u32 | ((g as u32) << 8) | ((b as u32) << 16)
}

pub fn blend(a: COLORREF, b: COLORREF, t: f32) -> COLORREF {
    let t = t.clamp(0.0, 1.0);
    let lerp = |x: u32, y: u32| -> u8 {
        let x = (x & 0xFF) as f32;
        let y = (y & 0xFF) as f32;
        (x + (y - x) * t).round().clamp(0.0, 255.0) as u8
    };
    rgb(lerp(a, b), lerp(a >> 8, b >> 8), lerp(a >> 16, b >> 16))
}

pub mod theme {
    use super::rgb;

    pub const BG: u32 = rgb(10, 14, 21);
    pub const PANEL: u32 = rgb(15, 20, 29);
    pub const PANEL2: u32 = rgb(21, 28, 40);
    pub const ELEV: u32 = rgb(26, 34, 48);
    pub const HOVER: u32 = rgb(20, 27, 38);
    pub const SEL: u32 = rgb(18, 32, 58);
    pub const LINE: u32 = rgb(31, 40, 54);
    pub const LINE2: u32 = rgb(43, 54, 72);
    pub const TEXT: u32 = rgb(201, 209, 224);
    pub const STRONG: u32 = rgb(242, 245, 251);
    pub const MUTED: u32 = rgb(135, 146, 166);
    pub const DIM: u32 = rgb(91, 102, 121);
    pub const BLUE: u32 = rgb(59, 130, 246);
    pub const BLUE2: u32 = rgb(111, 161, 255);
    pub const BLUE_SOFT: u32 = rgb(22, 35, 58);
    pub const BLUE_DARK: u32 = rgb(27, 46, 82);
    pub const RED: u32 = rgb(255, 90, 106);
    pub const RED_SOFT: u32 = rgb(42, 24, 32);
    pub const RED_LINE: u32 = rgb(90, 42, 52);
    pub const ORANGE: u32 = rgb(255, 165, 61);
    pub const ORANGE_SOFT: u32 = rgb(42, 33, 22);
    pub const ORANGE_LINE: u32 = rgb(92, 67, 36);
    pub const GREEN: u32 = rgb(52, 211, 174);
    pub const GREEN_SOFT: u32 = rgb(18, 42, 38);
    pub const WHITE: u32 = rgb(255, 255, 255);

    pub const RED_HOVER: u32 = rgb(255, 110, 124);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
}

impl Rect {
    pub const fn new(l: i32, t: i32, r: i32, b: i32) -> Self {
        Self { l, t, r, b }
    }

    pub fn from_size(w: i32, h: i32) -> Self {
        Self::new(0, 0, w, h)
    }

    pub fn w(self) -> i32 {
        self.r - self.l
    }

    pub fn h(self) -> i32 {
        self.b - self.t
    }

    pub fn inset(self, dx: i32, dy: i32) -> Self {
        Self::new(self.l + dx, self.t + dy, self.r - dx, self.b - dy)
    }

    pub fn offset(self, dx: i32, dy: i32) -> Self {
        Self::new(self.l + dx, self.t + dy, self.r + dx, self.b + dy)
    }

    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.l && x < self.r && y >= self.t && y < self.b
    }

    pub fn to_rect(self) -> RECT {
        RECT {
            left: self.l,
            top: self.t,
            right: self.r,
            bottom: self.b,
        }
    }
}

#[link(name = "msimg32")]
unsafe extern "system" {
    fn GradientFill(
        hdc: HDC,
        pvertex: *const TRIVERTEX,
        nvertex: u32,
        pmesh: *const c_void,
        nmesh: u32,
        dwmode: u32,
    ) -> i32;
}

pub fn fill_rect(dc: HDC, rect: Rect, color: COLORREF) {
    if rect.w() <= 0 || rect.h() <= 0 {
        return;
    }
    let brush = unsafe { CreateSolidBrush(color) };
    let r = rect.to_rect();
    unsafe {
        FillRect(dc, &r, brush);
        DeleteObject(brush as HGDIOBJ);
    }
}

pub fn hline(dc: HDC, x1: i32, x2: i32, y: i32, color: COLORREF, width: i32) {
    if x2 <= x1 {
        return;
    }
    let pen = unsafe { CreatePen(PS_SOLID, width, color) };
    unsafe {
        let old = SelectObject(dc, pen as HGDIOBJ);
        MoveToEx(dc, x1, y, null_mut());
        LineTo(dc, x2, y);
        SelectObject(dc, old);
        DeleteObject(pen as HGDIOBJ);
    }
}

pub fn vline(dc: HDC, x: i32, y1: i32, y2: i32, color: COLORREF, width: i32) {
    if y2 <= y1 {
        return;
    }
    let pen = unsafe { CreatePen(PS_SOLID, width, color) };
    unsafe {
        let old = SelectObject(dc, pen as HGDIOBJ);
        MoveToEx(dc, x, y1, null_mut());
        LineTo(dc, x, y2);
        SelectObject(dc, old);
        DeleteObject(pen as HGDIOBJ);
    }
}

pub fn line(
    dc: HDC,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    color: COLORREF,
    width: i32,
) {
    let pen = unsafe { CreatePen(PS_SOLID, width, color) };
    unsafe {
        let old = SelectObject(dc, pen as HGDIOBJ);
        MoveToEx(dc, x1, y1, null_mut());
        LineTo(dc, x2, y2);
        SelectObject(dc, old);
        DeleteObject(pen as HGDIOBJ);
    }
}

pub fn dashed_hline(
    dc: HDC,
    x1: i32,
    x2: i32,
    y: i32,
    color: COLORREF,
    dash: i32,
    gap: i32,
) {
    let pen = unsafe { CreatePen(PS_SOLID, 1, color) };
    unsafe {
        let old = SelectObject(dc, pen as HGDIOBJ);
        let mut x = x1;
        while x < x2 {
            let end = (x + dash).min(x2);
            MoveToEx(dc, x, y, null_mut());
            LineTo(dc, end, y);
            x = end + gap;
        }
        SelectObject(dc, old);
        DeleteObject(pen as HGDIOBJ);
    }
}

pub fn dashed_vline(
    dc: HDC,
    x: i32,
    y1: i32,
    y2: i32,
    color: COLORREF,
    dash: i32,
    gap: i32,
) {
    let pen = unsafe { CreatePen(PS_SOLID, 1, color) };
    unsafe {
        let old = SelectObject(dc, pen as HGDIOBJ);
        let mut y = y1;
        while y < y2 {
            let end = (y + dash).min(y2);
            MoveToEx(dc, x, y, null_mut());
            LineTo(dc, x, end);
            y = end + gap;
        }
        SelectObject(dc, old);
        DeleteObject(pen as HGDIOBJ);
    }
}

pub fn round_rect(
    dc: HDC,
    rect: Rect,
    radius: i32,
    fill: Option<COLORREF>,
    stroke: Option<(COLORREF, i32)>,
) {
    if rect.w() <= 0 || rect.h() <= 0 {
        return;
    }
    unsafe {
        let brush = match fill {
            Some(color) => CreateSolidBrush(color),
            None => GetStockObject(NULL_BRUSH) as HBRUSH,
        };
        let pen = match stroke {
            Some((color, width)) => CreatePen(PS_SOLID, width, color),
            None => GetStockObject(NULL_PEN) as HPEN,
        };
        let old_brush = SelectObject(dc, brush as HGDIOBJ);
        let old_pen = SelectObject(dc, pen as HGDIOBJ);
        RoundRect(dc, rect.l, rect.t, rect.r, rect.b, radius * 2, radius * 2);
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        if fill.is_some() {
            DeleteObject(brush as HGDIOBJ);
        }
        if stroke.is_some() {
            DeleteObject(pen as HGDIOBJ);
        }
    }
}

pub fn circle(
    dc: HDC,
    cx: i32,
    cy: i32,
    radius: i32,
    fill: Option<COLORREF>,
    stroke: Option<(COLORREF, i32)>,
) {
    if radius <= 0 {
        return;
    }
    unsafe {
        let brush = match fill {
            Some(color) => CreateSolidBrush(color),
            None => GetStockObject(NULL_BRUSH) as HBRUSH,
        };
        let pen = match stroke {
            Some((color, width)) => CreatePen(PS_SOLID, width, color),
            None => GetStockObject(NULL_PEN) as HPEN,
        };
        let old_brush = SelectObject(dc, brush as HGDIOBJ);
        let old_pen = SelectObject(dc, pen as HGDIOBJ);
        Ellipse(dc, cx - radius, cy - radius, cx + radius, cy + radius);
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        if fill.is_some() {
            DeleteObject(brush as HGDIOBJ);
        }
        if stroke.is_some() {
            DeleteObject(pen as HGDIOBJ);
        }
    }
}

pub fn fill_polygon(dc: HDC, points: &[POINT], color: COLORREF) {
    if points.len() < 3 {
        return;
    }
    unsafe {
        let brush = CreateSolidBrush(color);
        let pen = GetStockObject(NULL_PEN) as HPEN;
        let old_brush = SelectObject(dc, brush as HGDIOBJ);
        let old_pen = SelectObject(dc, pen as HGDIOBJ);
        Polygon(dc, points.as_ptr(), points.len() as i32);
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        DeleteObject(brush as HGDIOBJ);
    }
}

pub fn gradient_v(
    dc: HDC,
    rect: Rect,
    top: COLORREF,
    bottom: COLORREF,
    alpha_top: u8,
    alpha_bottom: u8,
) {
    if rect.w() <= 0 || rect.h() <= 0 {
        return;
    }
    let vertex = [
        TRIVERTEX {
            x: rect.l,
            y: rect.t,
            Red: ((top & 0xFF) as u16) * 257,
            Green: (((top >> 8) & 0xFF) as u16) * 257,
            Blue: (((top >> 16) & 0xFF) as u16) * 257,
            Alpha: (alpha_top as u16) * 257,
        },
        TRIVERTEX {
            x: rect.r,
            y: rect.b,
            Red: ((bottom & 0xFF) as u16) * 257,
            Green: (((bottom >> 8) & 0xFF) as u16) * 257,
            Blue: (((bottom >> 16) & 0xFF) as u16) * 257,
            Alpha: (alpha_bottom as u16) * 257,
        },
    ];
    let mesh = GRADIENT_RECT {
        UpperLeft: 0,
        LowerRight: 1,
    };
    unsafe {
        GradientFill(
            dc,
            vertex.as_ptr(),
            2,
            &mesh as *const _ as *const c_void,
            1,
            GRADIENT_FILL_RECT_V as u32,
        );
    }
}

pub fn alpha_rect(dc: HDC, rect: Rect, color: COLORREF, alpha: u8) {
    gradient_v(dc, rect, color, color, alpha, alpha);
}

pub fn text(
    dc: HDC,
    value: &str,
    rect: Rect,
    font: HFONT,
    color: COLORREF,
    flags: DRAW_TEXT_FORMAT,
) -> i32 {
    let value = crate::i18n::localize(value);
    if value.is_empty() || font.is_null() {
        return 0;
    }
    unsafe {
        let old = SelectObject(dc, font as HGDIOBJ);
        SetTextColor(dc, color);
        SetBkMode(dc, TRANSPARENT as i32);
        let wide_value = wide(value);
        let mut r = rect.to_rect();
        let result = DrawTextW(
            dc,
            wide_value.as_ptr(),
            -1,
            &mut r,
            flags | DT_NOPREFIX,
        );
        SelectObject(dc, old);
        result
    }
}

pub fn text_width(dc: HDC, value: &str, font: HFONT) -> i32 {
    let value = crate::i18n::localize(value);
    if value.is_empty() || font.is_null() {
        return 0;
    }
    unsafe {
        let old = SelectObject(dc, font as HGDIOBJ);
        let wide_value = wide(value);
        let mut size = SIZE { cx: 0, cy: 0 };
        GetTextExtentPoint32W(
            dc,
            wide_value.as_ptr(),
            (wide_value.len() - 1) as i32,
            &mut size,
        );
        SelectObject(dc, old);
        size.cx
    }
}

pub fn measure_text(
    dc: HDC,
    value: &str,
    width: i32,
    font: HFONT,
    flags: DRAW_TEXT_FORMAT,
) -> i32 {
    let value = crate::i18n::localize(value);
    if value.is_empty() || font.is_null() {
        return 0;
    }
    unsafe {
        let old = SelectObject(dc, font as HGDIOBJ);
        let wide_value = wide(value);
        let mut r = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: 0,
        };
        DrawTextW(
            dc,
            wide_value.as_ptr(),
            -1,
            &mut r,
            flags | DT_NOPREFIX | DT_CALCRECT,
        );
        SelectObject(dc, old);
        r.bottom - r.top
    }
}

pub fn clip_push(dc: HDC, rect: Rect) -> i32 {
    unsafe {
        let saved = SaveDC(dc);
        IntersectClipRect(dc, rect.l, rect.t, rect.r, rect.b);
        saved
    }
}

pub fn clip_pop(dc: HDC, saved: i32) {
    unsafe {
        RestoreDC(dc, saved);
    }
}

pub fn draw_icon(dc: HDC, icon: HICON, rect: Rect) {    if icon.is_null() || rect.w() <= 0 || rect.h() <= 0 {
        return;
    }
    unsafe {
        DrawIconEx(
            dc,
            rect.l,
            rect.t,
            icon,
            rect.w(),
            rect.h(),
            0,
            null_mut(),
            DI_NORMAL,
        );
    }
}

pub fn make_font(scale: f32, size: f32, weight: i32, face: &str) -> HFONT {
    let height = -((size * scale).round().max(8.0) as i32);
    let face_w = wide(face);
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            face_w.as_ptr(),
        )
    }
}

#[derive(Default)]
pub struct Fonts {
    pub ui10: HFONT,
    pub ui10s: HFONT,
    pub ui11: HFONT,
    pub ui11s: HFONT,
    pub ui12: HFONT,
    pub ui12s: HFONT,
    pub ui13: HFONT,
    pub ui13s: HFONT,
    pub ui15s: HFONT,
    pub ui16s: HFONT,
    pub ui28: HFONT,
    pub mono9: HFONT,
    pub mono10: HFONT,
    pub mono11: HFONT,
    pub mono12s: HFONT,
}

impl Fonts {
    pub fn new(scale: f32) -> Self {
        let ui = "Segoe UI";
        let mono = "Consolas";
        Self {
            ui10: make_font(scale, 10.0, 400, ui),
            ui10s: make_font(scale, 10.0, 600, ui),
            ui11: make_font(scale, 11.0, 400, ui),
            ui11s: make_font(scale, 11.0, 600, ui),
            ui12: make_font(scale, 12.0, 400, ui),
            ui12s: make_font(scale, 12.0, 600, ui),
            ui13: make_font(scale, 13.0, 400, ui),
            ui13s: make_font(scale, 13.0, 600, ui),
            ui15s: make_font(scale, 15.0, 600, ui),
            ui16s: make_font(scale, 16.0, 600, ui),
            ui28: make_font(scale, 28.0, 400, ui),
            mono9: make_font(scale, 9.0, 400, mono),
            mono10: make_font(scale, 10.0, 400, mono),
            mono11: make_font(scale, 11.0, 400, mono),
            mono12s: make_font(scale, 12.0, 600, mono),
        }
    }

    pub fn destroy(&mut self) {
        let fonts = [
            self.ui10, self.ui10s, self.ui11, self.ui11s, self.ui12, self.ui12s, self.ui13,
            self.ui13s, self.ui15s, self.ui16s, self.ui28, self.mono9, self.mono10, self.mono11,
            self.mono12s,
        ];
        for font in fonts {
            if !font.is_null() {
                unsafe {
                    DeleteObject(font as HGDIOBJ);
                }
            }
        }
        *self = Self::default();
    }
}

pub struct BackBuffer {
    dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    pub w: i32,
    pub h: i32,
}

impl Default for BackBuffer {
    fn default() -> Self {
        Self {
            dc: null_mut(),
            bitmap: null_mut(),
            old_bitmap: null_mut(),
            w: 0,
            h: 0,
        }
    }
}

impl BackBuffer {
    pub fn ensure(&mut self, hwnd: HWND, width: i32, height: i32) -> HDC {
        if width <= 0 || height <= 0 {
            return null_mut();
        }
        if self.dc.is_null() || self.w != width || self.h != height {
            self.destroy();
            unsafe {
                let screen = GetDC(hwnd);
                self.dc = CreateCompatibleDC(screen);
                self.bitmap = CreateCompatibleBitmap(screen, width, height);
                ReleaseDC(hwnd, screen);
                if self.dc.is_null() || self.bitmap.is_null() {
                    self.destroy();
                    return null_mut();
                }
                self.old_bitmap = SelectObject(self.dc, self.bitmap as HGDIOBJ);
                self.w = width;
                self.h = height;
            }
        }
        self.dc
    }

    pub fn destroy(&mut self) {
        if !self.dc.is_null() {
            unsafe {
                if !self.old_bitmap.is_null() {
                    SelectObject(self.dc, self.old_bitmap);
                }
                if !self.bitmap.is_null() {
                    DeleteObject(self.bitmap as HGDIOBJ);
                }
                DeleteDC(self.dc);
            }
        }
        self.dc = null_mut();
        self.bitmap = null_mut();
        self.old_bitmap = null_mut();
        self.w = 0;
        self.h = 0;
    }
}

pub const PALETTE: [COLORREF; 10] = [
    rgb(47, 111, 224),
    rgb(14, 159, 134),
    rgb(139, 92, 246),
    rgb(217, 119, 6),
    rgb(8, 145, 178),
    rgb(219, 39, 119),
    rgb(109, 91, 208),
    rgb(13, 148, 136),
    rgb(234, 88, 12),
    rgb(79, 107, 237),
];

pub fn avatar_color(key: &str) -> COLORREF {
    let mut hash: u32 = 0;
    for byte in key.bytes() {
        hash = hash.wrapping_mul(31).wrapping_add(byte as u32);
    }
    PALETTE[(hash as usize) % PALETTE.len()]
}

pub fn initial(text: &str) -> String {
    text.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_else(|| "?".to_string())
}
