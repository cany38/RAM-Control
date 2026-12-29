//! Native Win32 UI: state, events, layout and the shared visual helpers.

mod detail;
mod overlay;
mod pages;
mod performance;
mod startup_icons;
mod table;
mod top;

use std::collections::{HashMap, HashSet};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::data::{
    self, CloseRequest, CloseResult, Collector, Group, Level, Snapshot, fmt_bytes, fmt_int, fmt_pct,
};
use crate::draw::{
    BackBuffer, Fonts, Rect, alpha_rect, avatar_color, blend, circle, clip_pop, clip_push,
    draw_icon, fill_polygon, fill_rect, gradient_v, hline, initial, line, measure_text, round_rect,
    text, text_width, theme, vline,
};
use crate::{metrics, trace};
pub use pages::{Command, WM_APP_WORKSPACE};
use pages::{Page, Workspace};

pub const WM_APP_SNAPSHOT: u32 = WM_APP + 1;
pub const WM_APP_CLOSE: u32 = WM_APP + 2;

const HISTORY: Duration = Duration::from_secs(300);
/// How long an unanswered close request lets the next one end the app forcibly.
const FORCE_WINDOW: Duration = Duration::from_secs(120);
const VK_ESCAPE: u32 = 0x1B;
const VK_RETURN: u32 = 0x0D;
const VK_SPACE: u32 = 0x20;
const VK_DELETE: u32 = 0x2E;
const VK_UP: u32 = 0x26;
const VK_DOWN: u32 = 0x28;
const VK_BACK: u32 = 0x08;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SortKey {
    Title,
    Count,
    Ram,
    Private,
    Cpu,
}

fn filter_file() -> std::path::PathBuf {
    crate::system_pages::local_dir().join("filter.txt")
}

fn load_filter() -> Filter {
    match std::fs::read_to_string(filter_file())
        .unwrap_or_default()
        .trim()
    {
        "apps" => Filter::Apps,
        "system" => Filter::System,
        _ => Filter::All,
    }
}

fn save_filter(filter: Filter) {
    let value = match filter {
        Filter::All => "all\n",
        Filter::Apps => "apps\n",
        Filter::System => "system\n",
    };
    let _ = crate::system_pages::write_local("filter.txt", value);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Filter {
    All,
    Apps,
    System,
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum Hit {
    Nav(Page),
    CollapseNav,
    Workspace(pages::Action),
    Device(String),
    Row(String),
    RowClose(String),
    Header(SortKey),
    Filter(Filter),
    Multi,
    Search,
    DetailClose,
    DetailCloseAll,
    ProcClose(u32),
    OverviewPick(String),
    OverviewClose(String),
    ModalCancel,
    ModalOk,
    ModalCheck,
    ScrollThumb,
    MenuItem(usize),
    Copy(String),
    FileProperties(String),
    RevealFile(String),
    PasteSearch,
    ClearSearch,
    ShowInspector,
    SetLang(crate::i18n::Lang),
}

pub struct ContextItem {
    label: String,
    hit: Option<Hit>,
    enabled: bool,
    danger: bool,
}

pub struct ContextMenu {
    x: i32,
    y: i32,
    items: Vec<ContextItem>,
}

impl ContextItem {
    fn new(label: impl Into<String>, hit: Hit, enabled: bool) -> Self {
        Self {
            label: label.into(),
            hit: Some(hit),
            enabled,
            danger: false,
        }
    }

    fn separator() -> Self {
        Self {
            label: String::new(),
            hit: None,
            enabled: false,
            danger: false,
        }
    }
}

pub struct HistoryPoint {
    pub at: Instant,
    pub time: String,
    pub ram: f32,
    pub used: u64,
    pub commit: Option<f32>,
    pub commit_bytes: u64,
}

pub struct ModalState {
    pub key: String,
    pub title: String,
    pub targets: Vec<(u32, i64)>,
    pub asked: Vec<(u32, i64)>,
    pub single_process: bool,
    pub danger: bool,
    pub agree: bool,
    pub exe: Option<String>,
    pub count: usize,
    pub freed: u64,
    pub reason: String,
    pub self_skipped: bool,
}

pub struct Toast {
    pub title: String,
    pub text: String,
    pub err: bool,
    pub born: Instant,
}

#[derive(Clone, Copy)]
pub struct Cols {
    pub app: Rect,
    pub count: Rect,
    pub ram: Rect,
    pub private: Rect,
    pub cpu: Rect,
    pub action: Rect,
}

pub struct Layout {
    pub client: Rect,
    pub topbar: Rect,
    pub chart: Rect,
    pub list: Rect,
    pub detail: Rect,
    pub status: Rect,
    pub toolbar: Rect,
    pub thead: Rect,
    pub rows: Rect,
    pub cols: Cols,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NoteKind {
    Red,
    Orange,
    Blue,
}

pub struct AppState {
    pub hwnd: HWND,
    pub scale: f32,
    pub fonts: Fonts,
    pub back: BackBuffer,
    pub icons: HashMap<String, Option<HICON>>,
    pub cursor_arrow: HCURSOR,
    pub cursor_hand: HCURSOR,
    pub cursor_cross: HCURSOR,
    pub snap: Option<Arc<Snapshot>>,
    pub last_snap: Option<Instant>,
    pub offline: bool,
    pub history: Vec<HistoryPoint>,
    pub sort: SortKey,
    pub sort_dir: i32,
    pub filter: Filter,
    pub multi: bool,
    pub query: String,
    pub search_focus: bool,
    pub selected: Option<String>,
    pub busy: HashSet<String>,
    pub unanswered: HashMap<(u32, i64), Instant>,
    pub modal: Option<ModalState>,
    pub menu: Option<ContextMenu>,
    pub command_left: i32,
    pub toasts: Vec<Toast>,
    pub scroll_list: i32,
    pub scroll_detail: i32,
    pub list_view_h: i32,
    pub list_max_scroll: i32,
    pub row_h: i32,
    pub detail_view_h: i32,
    pub detail_max_scroll: i32,
    pub scroll_drag: Option<(i32, i32)>,
    pub scroll_track: Rect,
    pub scroll_thumb: Rect,
    pub scroll_max: i32,
    pub chart_hover: Option<i32>,
    pub chart_rect: Rect,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    pub mouse: (i32, i32),
    hits: Vec<(Rect, Hit)>,
    pub tip_hits: Vec<(Rect, String)>,
    pub hover_tip: Option<String>,
    pub mouse_tracked: bool,
    pub caret_on: bool,
    pub caret_at: Instant,
    pub created_at: Instant,
    workspace: Workspace,
    snap_tx: Option<Sender<(Snapshot, metrics::Sample, trace::Interval)>>,
    snap_rx: Receiver<(Snapshot, metrics::Sample, trace::Interval)>,
    tick_tx: Sender<()>,
    tick_rx: Option<Receiver<()>>,
    close_tx: Sender<CloseRequest>,
    close_rx: Option<Receiver<CloseRequest>>,
    close_result_tx: Option<Sender<CloseResult>>,
    close_result_rx: Receiver<CloseResult>,
    sample_wait: Arc<AtomicU64>,
    sample_thread: Option<thread::JoinHandle<()>>,
}

impl AppState {
    pub fn new() -> Self {
        let (snap_tx, snap_rx) = mpsc::channel();
        let (tick_tx, tick_rx) = mpsc::channel();
        let (close_tx, close_rx) = mpsc::channel();
        let (close_result_tx, close_result_rx) = mpsc::channel();
        let workspace = Workspace::new();
        let sample_wait = Arc::new(AtomicU64::new(workspace.interval_ms));
        Self {
            hwnd: null_mut(),
            scale: 1.0,
            fonts: Fonts::default(),
            back: BackBuffer::default(),
            icons: HashMap::new(),
            cursor_arrow: null_mut(),
            cursor_hand: null_mut(),
            cursor_cross: null_mut(),
            snap: None,
            last_snap: None,
            offline: false,
            history: Vec::with_capacity(150),
            sort: SortKey::Ram,
            sort_dir: -1,
            filter: load_filter(),
            multi: false,
            query: String::new(),
            search_focus: false,
            selected: None,
            busy: HashSet::new(),
            unanswered: HashMap::new(),
            modal: None,
            menu: None,
            command_left: 0,
            toasts: Vec::new(),
            scroll_list: 0,
            scroll_detail: 0,
            list_view_h: 0,
            list_max_scroll: 0,
            row_h: 50,
            detail_view_h: 0,
            detail_max_scroll: 0,
            scroll_drag: None,
            scroll_track: Rect::new(0, 0, 0, 0),
            scroll_thumb: Rect::new(0, 0, 0, 0),
            scroll_max: 0,
            chart_hover: None,
            chart_rect: Rect::new(0, 0, 0, 0),
            hover: None,
            pressed: None,
            mouse: (0, 0),
            hits: Vec::new(),
            tip_hits: Vec::new(),
            hover_tip: None,
            mouse_tracked: false,
            caret_on: true,
            caret_at: Instant::now(),
            created_at: Instant::now(),
            workspace,
            snap_tx: Some(snap_tx),
            snap_rx,
            tick_tx,
            tick_rx: Some(tick_rx),
            close_tx,
            close_rx: Some(close_rx),
            close_result_tx: Some(close_result_tx),
            close_result_rx,
            sample_wait,
            sample_thread: None,
        }
    }

    pub fn on_create(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        self.scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };
        self.fonts = Fonts::new(self.scale);
        if self.workspace.page == Page::Startup {
            self.switch_page(Page::Startup);
        }
        unsafe {
            self.cursor_arrow = LoadCursorW(null_mut(), IDC_ARROW);
            self.cursor_hand = LoadCursorW(null_mut(), IDC_HAND);
            self.cursor_cross = LoadCursorW(null_mut(), IDC_CROSS);
            SetTimer(hwnd, 1, 200, None);
        }

        let snap_tx = self.snap_tx.take().expect("snapshot sender");
        let tick_rx = self.tick_rx.take().expect("tick receiver");
        let hwnd_value = hwnd as isize;
        let sample_wait = self.sample_wait.clone();
        self.sample_thread = Some(thread::spawn(move || {
            let mut collector = Collector::new();
            let mut sampler = metrics::Sampler::new();
            let mut trace = trace::Trace::open("Metrics");
            loop {
                let wait = sample_wait.load(Ordering::Relaxed);
                if wait == 0 {
                    break;
                }
                let snapshot = collector.snapshot();
                let metrics = sampler.sample();
                let traffic = trace
                    .as_mut()
                    .map_or_else(Default::default, trace::Trace::sample);
                if snap_tx.send((snapshot, metrics, traffic)).is_err() {
                    break;
                }
                unsafe { PostMessageW(hwnd_value as HWND, WM_APP_SNAPSHOT, 0, 0) };
                match tick_rx.recv_timeout(Duration::from_millis(wait)) {
                    Ok(()) | Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        }));

        let close_rx = self.close_rx.take().expect("close receiver");
        let close_result_tx = self.close_result_tx.take().expect("close result sender");
        let hwnd_value = hwnd as isize;
        thread::spawn(move || {
            let mut collector = Collector::new();
            while let Ok(request) = close_rx.recv() {
                let mut result = collector.close(
                    &request.key,
                    &request.targets,
                    &request.asked,
                    request.allow_system,
                );
                if result.title.is_empty() {
                    result.title = request.title;
                }
                if close_result_tx.send(result).is_err() {
                    break;
                }
                unsafe { PostMessageW(hwnd_value as HWND, WM_APP_CLOSE, 0, 0) };
            }
        });

        self.invalidate();
    }

    pub fn on_paint(&mut self, hdc: HDC) {
        let mut client = unsafe { std::mem::zeroed::<RECT>() };
        unsafe { GetClientRect(self.hwnd, &mut client) };
        let width = client.right - client.left;
        let height = client.bottom - client.top;
        if width <= 0 || height <= 0 {
            return;
        }
        let memory = self.back.ensure(self.hwnd, width, height);
        if memory.is_null() {
            return;
        }
        self.paint(memory, width, height);
        unsafe {
            BitBlt(hdc, 0, 0, width, height, memory, 0, 0, SRCCOPY);
        }
    }

    fn paint(&mut self, dc: HDC, width: i32, height: i32) {
        self.hits.clear();
        self.tip_hits.clear();
        let client = Rect::from_size(width, height);
        let layout = self.layout(client);
        fill_rect(dc, client, theme::BG);

        if self.workspace.page != Page::MemoryOverview {
            self.chart_rect = Rect::new(0, 0, 0, 0);
            self.paint_workspace(dc, client);
            self.paint_toasts(dc, &layout);
            if self.modal.is_some() {
                self.hits.clear();
                self.tip_hits.clear();
                self.paint_modal(dc, client);
            } else if self.menu.is_some() {
                self.paint_context_menu(dc, client);
            } else {
                self.paint_tooltip(dc, client);
            }
            return;
        }

        let snap = self.snap.clone();
        let groups: Vec<&Group> = match snap.as_ref() {
            Some(snapshot) => filtered(
                snapshot,
                self.filter,
                self.multi,
                &self.query,
                self.sort,
                self.sort_dir,
            ),
            None => Vec::new(),
        };

        self.paint_topbar(dc, &layout, snap.as_deref());
        self.paint_chart(dc, &layout);
        self.paint_toolbar(dc, &layout, snap.as_deref(), &groups);
        self.paint_table(dc, &layout, snap.as_deref(), &groups);
        if layout.detail.w() > self.px(40.0) {
            self.paint_detail(dc, &layout, snap.as_deref());
        }
        self.paint_status(dc, &layout, snap.as_deref());
        self.paint_overview_back(dc, client);
        self.paint_toasts(dc, &layout);

        if self.modal.is_some() {
            self.hits.clear();
            self.tip_hits.clear();
            self.paint_modal(dc, client);
        } else if self.menu.is_some() {
            self.paint_context_menu(dc, client);
        } else {
            self.paint_tooltip(dc, client);
        }
    }

    fn layout(&self, client: Rect) -> Layout {
        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        let topbar = Rect::new(0, 0, client.r, px(64.0));
        let chart = Rect::new(0, topbar.b, client.r, topbar.b + px(132.0));
        let status = Rect::new(0, client.b - px(26.0), client.r, client.b);
        let main = Rect::new(0, chart.b, client.r, status.t);
        let detail_w = if client.w() < px(1040.0) {
            0
        } else if client.w() >= px(1260.0) {
            px(372.0)
        } else if client.w() >= px(1140.0) {
            px(340.0)
        } else {
            px(320.0)
        };
        let list = Rect::new(0, main.t, main.r - detail_w - 1, main.b);
        let detail = Rect::new(list.r + 1, main.t, main.r, main.b);
        let toolbar = Rect::new(list.l, list.t, list.r, list.t + px(52.0));
        let thead = Rect::new(list.l, toolbar.b, list.r, toolbar.b + px(34.0));
        let rows = Rect::new(list.l, thead.b, list.r, list.b);
        let cols = self.columns(list, px);
        Layout {
            client,
            topbar,
            chart,
            list,
            detail,
            status,
            toolbar,
            thead,
            rows,
            cols,
        }
    }

    fn columns(&self, list: Rect, px: impl Fn(f32) -> i32) -> Cols {
        let narrow = list.w() < px(940.0);
        let (count_w, ram_w, private_w, cpu_w, action_w) = if narrow {
            (px(50.0), px(142.0), px(88.0), px(56.0), px(82.0))
        } else {
            (px(58.0), px(168.0), px(104.0), px(66.0), px(88.0))
        };
        let pad = px(14.0);
        let gap = px(12.0);
        let right = list.r - pad;
        let action = Rect::new(right - action_w, 0, right, 0);
        let cpu = Rect::new(action.l - gap - cpu_w, 0, action.l - gap, 0);
        let private = Rect::new(cpu.l - gap - private_w, 0, cpu.l - gap, 0);
        let ram = Rect::new(private.l - gap - ram_w, 0, private.l - gap, 0);
        let count = Rect::new(ram.l - gap - count_w, 0, ram.l - gap, 0);
        let app = Rect::new(list.l + pad, 0, count.l - gap, 0);
        Cols {
            app,
            count,
            ram,
            private,
            cpu,
            action,
        }
    }

    pub fn on_timer(&mut self) {
        self.drain();
        self.poll_workspace();
        let before = self.toasts.len();
        let now = Instant::now();
        self.toasts
            .retain(|toast| now.duration_since(toast.born) < Duration::from_millis(5500));
        let mut dirty = before != self.toasts.len();

        if self.search_focus && self.caret_at.elapsed() >= Duration::from_millis(500) {
            self.caret_on = !self.caret_on;
            self.caret_at = Instant::now();
            dirty = true;
        }
        if !self.busy.is_empty() {
            dirty = true;
        }
        if !self.offline
            && self
                .last_snap
                .map(|time| time.elapsed() > Duration::from_secs(6))
                .unwrap_or(false)
        {
            self.offline = true;
            dirty = true;
        }
        if dirty {
            self.invalidate();
        }
    }

    pub fn on_mouse_move(&mut self, x: i32, y: i32) {
        if let Some((start_y, start_scroll)) = self.scroll_drag {
            let travel = (self.scroll_track.h() - self.scroll_thumb.h()).max(1);
            let delta = y - start_y;
            self.scroll_list = start_scroll
                + (delta as f32 / travel as f32 * self.scroll_max as f32).round() as i32;
            self.scroll_list = self.scroll_list.clamp(0, self.scroll_max.max(0));
            self.invalidate();
            return;
        }
        self.mouse = (x, y);
        if !self.mouse_tracked {
            let mut event = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            unsafe { TrackMouseEvent(&mut event) };
            self.mouse_tracked = true;
        }

        let mut dirty = false;
        let hover = self.hit_test(x, y);
        if hover != self.hover {
            self.hover = hover;
            dirty = true;
        }
        let chart_hover = if self.chart_rect.contains(x, y) {
            Some(x)
        } else {
            None
        };
        if chart_hover != self.chart_hover {
            self.chart_hover = chart_hover;
            dirty = true;
        }
        let tip = if self.menu.is_some() {
            None
        } else {
            self.tip_hits
                .iter()
                .rev()
                .find(|(rect, _)| rect.contains(x, y))
                .map(|(_, value)| value.clone())
        };
        if tip != self.hover_tip {
            self.hover_tip = tip;
            dirty = true;
        }
        if dirty {
            self.invalidate();
        }
    }

    pub fn on_mouse_leave(&mut self) {
        self.mouse_tracked = false;
        self.hover = None;
        self.chart_hover = None;
        self.hover_tip = None;
        self.invalidate();
    }

    pub fn on_rbutton_down(&mut self, x: i32, y: i32) {
        self.mouse = (x, y);
        if self.menu.is_some() {
            self.menu = None;
            self.hover = None;
            self.pressed = None;
            self.invalidate();
        }
    }

    pub fn on_rbutton_up(&mut self, x: i32, y: i32) {
        self.mouse = (x, y);
        if self.modal.is_some() || self.menu.is_some() {
            return;
        }
        self.pressed = None;
        self.open_context_menu(x, y);
    }

    pub fn on_mouse_down(&mut self, x: i32, y: i32) {
        self.mouse = (x, y);
        if self.menu.is_some() {
            match self.hit_test(x, y) {
                Some(hit @ Hit::MenuItem(_)) => self.pressed = Some(hit),
                _ => {
                    self.menu = None;
                    self.hover = None;
                    self.pressed = None;
                    self.invalidate();
                }
            }
            return;
        }
        let hit = self.hit_test(x, y);
        if hit == Some(Hit::ScrollThumb) {
            self.scroll_drag = Some((y, self.scroll_list));
            unsafe { SetCapture(self.hwnd) };
            return;
        }
        self.search_focus = hit == Some(Hit::Search);
        if self.search_focus {
            self.caret_at = Instant::now();
            self.caret_on = true;
        }
        self.pressed = hit;
        self.invalidate();
    }

    pub fn on_mouse_up(&mut self, x: i32, y: i32) {
        self.mouse = (x, y);
        if self.scroll_drag.is_some() {
            self.scroll_drag = None;
            unsafe { ReleaseCapture() };
            return;
        }
        if let Some(pressed) = self.pressed.take() {
            if self.hit_test(x, y) == Some(pressed.clone()) {
                self.activate(pressed);
            }
        }
        self.invalidate();
    }

    pub fn on_wheel(&mut self, delta: i32, x: i32, y: i32) {
        if self.modal.is_some() {
            return;
        }
        self.mouse = (x, y);
        let amount = -(delta / 120) * (66.0 * self.scale).round() as i32;
        if self.workspace.page != Page::MemoryOverview {
            self.wheel_workspace(amount, x, y);
            self.invalidate();
            return;
        }
        let mut client = unsafe { std::mem::zeroed::<RECT>() };
        unsafe { GetClientRect(self.hwnd, &mut client) };
        let layout = self.layout(Rect::from_size(
            client.right - client.left,
            client.bottom - client.top,
        ));
        if layout.detail.w() > 1 && self.mouse.0 >= layout.list.r {
            self.scroll_detail =
                (self.scroll_detail + amount).clamp(0, self.detail_max_scroll.max(0));
        } else {
            self.scroll_list = (self.scroll_list + amount).clamp(0, self.list_max_scroll.max(0));
        }
        self.invalidate();
    }

    pub fn on_key(&mut self, vk: u32) {
        if self.menu.is_some() {
            self.menu = None;
            self.hover = None;
            self.pressed = None;
            self.invalidate();
            return;
        }
        if self.modal.is_some() {
            match vk {
                VK_ESCAPE => {
                    self.modal = None;
                    self.invalidate();
                }
                VK_RETURN => self.confirm_close(),
                VK_SPACE => {
                    if let Some(modal) = self.modal.as_mut() {
                        if modal.danger {
                            modal.agree = !modal.agree;
                            self.invalidate();
                        }
                    }
                }
                _ => {}
            }
            return;
        }

        if self.search_focus {
            match vk {
                VK_ESCAPE => {
                    if self.query.is_empty() {
                        self.search_focus = false;
                    } else {
                        self.query.clear();
                        self.scroll_list = 0;
                    }
                    self.invalidate();
                }
                VK_RETURN => {
                    if self.workspace.page != Page::MemoryOverview {
                        self.search_focus = false;
                        self.pick_workspace(1);
                        self.invalidate();
                        return;
                    }
                    let first = self.snap.as_ref().and_then(|snapshot| {
                        filtered(
                            snapshot,
                            self.filter,
                            self.multi,
                            &self.query,
                            self.sort,
                            self.sort_dir,
                        )
                        .first()
                        .map(|group| group.key.clone())
                    });
                    if let Some(key) = first {
                        self.selected = Some(key);
                        self.search_focus = false;
                        self.invalidate();
                    }
                }
                VK_BACK => {}
                _ => {}
            }
            return;
        }

        if self.workspace.page != Page::MemoryOverview && self.workspace_key(vk) {
            return;
        }
        match vk {
            VK_ESCAPE => {
                if self.selected.is_some() {
                    self.selected = None;
                } else if !self.query.is_empty() {
                    self.query.clear();
                    self.scroll_list = 0;
                }
                self.invalidate();
            }
            VK_DELETE => {
                if let Some(key) = self.selected.clone() {
                    self.open_confirm(&key, None);
                }
            }
            VK_UP => self.navigate(-1),
            VK_DOWN => self.navigate(1),
            _ => {}
        }
    }

    pub fn on_char(&mut self, ch: u32) {
        if self.menu.is_some() || self.modal.is_some() {
            return;
        }
        if !self.search_focus {
            // Matched as a character because the key that types "/" differs between layouts.
            let page = self.workspace.page;
            if ch == '/' as u32 && (page.searchable() || page == Page::MemoryOverview) {
                self.search_focus = true;
                self.caret_on = true;
                self.caret_at = Instant::now();
                self.invalidate();
            }
            return;
        }
        match ch {
            8 => {
                self.query.pop();
                self.scroll_list = 0;
                self.invalidate();
            }
            13 => self.on_key(VK_RETURN),
            32..=0x10FFFF => {
                if let Some(value) = char::from_u32(ch) {
                    if self.query.chars().count() < 64 {
                        self.query.push(value);
                        self.scroll_list = 0;
                        self.invalidate();
                    }
                }
            }
            _ => {}
        }
    }

    pub fn on_dpi_changed(&mut self, dpi: u32) {
        let scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };
        if (scale - self.scale).abs() < 0.001 {
            return;
        }
        self.scale = scale;
        self.fonts.destroy();
        self.fonts = Fonts::new(scale);
        self.back.destroy();
        self.invalidate();
    }

    pub fn cursor_for(&self) -> HCURSOR {
        if self.modal.is_some() {
            return if matches!(
                self.hover,
                Some(Hit::ModalCancel | Hit::ModalOk | Hit::ModalCheck)
            ) {
                self.cursor_hand
            } else {
                self.cursor_arrow
            };
        }
        if self.hover.is_some() {
            self.cursor_hand
        } else if self.chart_rect.contains(self.mouse.0, self.mouse.1) {
            self.cursor_cross
        } else {
            self.cursor_arrow
        }
    }

    pub fn min_size(&self) -> (i32, i32) {
        (
            (860.0 * self.scale).round() as i32,
            (560.0 * self.scale).round() as i32,
        )
    }

    fn client_width(&self) -> i32 {
        let mut rect = unsafe { std::mem::zeroed::<RECT>() };
        unsafe { GetClientRect(self.hwnd, &mut rect) };
        rect.right - rect.left
    }

    pub fn invalidate(&self) {
        if !self.hwnd.is_null() {
            unsafe { InvalidateRect(self.hwnd, null(), 0) };
        }
    }

    fn drain(&mut self) {
        let mut dirty = false;
        while let Ok((snapshot, metrics, traffic)) = self.snap_rx.try_recv() {
            self.workspace.record(&snapshot, metrics, traffic);
            self.apply_snapshot(snapshot);
            dirty = true;
        }
        while let Ok(result) = self.close_result_rx.try_recv() {
            self.apply_close_result(result);
            dirty = true;
        }
        if dirty {
            self.invalidate();
        }
    }

    fn apply_snapshot(&mut self, snapshot: Snapshot) {
        let now = Instant::now();
        let point = HistoryPoint {
            at: now,
            time: snapshot.summary.time_text.clone(),
            ram: snapshot.summary.percent,
            used: snapshot.summary.used,
            commit: if snapshot.summary.commit_limit > 0 {
                Some(
                    snapshot.summary.commit_total as f32 / snapshot.summary.commit_limit as f32
                        * 100.0,
                )
            } else {
                None
            },
            commit_bytes: snapshot.summary.commit_total,
        };
        self.history.push(point);
        let expired = self
            .history
            .partition_point(|p| now.duration_since(p.at) > HISTORY);
        self.history.drain(..expired);
        self.last_snap = Some(Instant::now());
        self.offline = false;
        if let Some(key) = &self.selected {
            if !snapshot.groups.iter().any(|group| &group.key == key) {
                self.selected = None;
            }
        }
        if let Some(modal) = &self.modal {
            if !snapshot.groups.iter().any(|group| group.key == modal.key) {
                self.modal = None;
            }
        }
        self.snap = Some(Arc::new(snapshot));
    }

    fn apply_close_result(&mut self, result: CloseResult) {
        self.busy.remove(&result.key);
        if !result.waiting.is_empty() {
            let now = Instant::now();
            self.unanswered
                .extend(result.waiting.iter().map(|&target| (target, now)));
            self.push_toast(
                &crate::i18n::format("{} is still open", &[&result.title]),
                "It may be asking to save, so check its window. Close it again to end it forcibly.",
                true,
            );
        }
        if result.closed > 0 {
            let forced = if result.forced > 0 {
                crate::i18n::format(" ({} forced)", &[&result.forced.to_string()])
            } else {
                String::new()
            };
            let mut text = crate::i18n::format(
                "{} process{} · ~{} freed",
                &[
                    &result.closed.to_string(),
                    &forced,
                    &fmt_bytes(result.freed),
                ],
            );
            if !result.failed.is_empty() {
                text.push_str(&crate::i18n::format(
                    " · {} processes could not be closed",
                    &[&result.failed.len().to_string()],
                ));
            }
            self.push_toast(
                &crate::i18n::format("{} closed", &[&result.title]),
                &text,
                !result.failed.is_empty(),
            );
        } else if result.waiting.is_empty() {
            self.push_toast(
                "Could not close",
                result
                    .error
                    .as_deref()
                    .unwrap_or("Access denied. Try running as administrator."),
                true,
            );
        }
        let _ = self.tick_tx.send(());
    }

    fn push_toast(&mut self, title: &str, text: &str, err: bool) {
        self.toasts.push(Toast {
            title: title.to_string(),
            text: text.to_string(),
            err,
            born: Instant::now(),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    fn open_confirm(&mut self, key: &str, pids: Option<Vec<u32>>) {
        self.menu = None;
        let Some(snapshot) = self.snap.clone() else {
            return;
        };
        let Some(group) = snapshot.groups.iter().find(|group| group.key == key) else {
            return;
        };
        if !group.closable {
            return;
        }
        let targets: Vec<&crate::data::ProcRow> = group
            .procs
            .iter()
            .filter(|proc| {
                !proc.is_self
                    && pids
                        .as_ref()
                        .map(|wanted| wanted.contains(&proc.pid))
                        .unwrap_or(true)
            })
            .collect();
        if targets.is_empty() {
            return;
        }
        let freed = targets.iter().map(|proc| proc.ram).sum();
        self.unanswered
            .retain(|_, since| since.elapsed() < FORCE_WINDOW);
        let asked = targets
            .iter()
            .map(|p| (p.pid, p.created))
            .filter(|target| self.unanswered.contains_key(target))
            .collect();
        self.modal = Some(ModalState {
            key: group.key.clone(),
            title: group.title.clone(),
            targets: targets.iter().map(|p| (p.pid, p.created)).collect(),
            asked,
            single_process: pids.is_some(),
            danger: group.level == Level::System,
            agree: false,
            exe: group.exe.clone(),
            count: targets.len(),
            freed,
            reason: group.reason.clone(),
            self_skipped: group.self_count > 0,
        });
        self.hover = None;
        self.pressed = None;
        self.hover_tip = None;
        self.invalidate();
    }

    fn confirm_close(&mut self) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        if modal.danger && !modal.agree {
            self.modal = Some(modal);
            return;
        }
        self.busy.insert(modal.key.clone());
        let request = CloseRequest {
            key: modal.key.clone(),
            targets: modal.targets,
            asked: modal.asked,
            allow_system: modal.danger,
            title: modal.title.clone(),
        };
        if self.close_tx.send(request).is_err() {
            self.busy.remove(&modal.key);
            self.push_toast("Could not close", "The close service is not responding.", true);
        }
        self.invalidate();
    }

    fn activate(&mut self, hit: Hit) {
        if let Hit::MenuItem(index) = hit {
            let action = self
                .menu
                .as_ref()
                .and_then(|menu| menu.items.get(index))
                .and_then(|item| item.enabled.then(|| item.hit.clone()).flatten());
            let Some(action) = action else {
                return;
            };
            self.menu = None;
            self.hover = None;
            self.pressed = None;
            self.activate(action);
            self.invalidate();
            return;
        }
        if self.modal.is_some() {
            match hit {
                Hit::ModalCancel => self.modal = None,
                Hit::ModalOk => {
                    self.confirm_close();
                    return;
                }
                Hit::ModalCheck => {
                    if let Some(modal) = self.modal.as_mut() {
                        if modal.danger {
                            modal.agree = !modal.agree;
                        }
                    }
                }
                _ => return,
            }
            self.invalidate();
            return;
        }

        match hit {
            Hit::Nav(page) => self.switch_page(page),
            Hit::CollapseNav => {
                self.workspace.collapsed = !self.workspace.collapsed;
                self.workspace.save_settings();
            }
            Hit::Workspace(action) => self.workspace_action(action),
            Hit::Device(key) => self.workspace.device = key,
            Hit::Search => {
                self.search_focus = true;
                self.caret_on = true;
                self.caret_at = Instant::now();
            }
            Hit::Filter(filter) => {
                self.filter = filter;
                self.scroll_list = 0;
                save_filter(self.filter);
            }
            Hit::Multi => {
                self.multi = !self.multi;
                self.scroll_list = 0;
            }
            Hit::Header(key) => {
                if self.sort == key {
                    self.sort_dir = -self.sort_dir;
                } else {
                    self.sort = key;
                    self.sort_dir = if key == SortKey::Title { 1 } else { -1 };
                }
                self.scroll_list = 0;
            }
            Hit::Row(key) => {
                self.selected = if self.selected.as_deref() == Some(key.as_str()) {
                    None
                } else {
                    Some(key)
                };
            }
            Hit::RowClose(key) => self.open_confirm(&key, None),
            Hit::DetailClose => self.selected = None,
            Hit::DetailCloseAll => {
                if let Some(key) = self.selected.clone() {
                    self.open_confirm(&key, None);
                }
            }
            Hit::ProcClose(pid) => {
                if let Some(key) = self.selected.clone() {
                    self.open_confirm(&key, Some(vec![pid]));
                }
            }
            Hit::OverviewPick(key) => self.selected = Some(key),
            Hit::OverviewClose(key) => self.open_confirm(&key, None),
            Hit::ScrollThumb | Hit::MenuItem(_) => {}
            Hit::Copy(text) => pages::clipboard_copy(&text),
            Hit::ShowInspector => self.show_inspector(),
            Hit::SetLang(lang) => {
                crate::i18n::set_lang(lang);
                crate::i18n::save(lang);
            }
            Hit::FileProperties(path) => self.open_target(&path, "properties"),
            Hit::RevealFile(path) => self.reveal_file(&path),
            Hit::PasteSearch => {
                self.search_focus = true;
                self.caret_on = true;
                self.caret_at = Instant::now();
                if let Some(text) = pages::clipboard_text() {
                    for ch in text.chars() {
                        if self.query.chars().count() >= 64 {
                            break;
                        }
                        let clean = if matches!(ch, '\r' | '\n' | '\t') {
                            ' '
                        } else {
                            ch
                        };
                        if clean >= ' ' {
                            self.query.push(clean);
                        }
                    }
                }
                self.scroll_list = 0;
            }
            Hit::ClearSearch => {
                self.query.clear();
                self.scroll_list = 0;
            }
            _ => {}
        }
        self.invalidate();
    }

    pub fn stop_sampling(&mut self) {
        self.sample_wait.store(0, Ordering::Relaxed);
        let _ = self.tick_tx.send(());
        if let Some(thread) = self.sample_thread.take() {
            let _ = thread.join();
        }
        let _ = self.workspace.history.save();
    }

    fn hit_test(&self, x: i32, y: i32) -> Option<Hit> {
        if self.menu.is_some() {
            return self
                .hits
                .iter()
                .rev()
                .find(|(rect, hit)| matches!(hit, Hit::MenuItem(_)) && rect.contains(x, y))
                .map(|(_, hit)| hit.clone());
        }
        for (rect, hit) in self.hits.iter().rev() {
            if rect.contains(x, y) {
                if self.modal.is_some()
                    && !matches!(hit, Hit::ModalCancel | Hit::ModalOk | Hit::ModalCheck)
                {
                    continue;
                }
                return Some(hit.clone());
            }
        }
        None
    }

    fn navigate(&mut self, delta: i32) {
        let Some(snapshot) = self.snap.clone() else {
            return;
        };
        let groups = filtered(
            &snapshot,
            self.filter,
            self.multi,
            &self.query,
            self.sort,
            self.sort_dir,
        );
        if groups.is_empty() {
            return;
        }
        let current = self
            .selected
            .as_deref()
            .and_then(|key| groups.iter().position(|group| group.key == key));
        let next = match current {
            Some(index) => (index as i32 + delta).clamp(0, groups.len() as i32 - 1) as usize,
            None => {
                if delta > 0 {
                    0
                } else {
                    groups.len() - 1
                }
            }
        };
        self.selected = Some(groups[next].key.clone());
        self.ensure_visible(next);
        self.invalidate();
    }

    fn ensure_visible(&mut self, index: usize) {
        if self.list_view_h <= 0 || self.row_h <= 0 {
            return;
        }
        let top = index as i32 * self.row_h;
        let bottom = top + self.row_h;
        if top < self.scroll_list {
            self.scroll_list = top;
        } else if bottom > self.scroll_list + self.list_view_h {
            self.scroll_list = bottom - self.list_view_h;
        }
        self.scroll_list = self.scroll_list.clamp(0, self.list_max_scroll.max(0));
    }

    fn icon(&mut self, exe: &Option<String>) -> Option<HICON> {
        let path = exe.as_deref()?;
        if let Some(cached) = self.icons.get(path) {
            return *cached;
        }
        let icon = extract_icon(path);
        self.icons.insert(path.to_string(), icon);
        icon
    }

    fn draw_app_icon(&mut self, dc: HDC, group: &Group, rect: Rect) {
        if let Some(icon) = self.icon(&group.exe) {
            draw_icon(dc, icon, rect);
            return;
        }
        let system = group.level.is_system();
        let bg = if system {
            theme::RED_SOFT
        } else {
            avatar_color(&group.key)
        };
        let fg = if system { theme::RED } else { theme::WHITE };
        round_rect(dc, rect, (6.0 * self.scale) as i32, Some(bg), None);
        text(
            dc,
            &initial(&group.title),
            rect,
            self.fonts.ui11s,
            fg,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    }

    fn flag_chip(&self, dc: HDC, x: i32, y: i32, label: &str, fg: u32, bg: u32, icon: bool) -> i32 {
        let s = self.scale;
        let px = |value: f32| (value * s).round() as i32;
        let width =
            text_width(dc, label, self.fonts.ui10s) + px(12.0) + if icon { px(10.0) } else { 0 };
        let rect = Rect::new(x, y, x + width, y + px(16.0));
        round_rect(dc, rect, px(3.0), Some(bg), None);
        if icon {
            draw_flag_icon(dc, x + px(5.0), y + px(4.0), fg);
        }
        text(
            dc,
            label,
            Rect::new(x + if icon { px(12.0) } else { px(6.0) }, y, rect.r, rect.b),
            self.fonts.ui10s,
            fg,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        width
    }

    fn draw_spinner(&self, dc: HDC, cx: i32, cy: i32, radius: i32, color: u32) {
        let phase = (self.created_at.elapsed().as_millis() / 90) as usize % 8;
        for i in 0..8 {
            let angle = i as f32 / 8.0 * std::f32::consts::TAU;
            let x = cx + (angle.cos() * radius as f32).round() as i32;
            let y = cy + (angle.sin() * radius as f32).round() as i32;
            let step = (i + 8 - phase) % 8;
            let strength = 0.18 + 0.82 * (1.0 - step as f32 / 8.0);
            let dot = blend(theme::PANEL2, color, strength);
            circle(dc, x, y, (1.6 * self.scale).round() as i32, Some(dot), None);
        }
    }
}

impl Drop for AppState {
    fn drop(&mut self) {
        self.fonts.destroy();
        self.back.destroy();
        for (_, icon) in self.icons.drain() {
            if let Some(icon) = icon {
                unsafe { DestroyIcon(icon) };
            }
        }
    }
}

pub fn filtered<'a>(
    snapshot: &'a Snapshot,
    filter: Filter,
    multi: bool,
    query: &str,
    sort: SortKey,
    dir: i32,
) -> Vec<&'a Group> {
    let query = fold_lower(query.trim());
    let mut list: Vec<&Group> = snapshot
        .groups
        .iter()
        .filter(|group| {
            if filter == Filter::Apps && group.level.is_system() {
                return false;
            }
            if filter == Filter::System && !group.level.is_system() {
                return false;
            }
            if multi && group.count < 2 {
                return false;
            }
            if !query.is_empty() {
                let title = fold_lower(&group.title);
                let name = fold_lower(&group.name);
                if !title.contains(&query) && !name.contains(&query) {
                    return false;
                }
            }
            true
        })
        .collect();

    list.sort_by(|a, b| {
        let ordering = match sort {
            SortKey::Title => fold_lower(&a.title).cmp(&fold_lower(&b.title)),
            SortKey::Count => a.count.cmp(&b.count),
            SortKey::Ram => a.ram.cmp(&b.ram),
            SortKey::Private => a.private.cmp(&b.private),
            SortKey::Cpu => a
                .cpu
                .partial_cmp(&b.cpu)
                .unwrap_or(std::cmp::Ordering::Equal),
        };
        let ordering = if dir < 0 {
            ordering.reverse()
        } else {
            ordering
        };
        ordering.then_with(|| b.ram.cmp(&a.ram))
    });
    list
}

pub fn fold_lower(value: &str) -> String {
    value.to_lowercase()
}

pub fn format_cpu(cpu: f32) -> String {
    if cpu >= 0.1 {
        fmt_pct(cpu)
    } else {
        "0%".to_string()
    }
}

pub fn note_for(group: &Group) -> Option<(&'static str, String, NoteKind)> {
    match group.level {
        Level::Critical => Some((
            "Required by Windows, locked",
            group.reason.clone(),
            NoteKind::Red,
        )),
        Level::System => Some((
            "System process, caution",
            group.reason.clone(),
            NoteKind::Red,
        )),
        Level::Windows => Some((
            "Windows program",
            group.reason.clone(),
            NoteKind::Orange,
        )),
        Level::SelfApp => Some(("RAM Control", group.reason.clone(), NoteKind::Blue)),
        Level::Normal if group.self_count > 0 => Some((
            "This app is in this group",
            "The RAM Control window is in this group and will be skipped when closing.".to_string(),
            NoteKind::Blue,
        )),
        _ => None,
    }
}

pub fn flag_for(group: &Group) -> Option<(&'static str, u32, u32, bool)> {
    match group.level {
        Level::Critical => Some(("CRITICAL", theme::RED, theme::RED_SOFT, true)),
        Level::System => Some(("SYSTEM", theme::RED, theme::RED_SOFT, true)),
        Level::Windows => Some(("WINDOWS", theme::ORANGE, theme::ORANGE_SOFT, false)),
        Level::SelfApp => Some(("THIS APP", theme::BLUE2, theme::BLUE_SOFT, false)),
        Level::Normal if group.self_count > 0 => {
            Some(("INCLUDES THIS APP", theme::BLUE2, theme::BLUE_SOFT, false))
        }
        _ => None,
    }
}

pub fn draw_flag_icon(dc: HDC, x: i32, y: i32, color: u32) {
    line(dc, x, y, x, y + 8, color, 1);
    let points = [
        POINT { x: x + 1, y: y + 1 },
        POINT { x: x + 7, y: y + 3 },
        POINT { x: x + 1, y: y + 5 },
    ];
    fill_polygon(dc, &points, color);
}

pub fn draw_lock(dc: HDC, x: i32, y: i32, color: u32) {
    round_rect(
        dc,
        Rect::new(x + 1, y + 5, x + 10, y + 11),
        2,
        None,
        Some((color, 1)),
    );
    line(dc, x + 3, y + 5, x + 3, y + 3, color, 1);
    line(dc, x + 3, y + 3, x + 8, y + 3, color, 1);
    line(dc, x + 8, y + 3, x + 8, y + 5, color, 1);
}

pub fn draw_x_icon(dc: HDC, rect: Rect, color: u32) {
    let pad = (rect.w() as f32 * 0.3).round() as i32;
    line(
        dc,
        rect.l + pad,
        rect.t + pad,
        rect.r - pad,
        rect.b - pad,
        color,
        2,
    );
    line(
        dc,
        rect.r - pad,
        rect.t + pad,
        rect.l + pad,
        rect.b - pad,
        color,
        2,
    );
}

pub fn draw_check_icon(dc: HDC, rect: Rect, color: u32) {
    let x = rect.l;
    let y = rect.t;
    let w = rect.w();
    line(
        dc,
        x + w / 5,
        y + w / 2,
        x + w * 2 / 5,
        y + w * 4 / 5,
        color,
        2,
    );
    line(
        dc,
        x + w * 2 / 5,
        y + w * 4 / 5,
        x + w * 4 / 5,
        y + w / 4,
        color,
        2,
    );
}

pub fn draw_triangle(dc: HDC, cx: i32, cy: i32, size: i32, up: bool, color: u32) {
    let points = if up {
        [
            POINT {
                x: cx - size,
                y: cy + size / 2,
            },
            POINT {
                x: cx + size,
                y: cy + size / 2,
            },
            POINT {
                x: cx,
                y: cy - size / 2,
            },
        ]
    } else {
        [
            POINT {
                x: cx - size,
                y: cy - size / 2,
            },
            POINT {
                x: cx + size,
                y: cy - size / 2,
            },
            POINT {
                x: cx,
                y: cy + size / 2,
            },
        ]
    };
    fill_polygon(dc, &points, color);
}

fn extract_icon(path: &str) -> Option<HICON> {
    let path_w = data::wide(path);
    let mut icon: HICON = null_mut();
    let mut id = 0u32;
    let got = unsafe { PrivateExtractIconsW(path_w.as_ptr(), 0, 64, 64, &mut icon, &mut id, 1, 0) };
    if got != 0 && got != u32::MAX && !icon.is_null() {
        Some(icon)
    } else {
        None
    }
}
