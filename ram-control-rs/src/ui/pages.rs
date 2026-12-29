use super::*;
use crate::metrics::{DeviceKind, Sample, byte_rate, percent};
use crate::system_pages::{self as system, History, ServiceAction, ServiceList, Startup, User};
use crate::trace::{Interval, Traffic};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::UI::Shell::{IsUserAnAdmin, ShellExecuteW};

const CF_UNICODETEXT: u32 = 13;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalFree(hmem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
}

const SIDEBAR: u32 = crate::draw::rgb(32, 32, 32);
pub(super) const SURFACE: u32 = crate::draw::rgb(25, 25, 25);
pub(super) const BORDER: u32 = crate::draw::rgb(52, 52, 52);
const HIGHLIGHT: u32 = crate::draw::rgb(46, 46, 46);
const PRIMARY: u32 = crate::draw::rgb(243, 243, 243);
const SECONDARY: u32 = crate::draw::rgb(188, 188, 188);
const DISABLED: u32 = crate::draw::rgb(126, 126, 126);
pub const WM_APP_WORKSPACE: u32 = WM_APP + 3;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Page {
    Processes,
    Performance,
    History,
    Startup,
    Users,
    Details,
    Services,
    Settings,
    MemoryOverview,
}

const PAGES: [Page; 8] = [
    Page::Processes,
    Page::Performance,
    Page::History,
    Page::Startup,
    Page::Users,
    Page::Details,
    Page::Services,
    Page::Settings,
];

impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::Processes => "Processes",
            Self::Performance => "Performance",
            Self::History => "App history",
            Self::Startup => "Startup apps",
            Self::Users => "Users",
            Self::Details => "Details",
            Self::Services => "Services",
            Self::Settings => "Settings",
            Self::MemoryOverview => "Memory overview",
        }
    }

    pub(super) fn searchable(self) -> bool {
        !matches!(
            self,
            Self::Performance | Self::Settings | Self::MemoryOverview
        )
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum Item {
    Group(String),
    Process(String, u32, i64),
    User(u32),
    Startup(String),
    Service(String),
    History(String),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum Action {
    Item(Item),
    Expand(Item),
    Sort(usize),
    Close,
    Inspect,
    NewTask,
    Service(ServiceAction),
    ServicesConsole,
    Startup(bool),
    StartupSettings,
    Properties,
    Accounts,
    Disconnect,
    ClearHistory,
    Refresh,
    Elevate,
    Multiple,
    Interval,
    StartPage,
    Topmost,
    Language,
}

pub enum Command {
    NewTask,
    Service(String, ServiceAction),
    Disconnect(u32),
    ClearHistory,
    Elevate,
}

pub(super) struct Workspace {
    pub page: Page,
    pub collapsed: bool,
    pub interval_ms: u64,
    pub sample: Sample,
    pub traffic: Interval,
    pub history: History,
    pub device: String,
    pub plots: HashMap<String, std::collections::VecDeque<super::performance::Point>>,
    pub perf_offset: i32,
    pub memory_hardware: crate::metrics::MemoryHardware,
    pub cpu_name: String,
    selected: Option<Item>,
    expanded: Vec<Item>,
    visible: Vec<Item>,
    sort_column: usize,
    descending: bool,
    startup: Vec<Startup>,
    startup_icons: startup_icons::StartupIcons,
    services: ServiceList,
    users: Vec<User>,
    service_error: Option<u32>,
    last_refresh: Instant,
    bios_ms: Option<u32>,
    window_topmost: bool,
    start_page: Page,
    pending: Option<Command>,
    action_tx: Sender<Result<(), u32>>,
    action_rx: Receiver<Result<(), u32>>,
    action_running: bool,
    inspector: bool,
    elevated: bool,
}

impl Workspace {
    pub fn new() -> Self {
        let config =
            std::fs::read_to_string(system::local_dir().join("settings.txt")).unwrap_or_default();
        let mut lines = config.lines();
        let interval_ms = lines
            .next()
            .and_then(|v| v.parse().ok())
            .filter(|v| matches!(v, 1000 | 2000 | 4000))
            .unwrap_or(1000);
        let start_page = lines
            .next()
            .and_then(|v| v.parse::<usize>().ok())
            .and_then(|i| PAGES.get(i).copied())
            .unwrap_or(Page::Processes);
        let collapsed = lines.next() == Some("1");
        let window_topmost = lines.next() == Some("1");
        let (action_tx, action_rx) = mpsc::channel();
        let (sort_column, descending) = default_sort(start_page);
        Self {
            page: start_page,
            collapsed,
            interval_ms,
            sample: Sample::default(),
            traffic: Interval::default(),
            history: History::load(),
            device: "memory".into(),
            plots: HashMap::new(),
            perf_offset: 0,
            selected: None,
            expanded: Vec::new(),
            visible: Vec::new(),
            memory_hardware: crate::metrics::MemoryHardware::read(),
            cpu_name: system::registry_text(
                windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE,
                r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
                "ProcessorNameString",
            )
            .unwrap_or_default(),
            sort_column,
            descending,
            startup: Vec::new(),
            startup_icons: startup_icons::StartupIcons::default(),
            services: ServiceList::new(),
            users: Vec::new(),
            service_error: None,
            last_refresh: Instant::now(),
            bios_ms: system::bios_ms(),
            window_topmost,
            start_page,
            pending: None,
            action_tx,
            action_rx,
            action_running: false,
            inspector: false,
            elevated: unsafe { IsUserAnAdmin() } != 0,
        }
    }

    pub fn save_settings(&self) {
        let index = PAGES
            .iter()
            .position(|&p| p == self.start_page)
            .unwrap_or(0);
        let _ = system::write_local(
            "settings.txt",
            &format!(
                "{}\n{index}\n{}\n{}\n",
                self.interval_ms, self.collapsed as u8, self.window_topmost as u8
            ),
        );
    }

    pub fn record(&mut self, snapshot: &Snapshot, sample: Sample, traffic: Interval) {
        self.history.record(snapshot, &traffic);
        self.record_plots(snapshot, &sample);
        self.sample = sample;
        self.traffic = traffic;
    }
}

fn default_sort(page: Page) -> (usize, bool) {
    match page {
        Page::Processes => (3, true),
        Page::Details => (4, true),
        _ => (0, false),
    }
}

struct TableRow<'a> {
    id: Item,
    cells: Vec<String>,
    numbers: [f64; 8],
    icon: Option<&'a Group>,
    children: Vec<TableRow<'a>>,
    system: bool,
}

impl<'a> TableRow<'a> {
    fn new(id: Item, cells: Vec<String>) -> Self {
        Self {
            id,
            cells,
            numbers: [0.0; 8],
            icon: None,
            children: Vec::new(),
            system: false,
        }
    }

    fn sort_number(&mut self, i: usize, n: Option<f64>) {
        self.numbers[i] = n.unwrap_or(-1.0);
    }
}

type Column = (&'static str, f32, bool);
const RESOURCES: [Column; 8] = [
    ("Name", 181.0, false),
    ("Status", 52.0, false),
    ("CPU", 64.0, true),
    ("Memory", 65.0, true),
    ("Commit", 78.0, true),
    ("Disk", 66.0, true),
    ("Network", 84.0, true),
    ("GPU", 63.0, true),
];

fn columns(page: Page) -> &'static [Column] {
    match page {
        Page::Processes => &RESOURCES,
        Page::History => &[
            ("Name", 172.0, false),
            ("CPU time", 94.0, true),
            ("Network", 94.0, true),
            ("Notifications", 94.0, true),
        ],
        Page::Startup => &[
            ("Name", 215.0, false),
            ("Publisher", 130.0, false),
            ("Status", 134.0, false),
            ("Startup impact", 115.0, false),
        ],
        Page::Users => &[
            ("User", 205.0, false),
            ("Status", 52.0, false),
            ("CPU", 64.0, true),
            ("Memory", 65.0, true),
            ("Disk", 66.0, true),
            ("Network", 84.0, true),
        ],
        Page::Details => &[
            ("Name", 155.0, false),
            ("PID", 56.0, true),
            ("CPU", 47.0, true),
            ("Memory (active)", 92.0, true),
            ("Commit size", 100.0, true),
            ("Architecture", 58.0, false),
            ("Description", 220.0, false),
        ],
        Page::Services => &[
            ("Name", 158.0, false),
            ("PID", 55.0, true),
            ("Description", 385.0, false),
            ("Status", 95.0, false),
            ("Group", 120.0, false),
        ],
        _ => &[],
    }
}

fn ram(value: u64) -> String {
    let tenths = (value as f64 / data::MB as f64 * 10.0).round() as u64;
    format!("{}.{} MB", fmt_int(tenths / 10), tenths % 10)
}

fn duration(ticks: u64) -> String {
    let sec = ticks / 10_000_000;
    format!("{}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60)
}

fn sum(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    a.into_iter().chain(b).reduce(|a, b| a + b)
}

fn add_traffic(a: Traffic, b: Traffic) -> Traffic {
    Traffic {
        disk: sum(a.disk, b.disk),
        net: sum(a.net, b.net),
        net_bytes: None,
    }
}

impl AppState {
    pub(super) fn px(&self, n: f32) -> i32 {
        (n * self.scale).round() as i32
    }

    fn nav_width(&self, client_width: i32) -> i32 {
        self.px(if self.workspace.collapsed {
            43.0
        } else if client_width >= self.px(1140.0) {
            209.0
        } else {
            185.0
        })
    }

    pub(super) fn paint_workspace(&mut self, dc: HDC, client: Rect) {
        let page = self.workspace.page;
        let rail = self.nav_width(client.w());
        let title_bottom = self.px(36.0);
        let header_bottom = title_bottom + self.px(42.0);
        let show_inspector =
            self.workspace.inspector && page == Page::Processes && self.selected.is_some();
        let body = Rect::new(
            rail,
            header_bottom,
            if show_inspector {
                client.r - self.px(328.0)
            } else {
                client.r
            },
            client.b,
        );
        fill_rect(dc, client, SIDEBAR);
        round_rect(
            dc,
            Rect::new(rail, title_bottom, client.r + 1, client.b + 1),
            self.px(5.0),
            Some(SURFACE),
            None,
        );
        let logo = Rect::new(self.px(13.0), self.px(8.0), self.px(29.0), self.px(24.0));
        draw_icon(
            dc,
            unsafe { GetClassLongPtrW(self.hwnd, GCLP_HICON) as HICON },
            logo,
        );
        self.nav_item(dc, Rect::new(0, title_bottom, rail, header_bottom), None);
        for (i, &tab) in PAGES[..7].iter().enumerate() {
            let top = header_bottom + self.px(i as f32 * 33.0);
            self.nav_item(dc, Rect::new(0, top, rail, top + self.px(33.0)), Some(tab));
        }
        self.nav_item(
            dc,
            Rect::new(0, client.b - self.px(36.0), rail, client.b),
            Some(Page::Settings),
        );
        self.paint_commands(dc, Rect::new(rail, title_bottom, client.r, header_bottom));
        self.label(
            dc,
            page.title(),
            Rect::new(rail + self.px(14.0), title_bottom, client.r, header_bottom),
            self.fonts.ui13s,
            PRIMARY,
            false,
        );
        if page.searchable() {
            self.paint_search_box(dc, client, rail, title_bottom);
        }
        hline(dc, rail, client.r, header_bottom - 1, BORDER, 1);

        match page {
            Page::Performance => self.paint_performance(dc, body),
            Page::Settings => self.paint_settings(dc, body),
            _ => {
                let mut body = body;
                if page == Page::Processes {
                    let strip = Rect::new(body.l, body.t, body.r, body.t + self.px(68.0));
                    self.paint_ram_strip(dc, strip);
                    body.t = strip.b;
                }
                if matches!(page, Page::Processes | Page::Details) {
                    let bar = Rect::new(body.l, body.t, body.r, body.t + self.px(34.0));
                    self.paint_filter_bar(dc, bar);
                    body.t = bar.b;
                }
                self.paint_workspace_table(dc, body)
            }
        }
        if show_inspector {
            let mut layout = self.layout(client);
            layout.detail = Rect::new(client.r - self.px(328.0), header_bottom, client.r, client.b);
            let snap = self.snap.clone();
            self.paint_detail(dc, &layout, snap.as_deref());
            vline(
                dc,
                layout.detail.l,
                layout.detail.t,
                layout.detail.b,
                BORDER,
                1,
            );
        }
    }

    fn paint_search_box(&mut self, dc: HDC, client: Rect, rail: i32, title_bottom: i32) {
        // Keep the box between the page title and the left-most command button.
        let title_w = text_width(dc, self.workspace.page.title(), self.fonts.ui13s);
        let left_min = rail + self.px(14.0) + title_w + self.px(14.0);
        let right_max = (self.command_left - self.px(10.0)).min(client.r - self.px(10.0));
        let width = self.px(410.0).min(right_max - left_min);
        if width < self.px(110.0) {
            return;
        }
        let centered = (client.w() - width) / 2;
        let x = centered.clamp(left_min, (right_max - width).max(left_min));
        let r = Rect::new(x, self.px(4.0), x + width, title_bottom - self.px(5.0));
        round_rect(
            dc,
            r,
            self.px(3.0),
            Some(HIGHLIGHT),
            Some((
                if self.search_focus {
                    theme::BLUE2
                } else {
                    BORDER
                },
                1,
            )),
        );
        let y = (r.t + r.b) / 2;
        let gx = r.l + self.px(15.0);
        circle(
            dc,
            gx,
            y - self.px(1.0),
            self.px(4.0),
            None,
            Some((SECONDARY, 1)),
        );
        line(
            dc,
            gx + self.px(2.0),
            y + self.px(2.0),
            gx + self.px(6.0),
            y + self.px(6.0),
            SECONDARY,
            1,
        );
        let content = Rect::new(r.l + self.px(34.0), r.t, r.r - self.px(10.0), r.b);
        self.label(
            dc,
            if self.query.is_empty() && !self.search_focus {
                "Search by name, publisher or PID"
            } else {
                &self.query
            },
            content,
            self.fonts.ui13,
            if self.query.is_empty() {
                SECONDARY
            } else {
                PRIMARY
            },
            false,
        );
        if self.search_focus && self.caret_on {
            let caret = (content.l + text_width(dc, &self.query, self.fonts.ui13)).min(content.r);
            vline(
                dc,
                caret,
                r.t + self.px(6.0),
                r.b - self.px(6.0),
                PRIMARY,
                1,
            );
        }
        self.hits.push((r, Hit::Search));
    }

    fn nav_item(&mut self, dc: HDC, r: Rect, page: Option<Page>) {
        let hit = page.map_or(Hit::CollapseNav, Hit::Nav);
        let selected = page == Some(self.workspace.page);
        if selected || self.hover.as_ref() == Some(&hit) {
            round_rect(
                dc,
                r.inset(self.px(4.0), self.px(2.0)),
                self.px(4.0),
                Some(HIGHLIGHT),
                None,
            );
        }
        if selected {
            let yc = (r.t + r.b) / 2;
            round_rect(
                dc,
                Rect::new(
                    self.px(3.0),
                    yc - self.px(8.0),
                    self.px(5.0),
                    yc + self.px(8.0),
                ),
                self.px(1.0),
                Some(SECONDARY),
                None,
            );
        }
        nav_icon(
            dc,
            self.px(13.0),
            (r.t + r.b) / 2 - self.px(7.0),
            self.px(14.0),
            page,
        );
        if let Some(page) = page {
            if self.workspace.collapsed {
                self.tip_hits.push((r, page.title().into()));
            } else {
                self.label(
                    dc,
                    page.title(),
                    Rect::new(self.px(39.0), r.t, r.r - 3, r.b),
                    self.fonts.ui13,
                    PRIMARY,
                    false,
                );
            }
        }
        self.hits.push((r, hit));
    }

    fn paint_commands(&mut self, dc: HDC, header: Rect) {
        let selection = self.workspace.selected.clone();
        let selection = selection.as_ref();
        let mut commands: Vec<(&str, Hit, bool, bool)> = vec![(
            "Run new task",
            Hit::Workspace(Action::NewTask),
            true,
            false,
        )];
        match self.workspace.page {
            Page::Processes => {
                commands.extend([
                    (
                        if self.multi { "Grouped ✓" } else { "Grouped" },
                        Hit::Workspace(Action::Multiple),
                        true,
                        self.multi,
                    ),
                    (
                        "Inspect",
                        Hit::Workspace(Action::Inspect),
                        matches!(selection, Some(Item::Group(_) | Item::Process(..))),
                        self.workspace.inspector,
                    ),
                    (
                        "End task",
                        Hit::Workspace(Action::Close),
                        self.can_close_selection(),
                        false,
                    ),
                ]);
            }
            Page::Performance => {
                commands.insert(
                    0,
                    ("Memory overview", Hit::Nav(Page::MemoryOverview), true, false),
                );
            }
            Page::Startup => {
                let row = self.selected_startup();
                commands.extend([
                    (
                        "Enable",
                        Hit::Workspace(Action::Startup(true)),
                        row.is_some_and(|r| r.can_toggle && !r.enabled),
                        false,
                    ),
                    (
                        "Disable",
                        Hit::Workspace(Action::Startup(false)),
                        row.is_some_and(|r| r.can_toggle && r.enabled),
                        false,
                    ),
                    (
                        "Properties",
                        Hit::Workspace(Action::Properties),
                        row.is_some_and(|r| r.file.is_some()),
                        false,
                    ),
                    (
                        "Windows settings",
                        Hit::Workspace(Action::StartupSettings),
                        true,
                        false,
                    ),
                ]);
            }
            Page::Users => commands.extend([
                (
                    "Disconnect",
                    Hit::Workspace(Action::Disconnect),
                    self.workspace
                        .users
                        .iter()
                        .any(|u| u.active && selection == Some(&Item::User(u.id)))
                        && !self.workspace.action_running,
                    false,
                ),
                (
                    "Manage user accounts",
                    Hit::Workspace(Action::Accounts),
                    true,
                    false,
                ),
            ]),
            Page::Details => commands.push((
                "End task",
                Hit::Workspace(Action::Close),
                self.can_close_selection(),
                false,
            )),
            Page::Services => {
                let selected =
                    self.workspace.services.rows.iter().find(
                        |r| matches!(selection, Some(Item::Service(name)) if name == &r.name),
                    );
                let start = !self.workspace.action_running && selected.is_some_and(|s| s.stopped);
                let stop = !self.workspace.action_running
                    && selected.is_some_and(|s| s.can_stop && !s.stopped);
                commands.extend([
                    (
                        "Start",
                        Hit::Workspace(Action::Service(ServiceAction::Start)),
                        start,
                        false,
                    ),
                    (
                        "Stop",
                        Hit::Workspace(Action::Service(ServiceAction::Stop)),
                        stop,
                        false,
                    ),
                    (
                        "Restart",
                        Hit::Workspace(Action::Service(ServiceAction::Restart)),
                        stop,
                        false,
                    ),
                    (
                        "Open services",
                        Hit::Workspace(Action::ServicesConsole),
                        true,
                        false,
                    ),
                ]);
            }
            Page::Settings => {
                self.command_left = header.r - self.px(8.0);
                return;
            }
            _ => {}
        }
        let mut right = header.r - self.px(8.0);
        let min_left = header.l
            + self.px(if self.workspace.page == Page::Startup {
                160.0
            } else {
                110.0
            });
        let mut leftmost = right;
        for (text, hit, enabled, active) in commands.into_iter().rev() {
            let width = text_width(dc, text, self.fonts.ui12) + self.px(18.0);
            let rect = Rect::new(
                right - width,
                header.t + self.px(5.0),
                right,
                header.b - self.px(5.0),
            );
            if rect.l >= min_left {
                self.command_active(dc, rect, text, hit, enabled, active);
                leftmost = rect.l;
            }
            right -= width + self.px(2.0);
        }
        self.command_left = leftmost;
    }

    pub(super) fn paint_overview_back(&mut self, dc: HDC, client: Rect) {
        let button = Rect::new(
            client.r - self.px(122.0),
            self.px(64.0),
            client.r - self.px(8.0),
            self.px(87.0),
        );
        fill_rect(dc, button, theme::PANEL);
        self.command(
            dc,
            button,
            "< Performance",
            Hit::Nav(Page::Performance),
            true,
        );
    }

    fn command(&mut self, dc: HDC, r: Rect, label: &str, hit: Hit, enabled: bool) {
        self.command_active(dc, r, label, hit, enabled, false);
    }

    fn command_active(
        &mut self,
        dc: HDC,
        r: Rect,
        label: &str,
        hit: Hit,
        enabled: bool,
        active: bool,
    ) {
        let hovered = enabled && self.hover.as_ref() == Some(&hit);
        if active {
            round_rect(
                dc,
                r,
                self.px(4.0),
                Some(if hovered {
                    theme::BLUE_DARK
                } else {
                    theme::BLUE_SOFT
                }),
                None,
            );
        } else if hovered {
            round_rect(dc, r, self.px(4.0), Some(HIGHLIGHT), None);
        }
        text(
            dc,
            label,
            r,
            self.fonts.ui12,
            if !enabled {
                DISABLED
            } else if active {
                theme::BLUE2
            } else {
                PRIMARY
            },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        if enabled {
            self.hits.push((r, hit));
        }
    }

    pub(super) fn label(
        &self,
        dc: HDC,
        label: &str,
        rect: Rect,
        font: HFONT,
        color: u32,
        right: bool,
    ) {
        let align = if right { DT_RIGHT } else { DT_LEFT };
        text(
            dc,
            label,
            rect,
            font,
            color,
            align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
    }

    fn paint_filter_bar(&mut self, dc: HDC, bar: Rect) {
        let snap = self.snap.clone();
        let entries = [
            (Filter::All, "All"),
            (Filter::Apps, "Apps"),
            (Filter::System, "System"),
        ];
        let font = self.fonts.ui11;
        let pad = self.px(14.0);
        let mut widths = [0i32; 3];
        for (i, (_, label)) in entries.iter().enumerate() {
            widths[i] = text_width(dc, label, font) + self.px(24.0);
        }
        let total: i32 = widths.iter().sum::<i32>() + self.px(4.0);
        let height = self.px(24.0);
        let y = bar.t + (bar.h() - height) / 2;
        let seg = Rect::new(bar.l + pad, y, bar.l + pad + total, y + height);
        round_rect(
            dc,
            seg,
            self.px(5.0),
            Some(crate::draw::rgb(21, 21, 21)),
            Some((BORDER, 1)),
        );
        let mut x = seg.l + self.px(2.0);
        for (i, (filter, label)) in entries.iter().enumerate() {
            let r = Rect::new(x, seg.t + self.px(2.0), x + widths[i], seg.b - self.px(2.0));
            let active = self.filter == *filter;
            let hovered = self.hover == Some(Hit::Filter(*filter));
            if active {
                round_rect(dc, r, self.px(4.0), Some(HIGHLIGHT), None);
            } else if hovered {
                round_rect(dc, r, self.px(4.0), Some(SIDEBAR), None);
            }
            text(
                dc,
                label,
                r,
                font,
                if active {
                    PRIMARY
                } else if hovered {
                    SECONDARY
                } else {
                    DISABLED
                },
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            self.hits.push((r, Hit::Filter(*filter)));
            x += widths[i];
        }
        if let Some(snapshot) = snap.as_ref() {
            if bar.w() > self.px(520.0) {
                let mut count = 0usize;
                let mut ram = 0u64;
                for group in &snapshot.groups {
                    let system = group.level.is_system();
                    if (self.workspace.page == Page::Processes && self.multi && group.count < 2)
                        || match self.filter {
                            Filter::All => false,
                            Filter::Apps => system,
                            Filter::System => !system,
                        }
                    {
                        continue;
                    }
                    count += 1;
                    ram += group.ram;
                }
                let label =
                    crate::i18n::format("{} apps · {}", &[&count.to_string(), &fmt_bytes(ram)]);
                let count = Rect::new(seg.r + self.px(10.0), bar.t, bar.r - self.px(14.0), bar.b);
                self.label(dc, &label, count, self.fonts.ui11, SECONDARY, true);
                if self.workspace.page == Page::Processes && !self.workspace.elevated {
                    let link = "Network monitoring off · Restart as administrator";
                    let left = seg.r + self.px(14.0);
                    let r = Rect::new(left, seg.t, left + text_width(dc, link, font), seg.b);
                    let free = count.r - text_width(dc, &label, font) - self.px(14.0);
                    if r.r <= free {
                        self.label(dc, link, r, font, theme::BLUE2, false);
                        self.hits.push((r, Hit::Workspace(Action::Elevate)));
                        self.tip_hits.push((
                            r,
                            "Per-process network speed needs Windows tracing permission. Click and approve UAC; the app reopens elevated."
                                .into(),
                        ));
                    }
                }
            }
        }
        hline(dc, bar.l, bar.r, bar.b - 1, BORDER, 1);
    }

    fn paint_workspace_table(&mut self, dc: HDC, mut body: Rect) {
        let snap = self.snap.clone();
        let page = self.workspace.page;
        if page == Page::History {
            let mut info = body;
            info.b = info.t + self.px(27.0);
            info.l += self.px(14.0);
            self.label(
                dc,
                "Resource usage measured over the last 30 days while RAM Control was running.",
                info,
                self.fonts.ui12,
                SECONDARY,
                false,
            );
            let button = Rect::new(
                info.l,
                info.b,
                info.l + self.px(135.0),
                info.b + self.px(24.0),
            );
            self.label(
                dc,
                "Clear usage history",
                button,
                self.fonts.ui12,
                theme::BLUE2,
                false,
            );
            self.hits
                .push((button, Hit::Workspace(Action::ClearHistory)));
            body.t = button.b + self.px(6.0);
        } else if page == Page::Startup {
            if let Some(bios) = self.workspace.bios_ms {
                self.label(
                    dc,
                    &crate::i18n::format(
                        "Last BIOS time: {} s",
                        &[&data::fmt1(bios as f64 / 1000.0)],
                    ),
                    Rect::new(
                        body.l,
                        body.t,
                        body.r - self.px(14.0),
                        body.t + self.px(37.0),
                    ),
                    self.fonts.ui12,
                    SECONDARY,
                    true,
                );
                body.t += self.px(37.0);
            }
        }
        let columns = columns(page);
        let compact = matches!(page, Page::Details | Page::Services);
        let header_h = self.px(if matches!(page, Page::Processes | Page::Users) {
            47.0
        } else if compact {
            22.0
        } else {
            29.0
        });
        let row_h = self.px(if compact { 18.0 } else { 28.0 });
        let requested: f32 = columns.iter().map(|col| col.1).sum();
        let usable = (body.w() - self.px(12.0)).max(1);
        let shrink = (usable as f32 / (requested * self.scale)).min(1.0);
        let mut rects = Vec::new();
        let mut x = body.l;
        let frame_bottom = body.t + header_h;
        for (i, &(name, logical_width, right)) in columns.iter().enumerate() {
            let mut width = (logical_width * self.scale * shrink).round() as i32;
            if page == Page::Services && i == 2 {
                width += (usable - (requested * self.scale).round() as i32).max(0);
            }
            let r = Rect::new(x, body.t, x + width, frame_bottom);
            rects.push(r);
            if i == self.workspace.sort_column {
                fill_rect(dc, r, HIGHLIGHT);
                draw_triangle(
                    dc,
                    r.l + self.px(9.0),
                    r.t + self.px(8.0),
                    self.px(3.0),
                    !self.workspace.descending,
                    SECONDARY,
                );
            }
            if header_h > self.px(40.0) && i > 1 {
                let sample = &self.workspace.sample;
                let commit = || {
                    snap.as_ref().and_then(|s| {
                        (s.summary.commit_limit > 0).then(|| {
                            s.summary.commit_total as f64 / s.summary.commit_limit as f64 * 100.0
                        })
                    })
                };
                let (total, font) = match (page, i) {
                    // The adapters report their total without elevation, unlike single processes.
                    (Page::Processes, 6) | (Page::Users, 5) => {
                        let total = sample
                            .devices
                            .iter()
                            .filter(|d| d.kind == DeviceKind::Network)
                            .fold(None, |total, d| sum(total, sum(d.input, d.output)));
                        (byte_rate(total), self.fonts.ui12s)
                    }
                    _ => {
                        let total = match (page, i) {
                            (_, 2) => sample.cpu,
                            (_, 3) => snap.as_ref().map(|s| s.summary.percent as f64),
                            (Page::Processes, 4) => commit(),
                            (Page::Processes, 5) | (Page::Users, 4) => sample.disk,
                            _ => sample.gpu,
                        };
                        (percent(total), self.fonts.ui16s)
                    }
                };
                let upper = Rect::new(
                    r.l + self.px(8.0),
                    r.t,
                    r.r - self.px(6.0),
                    r.b - self.px(18.0),
                );
                self.label(dc, &total, upper, font, PRIMARY, true);
            }
            let label = Rect::new(
                r.l + self.px(if i == 0 { 14.0 } else { 6.0 }),
                r.b - self.px(19.0),
                r.r - self.px(6.0),
                r.b,
            );
            self.label(dc, name, label, self.fonts.ui11, SECONDARY, right);
            self.hits.push((r, Hit::Workspace(Action::Sort(i))));
            if page == Page::Processes {
                match name {
                    "Memory" => self.tip_hits.push((
                        r,
                        "Memory: private working set currently held in RAM.".into(),
                    )),
                    "Commit" => self.tip_hits.push((
                        r,
                        "Commit: private memory the app reserved, including parts paged out to disk."
                            .into(),
                    )),
                    "Disk" => self.tip_hits.push((
                        r,
                        "Disk: bytes read and written per second since the last sample (I/O counters)."
                            .into(),
                    )),
                    "Network" => self.tip_hits.push((
                        r,
                        "Network: speed of sent and received data. The header shows the total. Per-app speed is measured only when run as administrator."
                            .into(),
                    )),
                    _ => {}
                }
            }
            x += width;
        }
        hline(dc, body.l, body.r, frame_bottom, BORDER, 1);
        let window = Rect::new(body.l, frame_bottom + 1, body.r, body.b);
        let rows = self.workspace_rows(snap.as_deref());
        self.workspace.visible = rows.iter().map(|(row, _)| row.id.clone()).collect();
        let content = rows.len() as i32 * row_h;
        self.row_h = row_h;
        self.list_view_h = window.h();
        self.list_max_scroll = (content - window.h()).max(0);
        self.scroll_list = self.scroll_list.clamp(0, self.list_max_scroll);
        let saved = clip_push(dc, window);
        for (index, (row, child)) in rows
            .iter()
            .enumerate()
            .skip((self.scroll_list / row_h) as usize)
        {
            let top = window.t + index as i32 * row_h - self.scroll_list;
            if top >= window.b {
                break;
            }
            let rr = Rect::new(body.l, top, x, top + row_h);
            let hit = Hit::Workspace(Action::Item(row.id.clone()));
            let is_selected = self.workspace.selected.as_ref() == Some(&row.id);
            let is_hover = self.hover.as_ref() == Some(&hit);
            if row.system {
                let base = if is_selected {
                    blend(HIGHLIGHT, theme::RED, 0.20)
                } else if is_hover {
                    blend(SURFACE, theme::RED, 0.20)
                } else {
                    blend(SURFACE, theme::RED, 0.11)
                };
                fill_rect(dc, rr, base);
            } else if is_selected || is_hover {
                fill_rect(dc, rr, HIGHLIGHT);
            }
            let clickable = Rect::new(rr.l, rr.t.max(window.t), rr.r, rr.b.min(window.b));
            self.hits.push((clickable, hit));
            if let Item::Startup(id) = &row.id
                && self
                    .workspace
                    .startup
                    .iter()
                    .any(|entry| &entry.id == id && !entry.can_toggle)
            {
                self.tip_hits.push((
                    clickable,
                    "Packaged app. Startup state can be changed in Windows Settings.".into(),
                ));
            }
            if !row.children.is_empty() {
                let exp = Rect::new(rr.l, clickable.t, rr.l + self.px(28.0), clickable.b);
                let cx = rr.l + self.px(17.0);
                let cy = (rr.t + rr.b) / 2;
                let d = self.px(3.0);
                if self.workspace.expanded.contains(&row.id) || !self.query.is_empty() {
                    line(dc, cx - d, cy - d / 2, cx, cy + d, PRIMARY, 1);
                    line(dc, cx, cy + d, cx + d, cy - d / 2, PRIMARY, 1);
                } else {
                    line(dc, cx - d / 2, cy - d, cx + d, cy, PRIMARY, 1);
                    line(dc, cx + d, cy, cx - d / 2, cy + d, PRIMARY, 1);
                }
                self.hits
                    .push((exp, Hit::Workspace(Action::Expand(row.id.clone()))));
            }
            for (i, cell) in row.cells.iter().enumerate() {
                let col = rects[i];
                let mut left = col.l + self.px(if i == 0 && !compact { 30.0 } else { 6.0 });
                if i == 0 {
                    if *child {
                        left += self.px(14.0);
                    }
                    if let Some(group) = row.icon {
                        let size = self.px(if compact { 12.0 } else { 15.0 });
                        let y = top + (row_h - size) / 2;
                        self.draw_app_icon(dc, group, Rect::new(left, y, left + size, y + size));
                        left += size + self.px(5.0);
                    } else if page != Page::Users {
                        let size = self.px(if page == Page::Startup {
                            16.0
                        } else if compact {
                            10.0
                        } else {
                            14.0
                        });
                        let y = top + (row_h - size) / 2;
                        let icon_rect = Rect::new(left, y, left + size, y + size);
                        if let Item::Startup(id) = &row.id {
                            if let Some(icon) = self.workspace.startup_icons.get(id) {
                                draw_icon(dc, icon, icon_rect);
                            } else {
                                round_rect(
                                    dc,
                                    icon_rect,
                                    self.px(3.0),
                                    Some(avatar_color(id)),
                                    None,
                                );
                                text(
                                    dc,
                                    &initial(cell),
                                    icon_rect,
                                    self.fonts.ui10s,
                                    theme::WHITE,
                                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                                );
                            }
                        } else if page == Page::Services {
                            nav_icon(dc, left, y, size, Some(Page::Services));
                        } else {
                            round_rect(
                                dc,
                                icon_rect,
                                self.px(2.0),
                                Some(rgb_fallback()),
                                Some((SECONDARY, 1)),
                            );
                        }
                        left += size + self.px(5.0);
                    }
                } else if matches!(page, Page::Processes | Page::Users)
                    && i > 1
                    && row.numbers[i] > 0.0
                {
                    let intensity = match (page, i) {
                        (Page::Processes, 3) | (Page::Users, 3) => row.numbers[i] / 1.5e9,
                        (Page::Processes, 4) => row.numbers[i] / 4.0e9,
                        (Page::Processes, 5 | 6) | (Page::Users, 4 | 5) => row.numbers[i] / 25e6,
                        _ => row.numbers[i] / 100.0,
                    };
                    fill_rect(
                        dc,
                        Rect::new(col.l + 1, rr.t, col.r, rr.b),
                        blend(SURFACE, SIDEBAR, (0.32 + intensity as f32).min(1.0)),
                    );
                }
                let r = Rect::new(left, rr.t, col.r - self.px(6.0), rr.b);
                if r.w() > 0 {
                    self.label(
                        dc,
                        cell,
                        r,
                        self.fonts.ui11,
                        if i == 1 && page == Page::Processes {
                            SECONDARY
                        } else {
                            PRIMARY
                        },
                        columns[i].2,
                    );
                }
            }
        }
        clip_pop(dc, saved);
        for r in rects {
            vline(dc, r.r, body.t, body.b, BORDER, 1);
        }
        if rows.is_empty() {
            let message = if self.workspace.service_error.is_some() && page == Page::Services {
                "Services are unavailable."
            } else if !self.query.is_empty() {
                "No records match the search."
            } else if page == Page::History {
                "No measurements yet. History appears here as apps run."
            } else if snap.is_none() {
                "Collecting data..."
            } else {
                "Nothing to show."
            };
            self.label(
                dc,
                message,
                Rect::new(
                    window.l + self.px(14.0),
                    window.t,
                    window.r,
                    window.t + self.px(43.0),
                ),
                self.fonts.ui12,
                SECONDARY,
                false,
            );
        }
        self.paint_workspace_scroll(dc, window, content);
    }

    fn paint_workspace_scroll(&mut self, dc: HDC, area: Rect, content: i32) {
        self.scroll_max = self.list_max_scroll;
        if self.scroll_max <= 0 {
            return;
        }
        let track = Rect::new(
            area.r - self.px(8.0),
            area.t + self.px(4.0),
            area.r - self.px(4.0),
            area.b - self.px(4.0),
        );
        let height = ((track.h() as f64 * area.h() as f64 / content as f64) as i32)
            .max(self.px(21.0))
            .min(track.h());
        let y = track.t
            + ((track.h() - height) as i64 * self.scroll_list as i64 / self.scroll_max as i64)
                as i32;
        let thumb = Rect::new(track.l, y, track.r, y + height);
        round_rect(dc, thumb, self.px(2.0), Some(DISABLED), None);
        self.scroll_track = track;
        self.scroll_thumb = thumb;
        self.hits.push((
            Rect::new(track.l - self.px(4.0), thumb.t, area.r, thumb.b),
            Hit::ScrollThumb,
        ));
    }

    fn workspace_rows<'a>(&self, snapshot: Option<&'a Snapshot>) -> Vec<(TableRow<'a>, bool)> {
        let page = self.workspace.page;
        let query = fold_lower(self.query.trim());
        let matches = |s: &str| {
            query.is_empty() || fold_lower(s).contains(&query) || s.to_lowercase().contains(&query)
        };
        let mut rows = Vec::new();
        let mut pinned = None;
        match page {
            Page::Processes | Page::Details => {
                if let Some(snapshot) = snapshot {
                    for g in &snapshot.groups {
                        let is_system = g.level.is_system();
                        if (page == Page::Processes && self.multi && g.count < 2)
                            || match self.filter {
                                Filter::All => false,
                                Filter::Apps => is_system,
                                Filter::System => !is_system,
                            }
                        {
                            continue;
                        }
                        let name_match = matches(&g.title)
                            || matches(&g.name)
                            || g.exe.as_deref().is_some_and(matches)
                            || g.publisher.as_deref().is_some_and(matches);
                        let mut children = Vec::new();
                        let mut traffic = Traffic::default();
                        let gpu = |pid| {
                            self.workspace
                                .sample
                                .gpu_processes
                                .as_ref()
                                .map(|p| p.get(&pid).copied().unwrap_or(0.0))
                        };
                        let mut gpu_total = None;
                        for p in &g.procs {
                            let id = Item::Process(g.key.clone(), p.pid, p.created);
                            let mut io = self.workspace.traffic.for_pid(p.pid);
                            if io.disk.is_none() {
                                io.disk = p.disk;
                            }
                            traffic = add_traffic(traffic, io);
                            gpu_total = sum(gpu_total, gpu(p.pid));
                            if !name_match && !matches(&p.pid.to_string()) {
                                continue;
                            }
                            let mut row = if page == Page::Details {
                                let mut row = TableRow::new(
                                    id,
                                    vec![
                                        g.name.clone(),
                                        p.pid.to_string(),
                                        format_cpu(p.cpu),
                                        format!("{} K", fmt_int(p.ram / 1024)),
                                        format!("{} K", fmt_int(p.private / 1024)),
                                        p.arch.into(),
                                        g.title.clone(),
                                    ],
                                );
                                row.numbers[1..5].copy_from_slice(&[
                                    p.pid as f64,
                                    p.cpu as f64,
                                    p.ram as f64,
                                    p.private as f64,
                                ]);
                                row
                            } else {
                                resources(
                                    id,
                                    format!("{} · PID {}", g.name, p.pid),
                                    "",
                                    p.cpu as f64,
                                    p.ram,
                                    Some(p.private),
                                    io,
                                    gpu(p.pid),
                                )
                            };
                            row.icon = Some(g);
                            row.system = is_system;
                            children.push(row);
                        }
                        if page == Page::Details {
                            rows.extend(children);
                        } else if name_match || !children.is_empty() {
                            let title = if g.count > 1 {
                                format!("{} ({})", g.title, g.count)
                            } else {
                                g.title.clone()
                            };
                            let status = match g.level {
                                Level::Critical => "Critical",
                                Level::SelfApp => "Itself",
                                Level::System => "System",
                                _ => "",
                            };
                            let mut row = resources(
                                Item::Group(g.key.clone()),
                                title,
                                status,
                                g.cpu as f64,
                                g.ram,
                                Some(g.private),
                                traffic,
                                gpu_total.map(|p| p.min(100.0)),
                            );
                            row.icon = Some(g);
                            row.system = is_system;
                            if g.count > 1 {
                                row.children = children;
                            }
                            rows.push(row);
                        }
                    }
                }
            }
            Page::History => {
                for (name, usage) in self.workspace.history.totals() {
                    if matches(name) {
                        let mut row = TableRow::new(
                            Item::History(name.into()),
                            vec![
                                name.into(),
                                duration(usage.cpu),
                                usage.net.map_or("n/a".into(), ram),
                                "n/a".into(),
                            ],
                        );
                        row.icon = snapshot.and_then(|s| s.groups.iter().find(|g| g.title == name));
                        row.sort_number(1, Some(usage.cpu as f64));
                        row.sort_number(2, usage.net.map(|n| n as f64));
                        rows.push(row);
                    }
                }
            }
            Page::Startup => {
                for entry in &self.workspace.startup {
                    if matches(&entry.name) || matches(&entry.publisher) || matches(&entry.command)
                    {
                        let row = TableRow::new(
                            Item::Startup(entry.id.clone()),
                            vec![
                                entry.name.clone(),
                                entry.publisher.clone(),
                                if entry.enabled { "Enabled" } else { "Disabled" }.into(),
                                if entry.enabled {
                                    "Not measured"
                                } else {
                                    "None"
                                }
                                .into(),
                            ],
                        );
                        if entry.id == system::RAM_CONTROL_ID {
                            pinned = Some(row);
                        } else {
                            rows.push(row);
                        }
                    }
                }
            }
            Page::Users => {
                for user in &self.workspace.users {
                    let mut children = Vec::new();
                    let (mut cpu, mut memory, mut total) = (0.0, 0, Traffic::default());
                    if let Some(snapshot) = snapshot {
                        for group in &snapshot.groups {
                            for p in group.procs.iter().filter(|p| {
                                p.session == user.id && (p.mine || !group.level.is_system())
                            }) {
                                let mut traffic = self.workspace.traffic.for_pid(p.pid);
                                if traffic.disk.is_none() {
                                    traffic.disk = p.disk;
                                }
                                total = add_traffic(total, traffic);
                                cpu += p.cpu as f64;
                                memory += p.ram;
                                if matches(&user.name)
                                    || matches(&group.title)
                                    || matches(&p.pid.to_string())
                                {
                                    let mut row = resources(
                                        Item::Process(group.key.clone(), p.pid, p.created),
                                        format!("{} · {}", group.title, p.pid),
                                        "",
                                        p.cpu as f64,
                                        p.ram,
                                        None,
                                        traffic,
                                        None,
                                    );
                                    row.icon = Some(group);
                                    children.push(row);
                                }
                            }
                        }
                    }
                    if matches(&user.name) || !children.is_empty() {
                        let mut row = resources(
                            Item::User(user.id),
                            user.name.clone(),
                            user.state,
                            cpu,
                            memory,
                            None,
                            total,
                            None,
                        );
                        row.children = children;
                        rows.push(row);
                    }
                }
            }
            Page::Services => {
                for s in &self.workspace.services.rows {
                    if matches(&s.name) || matches(&s.description) || matches(&s.pid.to_string()) {
                        let mut row = TableRow::new(
                            Item::Service(s.name.clone()),
                            vec![
                                s.name.clone(),
                                if s.pid == 0 {
                                    String::new()
                                } else {
                                    s.pid.to_string()
                                },
                                s.description.clone(),
                                s.status.into(),
                                s.group.clone(),
                            ],
                        );
                        row.sort_number(1, Some(s.pid as f64));
                        rows.push(row);
                    }
                }
            }
            _ => {}
        }
        let i = self.workspace.sort_column;
        let numeric = columns(page).get(i).is_some_and(|column| column.2);
        rows.sort_by(|a, b| {
            let order = if numeric {
                a.numbers[i].total_cmp(&b.numbers[i])
            } else {
                a.cells[i].to_lowercase().cmp(&b.cells[i].to_lowercase())
            };
            (if self.workspace.descending {
                order.reverse()
            } else {
                order
            })
            .then_with(|| a.cells[0].cmp(&b.cells[0]))
        });
        let mut flat = Vec::new();
        for mut row in pinned.into_iter().chain(rows) {
            let children = if self.workspace.expanded.contains(&row.id) || !query.is_empty() {
                // Retain a lightweight marker for the expanded parent's chevron.
                let mut children = std::mem::take(&mut row.children);
                for child in &mut children {
                    child.children.clear();
                }
                if let Some(child) = children.first() {
                    row.children
                        .push(TableRow::new(child.id.clone(), Vec::new()));
                }
                children
            } else {
                Vec::new()
            };
            flat.push((row, false));
            flat.extend(children.into_iter().map(|child| (child, true)));
        }
        flat
    }

    pub(super) fn switch_page(&mut self, page: Page) {
        self.workspace.page = page;
        self.workspace.inspector = false;
        self.workspace.selected = None;
        self.workspace.expanded.clear();
        (self.workspace.sort_column, self.workspace.descending) = default_sort(page);
        self.selected = None;
        self.menu = None;
        self.search_focus = false;
        self.query.clear();
        self.scroll_list = 0;
        self.scroll_detail = 0;
        self.hover_tip = None;
        self.list_max_scroll = 0;
        self.refresh_workspace();
    }

    fn refresh_workspace(&mut self) {
        match self.workspace.page {
            Page::Startup => {
                self.workspace.startup = system::startup();
                self.workspace.startup_icons.load(&self.workspace.startup);
            }
            Page::Users => self.workspace.users = system::users(),
            Page::Services => {
                self.workspace.service_error = self.workspace.services.refresh().err()
            }
            _ => {}
        }
        self.workspace.last_refresh = Instant::now();
    }

    pub(super) fn poll_workspace(&mut self) {
        if self.workspace.startup_icons.poll() && self.workspace.page == Page::Startup {
            self.invalidate();
        }
        if matches!(self.workspace.page, Page::Users | Page::Services)
            && self.workspace.last_refresh.elapsed() >= Duration::from_secs(4)
        {
            self.refresh_workspace();
            self.invalidate();
        }
        if let Ok(result) = self.workspace.action_rx.try_recv() {
            self.workspace.action_running = false;
            self.refresh_workspace();
            self.show_action_result(result);
        }
    }

    fn show_action_result(&mut self, result: Result<(), u32>) {
        match result {
            Ok(()) => self.push_toast("Done", "", false),
            Err(error) => {
                let message = std::io::Error::from_raw_os_error(error as i32).to_string();
                self.push_toast("Failed", &message, true);
            }
        }
        self.invalidate();
    }

    fn selected_startup(&self) -> Option<&Startup> {
        let Some(Item::Startup(id)) = &self.workspace.selected else {
            return None;
        };
        self.workspace.startup.iter().find(|row| row.id == *id)
    }

    fn close_target(&self) -> Option<(String, Option<Vec<u32>>)> {
        match self.workspace.selected.as_ref()? {
            Item::Group(key) => Some((key.clone(), None)),
            Item::Process(key, pid, created) => {
                let current = self.snap.as_ref()?.groups.iter().find(|g| g.key == *key)?;
                current
                    .procs
                    .iter()
                    .any(|p| p.pid == *pid && p.created == *created && !p.is_self)
                    .then(|| (key.clone(), Some(vec![*pid])))
            }
            _ => None,
        }
    }

    fn can_close_selection(&self) -> bool {
        let Some((key, _)) = self.close_target() else {
            return false;
        };
        !self.busy.contains(&key)
            && self
                .snap
                .as_ref()
                .is_some_and(|s| s.groups.iter().any(|g| g.key == key && g.closable))
    }

    pub(super) fn workspace_action(&mut self, action: Action) {
        match action {
            Action::Item(item) => {
                self.selected = match &item {
                    Item::Group(key) | Item::Process(key, ..) => Some(key.clone()),
                    _ => None,
                };
                self.workspace.selected = Some(item);
            }
            Action::Expand(item) => {
                if let Some(i) = self.workspace.expanded.iter().position(|v| *v == item) {
                    self.workspace.expanded.remove(i);
                } else {
                    self.workspace.expanded.push(item);
                }
            }
            Action::Sort(i) => {
                if i >= columns(self.workspace.page).len() {
                    return;
                }
                if i == self.workspace.sort_column {
                    self.workspace.descending = !self.workspace.descending;
                } else {
                    self.workspace.sort_column = i;
                    self.workspace.descending = columns(self.workspace.page)[i].2;
                }
                self.scroll_list = 0;
            }
            Action::Close => {
                if self.can_close_selection() {
                    if let Some((k, p)) = self.close_target() {
                        self.open_confirm(&k, p);
                    }
                }
            }
            Action::Inspect => {
                self.workspace.inspector = !self.workspace.inspector;
                if self.workspace.inspector && self.selected.is_none() {
                    if let Some(Item::Group(key) | Item::Process(key, ..)) =
                        &self.workspace.selected
                    {
                        self.selected = Some(key.clone());
                    }
                }
            }
            Action::NewTask => self.defer(Command::NewTask),
            Action::ClearHistory => self.defer(Command::ClearHistory),
            Action::Elevate => self.defer(Command::Elevate),
            Action::Service(action) => {
                if let Some(Item::Service(name)) = &self.workspace.selected {
                    self.defer(Command::Service(name.clone(), action));
                }
            }
            Action::Disconnect => {
                if let Some(Item::User(id)) = self.workspace.selected {
                    self.defer(Command::Disconnect(id));
                }
            }
            Action::ServicesConsole => self.open_target("services.msc", "open"),
            Action::Accounts => self.open_target("ms-settings:otherusers", "open"),
            Action::StartupSettings => self.open_target("ms-settings:startupapps", "open"),
            Action::Properties => {
                if let Some(path) = self.selected_startup().and_then(|s| s.file.clone()) {
                    self.open_target(&path, "properties");
                }
            }
            Action::Startup(enabled) => {
                if let Some(row) = self.selected_startup() {
                    let result = system::set_startup(row, enabled);
                    self.refresh_workspace();
                    self.show_action_result(result);
                }
            }
            Action::Refresh => {
                self.refresh_workspace();
            }
            Action::Multiple => {
                self.multi = !self.multi;
                self.scroll_list = 0;
            }
            Action::Interval => {
                self.workspace.interval_ms = match self.workspace.interval_ms {
                    1000 => 2000,
                    2000 => 4000,
                    _ => 1000,
                };
                self.sample_wait
                    .store(self.workspace.interval_ms, Ordering::Relaxed);
                let _ = self.tick_tx.send(());
                self.workspace.save_settings();
            }
            Action::StartPage => {
                let i = PAGES
                    .iter()
                    .position(|&p| p == self.workspace.start_page)
                    .unwrap_or(0);
                self.workspace.start_page = PAGES[(i + 1) % (PAGES.len() - 1)];
                self.workspace.save_settings();
            }
            Action::Topmost => {
                self.workspace.window_topmost = !self.workspace.window_topmost;
                self.apply_topmost();
                self.workspace.save_settings();
            }
            Action::Language => {
                let current = crate::i18n::lang();
                let items: Vec<ContextItem> = crate::i18n::ALL
                    .iter()
                    .map(|&lang| {
                        let label = if lang == current {
                            format!("✓ {}", lang.label())
                        } else {
                            format!("   {}", lang.label())
                        };
                        ContextItem::new(label, Hit::SetLang(lang), true)
                    })
                    .collect();
                self.menu = Some(ContextMenu {
                    x: self.mouse.0,
                    y: self.mouse.1,
                    items,
                });
                self.hover = None;
                self.pressed = None;
            }
        }
    }

    pub(super) fn show_inspector(&mut self) {
        if self.workspace.page != Page::Processes {
            return;
        }
        if let Some(Item::Group(key) | Item::Process(key, ..)) = &self.workspace.selected {
            self.selected = Some(key.clone());
        }
        self.workspace.inspector = true;
    }

    pub(super) fn open_context_menu(&mut self, x: i32, y: i32) {
        let hit = self
            .hits
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains(x, y))
            .map(|(_, hit)| hit.clone());
        let items = match hit {
            Some(Hit::Search) => {
                self.search_focus = true;
                self.caret_on = true;
                self.caret_at = Instant::now();
                vec![
                    ContextItem::new("Paste", Hit::PasteSearch, true),
                    ContextItem::new("Clear", Hit::ClearSearch, !self.query.is_empty()),
                ]
            }
            Some(Hit::Workspace(Action::Item(item)))
            | Some(Hit::Workspace(Action::Expand(item)))
                if self.workspace.page != Page::MemoryOverview =>
            {
                self.workspace_action(Action::Item(item.clone()));
                self.items_for(&item)
            }
            Some(Hit::Row(key)) => {
                self.selected = Some(key.clone());
                self.group_menu(&key)
            }
            Some(Hit::RowClose(key))
            | Some(Hit::OverviewPick(key))
            | Some(Hit::OverviewClose(key)) => {
                self.selected = Some(key.clone());
                self.group_menu(&key)
            }
            Some(Hit::ProcClose(_)) | Some(Hit::DetailCloseAll) | Some(Hit::DetailClose)
                if self.workspace.page == Page::MemoryOverview =>
            {
                match self.selected.clone() {
                    Some(key) => self.group_menu(&key),
                    None => return,
                }
            }
            _ => self.blank_menu(),
        };
        if items.is_empty() {
            return;
        }
        self.menu = Some(ContextMenu { x, y, items });
        self.hover = None;
        self.pressed = None;
        self.invalidate();
    }

    fn blank_menu(&self) -> Vec<ContextItem> {
        let new_task = || {
            ContextItem::new(
                "Run new task",
                Hit::Workspace(Action::NewTask),
                true,
            )
        };
        let refresh = || ContextItem::new("Refresh", Hit::Workspace(Action::Refresh), true);
        match self.workspace.page {
            Page::MemoryOverview | Page::Performance => Vec::new(),
            Page::Settings => vec![new_task()],
            Page::Processes | Page::Details => vec![new_task(), refresh()],
            Page::History => vec![
                refresh(),
                ContextItem::separator(),
                ContextItem::new(
                    "Clear usage history",
                    Hit::Workspace(Action::ClearHistory),
                    true,
                ),
            ],
            Page::Startup => vec![
                refresh(),
                ContextItem::new(
                    "Windows settings",
                    Hit::Workspace(Action::StartupSettings),
                    true,
                ),
            ],
            Page::Users => vec![
                refresh(),
                ContextItem::new(
                    "Manage user accounts",
                    Hit::Workspace(Action::Accounts),
                    true,
                ),
            ],
            Page::Services => vec![
                refresh(),
                ContextItem::new(
                    "Open services",
                    Hit::Workspace(Action::ServicesConsole),
                    true,
                ),
            ],
        }
    }

    fn items_for(&self, item: &Item) -> Vec<ContextItem> {
        match item {
            Item::Group(key) => self.process_menu(key, None),
            Item::Process(key, pid, _) => self.process_menu(key, Some(*pid)),
            Item::Service(name) => self.service_menu(name),
            Item::Startup(id) => self.startup_menu(id),
            Item::User(id) => self.user_menu(*id),
            Item::History(name) => vec![
                ContextItem::new("Copy", Hit::Copy(name.clone()), true),
                ContextItem::separator(),
                ContextItem::new(
                    "Clear usage history",
                    Hit::Workspace(Action::ClearHistory),
                    true,
                ),
                ContextItem::new("Refresh", Hit::Workspace(Action::Refresh), true),
            ],
        }
    }

    fn process_menu(&self, key: &str, pid: Option<u32>) -> Vec<ContextItem> {
        let snapshot = self.snap.clone();
        let group = snapshot
            .as_ref()
            .and_then(|s| s.groups.iter().find(|g| g.key == key));
        let page = self.workspace.page;
        let busy = self.busy.contains(key);
        let closable = group.is_some_and(|g| g.closable);
        let level = group.map(|g| g.level);
        let exe = group.and_then(|g| g.exe.clone());
        let title = group
            .map(|g| g.title.clone())
            .unwrap_or_else(|| key.to_string());
        let mut items = Vec::new();
        let close_enabled = self.can_close_selection() && !busy;
        let label = if closable {
            "End task"
        } else {
            "End task (locked)"
        };
        let mut close = ContextItem::new(label, Hit::Workspace(Action::Close), close_enabled);
        if matches!(level, Some(Level::Critical | Level::System)) {
            close.danger = true;
        }
        items.push(close);
        if page == Page::Processes {
            items.push(ContextItem::new("Inspect", Hit::ShowInspector, true));
        }
        items.push(ContextItem::separator());
        let copy_text = match (pid, &exe) {
            (Some(pid), Some(path)) => format!("{title} · PID {pid} · {path}"),
            (Some(pid), None) => format!("{title} · PID {pid}"),
            (None, Some(path)) => path.clone(),
            (None, None) => title.clone(),
        };
        items.push(ContextItem::new("Copy", Hit::Copy(copy_text), true));
        if let Some(path) = exe {
            items.push(ContextItem::new(
                "Properties",
                Hit::FileProperties(path.clone()),
                true,
            ));
            items.push(ContextItem::new(
                "Open file location",
                Hit::RevealFile(path),
                true,
            ));
        }
        items
    }

    fn group_menu(&self, key: &str) -> Vec<ContextItem> {
        let snapshot = self.snap.clone();
        let Some(group) = snapshot
            .as_ref()
            .and_then(|s| s.groups.iter().find(|g| g.key == key))
        else {
            return Vec::new();
        };
        let busy = self.busy.contains(key);
        let mut items = Vec::new();
        let label = if group.closable {
            "Close"
        } else {
            "Close (locked)"
        };
        let mut close = ContextItem::new(
            label,
            Hit::RowClose(key.to_string()),
            group.closable && !busy,
        );
        if group.level.is_system() {
            close.danger = true;
        }
        items.push(close);
        items.push(ContextItem::separator());
        let copy_text = group.exe.clone().unwrap_or_else(|| group.title.clone());
        items.push(ContextItem::new("Copy", Hit::Copy(copy_text), true));
        if let Some(path) = &group.exe {
            items.push(ContextItem::new(
                "Properties",
                Hit::FileProperties(path.clone()),
                true,
            ));
            items.push(ContextItem::new(
                "Open file location",
                Hit::RevealFile(path.clone()),
                true,
            ));
        }
        items
    }

    fn service_menu(&self, name: &str) -> Vec<ContextItem> {
        let Some(row) = self.workspace.services.rows.iter().find(|r| r.name == name) else {
            return Vec::new();
        };
        let idle = !self.workspace.action_running;
        let stop = idle && row.can_stop && !row.stopped;
        vec![
            ContextItem::new(
                "Start",
                Hit::Workspace(Action::Service(ServiceAction::Start)),
                idle && row.stopped,
            ),
            ContextItem::new(
                "Stop",
                Hit::Workspace(Action::Service(ServiceAction::Stop)),
                stop,
            ),
            ContextItem::new(
                "Restart",
                Hit::Workspace(Action::Service(ServiceAction::Restart)),
                stop,
            ),
            ContextItem::separator(),
            ContextItem::new(
                "Open services",
                Hit::Workspace(Action::ServicesConsole),
                true,
            ),
            ContextItem::new(
                "Copy",
                Hit::Copy(format!(
                    "{} · {} · {}",
                    row.name, row.description, row.status
                )),
                true,
            ),
        ]
    }

    fn startup_menu(&self, id: &str) -> Vec<ContextItem> {
        let Some(row) = self.workspace.startup.iter().find(|r| r.id == id) else {
            return Vec::new();
        };
        let copy = if row.command.is_empty() {
            row.name.clone()
        } else {
            row.command.clone()
        };
        vec![
            ContextItem::new(
                "Enable",
                Hit::Workspace(Action::Startup(true)),
                row.can_toggle && !row.enabled,
            ),
            ContextItem::new(
                "Disable",
                Hit::Workspace(Action::Startup(false)),
                row.can_toggle && row.enabled,
            ),
            ContextItem::separator(),
            ContextItem::new(
                "Properties",
                Hit::Workspace(Action::Properties),
                row.file.is_some(),
            ),
            ContextItem::new(
                "Windows settings",
                Hit::Workspace(Action::StartupSettings),
                true,
            ),
            ContextItem::new("Copy", Hit::Copy(copy), true),
        ]
    }

    fn user_menu(&self, id: u32) -> Vec<ContextItem> {
        let Some(user) = self.workspace.users.iter().find(|u| u.id == id) else {
            return Vec::new();
        };
        vec![
            ContextItem::new(
                "Disconnect",
                Hit::Workspace(Action::Disconnect),
                user.active && !self.workspace.action_running,
            ),
            ContextItem::new(
                "Manage user accounts",
                Hit::Workspace(Action::Accounts),
                true,
            ),
            ContextItem::separator(),
            ContextItem::new(
                "Copy",
                Hit::Copy(format!("{} · {}", user.name, user.state)),
                true,
            ),
        ]
    }

    pub(super) fn open_target(&mut self, target: &str, verb: &str) {
        self.open_with(target, verb, null());
    }

    pub(super) fn reveal_file(&mut self, path: &str) {
        let args = data::wide(&format!("/select,\"{path}\""));
        let result = unsafe {
            ShellExecuteW(
                self.hwnd,
                data::wide("open").as_ptr(),
                data::wide("explorer.exe").as_ptr(),
                args.as_ptr(),
                null(),
                SW_SHOWNORMAL,
            )
        } as usize;
        if result <= 32 {
            self.show_action_result(Err(result as u32));
        }
    }

    fn open_with(&mut self, target: &str, verb: &str, params: *const u16) {
        let result = unsafe {
            ShellExecuteW(
                self.hwnd,
                data::wide(verb).as_ptr(),
                data::wide(target).as_ptr(),
                params,
                null(),
                SW_SHOWNORMAL,
            )
        } as usize;
        if result <= 32 {
            self.show_action_result(Err(result as u32));
        }
    }

    fn defer(&mut self, command: Command) {
        self.workspace.pending = Some(command);
        unsafe { PostMessageW(self.hwnd, WM_APP_WORKSPACE, 0, 0) };
    }

    pub fn take_command(&mut self) -> Option<Command> {
        self.workspace.pending.take()
    }

    pub fn finish_command(&mut self, command: Command) {
        if matches!(command, Command::ClearHistory) {
            let result = self
                .workspace
                .history
                .clear()
                .map_err(|error| error.raw_os_error().unwrap_or(1) as u32);
            self.show_action_result(result);
            return;
        }
        let tx = self.workspace.action_tx.clone();
        self.workspace.action_running = true;
        self.invalidate();
        thread::spawn(move || {
            let result = match command {
                Command::Service(name, action) => system::service_action(&name, action),
                Command::Disconnect(id) => system::disconnect(id),
                _ => return,
            };
            let _ = tx.send(result);
        });
    }

    pub fn apply_topmost(&self) {
        unsafe {
            SetWindowPos(
                self.hwnd,
                if self.workspace.window_topmost {
                    HWND_TOPMOST
                } else {
                    HWND_NOTOPMOST
                },
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub(super) fn wheel_workspace(&mut self, amount: i32, x: i32, _: i32) {
        if self.workspace.page == Page::Performance {
            if x < self.px(if self.workspace.collapsed {
                230.0
            } else {
                396.0
            }) {
                self.workspace.perf_offset = (self.workspace.perf_offset + amount).max(0);
            }
        } else if self.workspace.inspector
            && self.selected.is_some()
            && x >= self.client_width() - self.px(328.0)
        {
            self.scroll_detail =
                (self.scroll_detail + amount).clamp(0, self.detail_max_scroll.max(0));
        } else {
            self.scroll_list = (self.scroll_list + amount).clamp(0, self.list_max_scroll);
        }
    }

    pub(super) fn pick_workspace(&mut self, direction: i32) {
        let len = self.workspace.visible.len() as i32;
        if len <= 0 {
            return;
        }
        let current = self
            .workspace
            .selected
            .as_ref()
            .and_then(|selected| self.workspace.visible.iter().position(|id| id == selected));
        let index = current.map_or(if direction > 0 { 0 } else { len - 1 }, |i| {
            (i as i32 + direction).clamp(0, len - 1)
        });
        self.workspace_action(Action::Item(self.workspace.visible[index as usize].clone()));
        self.ensure_visible(index as usize);
    }

    pub(super) fn workspace_key(&mut self, key: u32) -> bool {
        match key {
            VK_UP => self.pick_workspace(-1),
            VK_DOWN => self.pick_workspace(1),
            VK_DELETE => self.workspace_action(Action::Close),
            VK_RETURN => {
                if let Some(item) = self.workspace.selected.clone() {
                    self.workspace_action(Action::Expand(item));
                }
            }
            VK_ESCAPE if self.workspace.inspector => self.workspace.inspector = false,
            VK_ESCAPE if self.workspace.selected.is_some() => {
                self.workspace.selected = None;
                self.selected = None;
            }
            _ => return false,
        }
        self.invalidate();
        true
    }

    fn paint_settings(&mut self, dc: HDC, area: Rect) {
        let options = [
            (
                "Default start page",
                self.workspace.start_page.title().to_string(),
                Action::StartPage,
            ),
            (
                "Live update rate",
                crate::i18n::format(
                    "{} s",
                    &[&(self.workspace.interval_ms / 1000).to_string()],
                ),
                Action::Interval,
            ),
            (
                "Always on top",
                if self.workspace.window_topmost {
                    "On"
                } else {
                    "Off"
                }
                .into(),
                Action::Topmost,
            ),
            (
                "Language",
                crate::i18n::lang().label().to_string(),
                Action::Language,
            ),
        ];
        let mut y = area.t + self.px(28.0);
        let x = area.l + self.px(24.0);
        self.label(
            dc,
            "General",
            Rect::new(x, y, area.r, y + self.px(28.0)),
            self.fonts.ui16s,
            PRIMARY,
            false,
        );
        y += self.px(39.0);
        for (name, value, action) in options {
            let r = Rect::new(
                x,
                y,
                (x + self.px(525.0)).min(area.r - self.px(20.0)),
                y + self.px(49.0),
            );
            hline(dc, r.l, r.r, r.b, BORDER, 1);
            self.label(dc, name, r, self.fonts.ui13, PRIMARY, false);
            let control = Rect::new(
                r.r - self.px(160.0),
                r.t + self.px(9.0),
                r.r,
                r.b - self.px(9.0),
            );
            round_rect(dc, control, self.px(4.0), Some(SIDEBAR), Some((BORDER, 1)));
            self.command(dc, control, &value, Hit::Workspace(action), true);
            y = r.b + self.px(7.0);
        }
        let notice = "Windows gives per-app network speed to administrators only. Without elevation the total speed is shown.";
        self.label(
            dc,
            notice,
            Rect::new(
                x,
                y + self.px(11.0),
                area.r - self.px(14.0),
                y + self.px(49.0),
            ),
            self.fonts.ui11,
            SECONDARY,
            false,
        );
    }
}

fn resources<'a>(
    id: Item,
    name: String,
    status: &str,
    cpu: f64,
    memory: u64,
    private: Option<u64>,
    io: Traffic,
    gpu: Option<f64>,
) -> TableRow<'a> {
    let pct = |n: f64| {
        if n < 0.05 {
            "0%".into()
        } else {
            format!("{}%", data::fmt1(n))
        }
    };
    let mut cells = vec![name, status.into(), pct(cpu), ram(memory)];
    let mut numbers = [0.0; 8];
    numbers[2] = cpu;
    numbers[3] = memory as f64;
    if let Some(commit) = private {
        // Processes layout: Name, Status, CPU, Memory, Commit, Disk, Network, GPU
        cells.push(ram(commit));
        cells.push(byte_rate(io.disk));
        cells.push(byte_rate(io.net));
        cells.push(gpu.map_or("n/a".into(), pct));
        numbers[4] = commit as f64;
        numbers[5] = io.disk.unwrap_or(-1.0);
        numbers[6] = io.net.unwrap_or(-1.0);
        numbers[7] = gpu.unwrap_or(-1.0);
    } else {
        // Users layout: User, Status, CPU, Memory, Disk, Network
        cells.push(byte_rate(io.disk));
        cells.push(byte_rate(io.net));
        numbers[4] = io.disk.unwrap_or(-1.0);
        numbers[5] = io.net.unwrap_or(-1.0);
    }
    let mut row = TableRow::new(id, cells);
    row.numbers = numbers;
    row
}

fn rgb_fallback() -> u32 {
    crate::draw::rgb(47, 86, 132)
}

fn nav_icon(dc: HDC, x: i32, y: i32, size: i32, page: Option<Page>) {
    let u = |n: i32| (n * size + 8) / 16;
    let segment = |a, b, c, d| line(dc, x + u(a), y + u(b), x + u(c), y + u(d), PRIMARY, 1);
    let rect = |a, b, c, d| Rect::new(x + u(a), y + u(b), x + u(c), y + u(d));
    let outline = |a, b, c, d| round_rect(dc, rect(a, b, c, d), u(2), None, Some((PRIMARY, 1)));
    match page {
        None => {
            for n in [4, 8, 12] {
                segment(1, n, 15, n);
            }
        }
        Some(Page::Processes) => {
            outline(1, 2, 15, 14);
            segment(7, 2, 7, 13);
            segment(7, 7, 14, 7);
        }
        Some(Page::Performance) => {
            outline(1, 1, 16, 16);
            segment(2, 9, 5, 9);
            segment(5, 9, 7, 5);
            segment(7, 5, 10, 12);
            segment(10, 12, 12, 8);
            segment(12, 8, 15, 8);
        }
        Some(Page::History) => {
            circle(dc, x + u(8), y + u(8), u(7), None, Some((PRIMARY, 1)));
            segment(8, 3, 8, 8);
            segment(8, 8, 11, 10);
        }
        Some(Page::Startup) => {
            segment(1, 10, 3, 5);
            segment(3, 5, 8, 2);
            segment(8, 2, 13, 5);
            segment(13, 5, 15, 10);
            segment(8, 10, 12, 5);
            circle(dc, x + u(7), y + u(11), u(2), None, Some((PRIMARY, 1)));
        }
        Some(Page::Users) => {
            circle(dc, x + u(5), y + u(5), u(3), None, Some((PRIMARY, 1)));
            circle(dc, x + u(12), y + u(6), u(2), None, Some((PRIMARY, 1)));
            outline(1, 10, 10, 16);
            outline(10, 10, 16, 15);
        }
        Some(Page::Details) => {
            for n in [4, 8, 12] {
                segment(1, n, 3, n);
                segment(5, n, 15, n);
            }
        }
        _ => {
            circle(dc, x + u(8), y + u(8), u(6), None, Some((PRIMARY, 1)));
            circle(dc, x + u(8), y + u(8), u(2), None, Some((PRIMARY, 1)));
            for (a, b, c, d) in [(8, 0, 8, 3), (0, 8, 3, 8), (13, 8, 16, 8), (8, 13, 8, 16)] {
                segment(a, b, c, d);
            }
        }
    }
}

pub(super) fn clipboard_copy(text: &str) {
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return;
        }
        let _ = EmptyClipboard();
        let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let handle = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2);
        if !handle.is_null() {
            let ptr = GlobalLock(handle) as *mut u16;
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(units.as_ptr(), ptr, units.len());
                let _ = GlobalUnlock(handle);
                if SetClipboardData(CF_UNICODETEXT, handle).is_null() {
                    let _ = GlobalFree(handle);
                }
            } else {
                let _ = GlobalFree(handle);
            }
        }
        let _ = CloseClipboard();
    }
}

pub(super) fn clipboard_text() -> Option<String> {
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        let mut text = None;
        if !handle.is_null() {
            let ptr = GlobalLock(handle) as *const u16;
            if !ptr.is_null() {
                let mut len = 0usize;
                while *ptr.add(len) != 0 && len < 4096 {
                    len += 1;
                }
                text = Some(String::from_utf16_lossy(std::slice::from_raw_parts(
                    ptr, len,
                )));
                let _ = GlobalUnlock(handle);
            }
        }
        let _ = CloseClipboard();
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_keeps_ram_control_first_when_sorted_and_respects_search() {
        let mut app = AppState::new();
        app.workspace.page = Page::Startup;
        app.workspace.startup = system::startup();
        for column in 0..columns(Page::Startup).len() {
            app.workspace.sort_column = column;
            for descending in [true, false] {
                app.workspace.descending = descending;
                let rows = app.workspace_rows(None);
                assert_eq!(rows[0].0.cells[0], "RAM Control");
            }
        }
        app.query = "no-such-startup-entry-76913".into();
        assert!(app.workspace_rows(None).is_empty());
    }
}
