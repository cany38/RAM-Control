//! Process, memory and close logic. All Win32 calls live here.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::Security::{
    EqualSid, GetLengthSid, GetTokenInformation, PSID, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows_sys::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows_sys::Win32::System::SystemInformation::{
    GetLocalTime, GetSystemInfo, GlobalMemoryStatusEx, MEMORYSTATUSEX, SYSTEM_INFO,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetProcessIoCounters, IO_COUNTERS, OpenProcess,
    OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, Sleep, TerminateProcess, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsHungAppWindow, IsWindowVisible,
    PostMessageW, WM_CLOSE,
};
use windows_sys::core::BOOL;

pub const MB: u64 = 1024 * 1024;
pub const GB: u64 = 1024 * 1024 * 1024;

const STATUS_INFO_LENGTH_MISMATCH: i32 = -1073741820; // 0xC0000004
const SYSTEM_PROCESS_INFORMATION_CLASS: u32 = 5;
const WAIT_OBJECT_0: u32 = 0;
const GRACEFUL_WAIT_MS: u64 = 2500;
const FORCE_WAIT_MS: u64 = 3000;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(
        system_information_class: u32,
        system_information: *mut c_void,
        system_information_length: u32,
        return_length: *mut u32,
    ) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *mut u16,
}

/// Prefix of SYSTEM_PROCESS_INFORMATION. Only the fields used by the UI.
#[repr(C)]
#[derive(Clone, Copy)]
struct SystemProcessInformation {
    next_entry_offset: u32,
    number_of_threads: u32,
    working_set_private_size: i64,
    hard_fault_count: u32,
    number_of_threads_high_watermark: u32,
    cycle_time: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    image_name: UnicodeString,
    base_priority: i32,
    unique_process_id: *mut c_void,
    inherited_from_unique_process_id: *mut c_void,
    handle_count: u32,
    session_id: u32,
    unique_process_key: usize,
    peak_virtual_size: usize,
    virtual_size: usize,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
    private_page_count: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Critical,
    SelfApp,
    System,
    Windows,
    Normal,
}

impl Level {
    pub fn is_system(self) -> bool {
        matches!(self, Level::Critical | Level::System)
    }
}

#[derive(Clone, Debug)]
pub struct ProcRow {
    pub pid: u32,
    pub created: i64,
    pub session: u32,
    pub ram: u64,
    pub private: u64,
    pub cpu: f32,
    pub cpu_delta: u64,
    /// Bytes per second read plus written, from per-process I/O counters (no elevation needed).
    pub disk: Option<f64>,
    pub arch: &'static str,
    pub mine: bool,
    pub is_self: bool,
}

#[derive(Clone, Debug)]
pub struct Group {
    pub key: String,
    pub name: String,
    pub exe: Option<String>,
    pub count: u32,
    pub ram: u64,
    pub private: u64,
    pub cpu: f32,
    pub procs: Vec<ProcRow>,
    pub level: Level,
    pub reason: String,
    pub title: String,
    pub publisher: Option<String>,
    pub closable: bool,
    pub self_count: u32,
}

impl Group {
    fn new(key: String, name: String) -> Self {
        Self {
            key,
            name,
            exe: None,
            count: 0,
            ram: 0,
            private: 0,
            cpu: 0.0,
            procs: Vec::new(),
            level: Level::Normal,
            reason: String::new(),
            title: String::new(),
            publisher: None,
            closable: true,
            self_count: 0,
        }
    }

    pub fn closable_procs(&self) -> impl Iterator<Item = &ProcRow> {
        self.procs.iter().filter(|p| !p.is_self)
    }
}

#[derive(Clone, Debug)]
pub struct Summary {
    pub total: u64,
    pub used: u64,
    pub percent: f32,
    pub commit_total: u64,
    pub commit_limit: u64,
    pub cache: u64,
    pub paged: u64,
    pub nonpaged: u64,
    pub threads: u64,
    pub handles: u64,
    pub proc_count: u32,
    pub group_count: u32,
    pub time_text: String,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub summary: Summary,
    pub groups: Vec<Group>,
}

#[derive(Clone, Debug)]
pub struct CloseRequest {
    pub key: String,
    pub targets: Vec<(u32, i64)>,
    /// Targets that already kept a window open after an earlier close request.
    pub asked: Vec<(u32, i64)>,
    pub allow_system: bool,
    pub title: String,
}

#[derive(Clone, Debug)]
pub struct CloseResult {
    pub key: String,
    pub title: String,
    pub closed: u32,
    pub forced: u32,
    pub failed: Vec<u32>,
    /// Left running because a window is still open, most likely with a save prompt.
    pub waiting: Vec<(u32, i64)>,
    pub freed: u64,
    pub error: Option<String>,
}

struct RawProc {
    pid: u32,
    name: String,
    created: i64,
    session: u32,
    cpu_time: u64,
    ram: u64,
    private: u64,
}

#[derive(Clone)]
struct Meta {
    exe: Option<String>,
    mine: bool,
    is_self: bool,
    arch: &'static str,
}

impl Default for Meta {
    fn default() -> Self {
        Self {
            exe: None,
            mine: false,
            is_self: false,
            arch: "—",
        }
    }
}

struct Target {
    pid: u32,
    created: i64,
    handle: HANDLE,
    ram: u64,
    gone: bool,
}

pub struct Collector {
    own_pid: u32,
    cpu_count: u32,
    me_sid: Vec<u8>,
    meta: HashMap<u32, (i64, Meta)>,
    cpu_prev: HashMap<u32, (i64, u64)>,
    io_prev: HashMap<u32, (i64, u64)>,
    cpu_stamp: Option<Instant>,
    desc_cache: HashMap<String, Option<String>>,
    publisher_cache: HashMap<String, Option<String>>,
    win_dir: String,
}

impl Collector {
    pub fn new() -> Self {
        let mut si = unsafe { std::mem::zeroed::<SYSTEM_INFO>() };
        unsafe { GetSystemInfo(&mut si) };
        let win_dir = std::env::var("SystemRoot")
            .unwrap_or_else(|_| "C:\\Windows".to_string())
            .to_lowercase()
            .trim_end_matches('\\')
            .to_string()
            + "\\";
        Self {
            own_pid: unsafe { GetCurrentProcessId() },
            cpu_count: si.dwNumberOfProcessors.max(1),
            me_sid: current_user_sid(),
            meta: HashMap::new(),
            cpu_prev: HashMap::new(),
            io_prev: HashMap::new(),
            cpu_stamp: None,
            desc_cache: HashMap::new(),
            publisher_cache: HashMap::new(),
            win_dir,
        }
    }

    pub fn snapshot(&mut self) -> Snapshot {
        let now = Instant::now();
        let elapsed = self
            .cpu_stamp
            .map(|t| now.duration_since(t).as_secs_f64())
            .unwrap_or(0.0);
        self.cpu_stamp = Some(now);

        let prev = std::mem::take(&mut self.cpu_prev);
        let prev_io = std::mem::take(&mut self.io_prev);
        let raws = query_processes();
        let mut present: HashSet<u32> = HashSet::new();
        let mut groups: HashMap<String, Group> = HashMap::new();

        for raw in raws {
            if raw.pid == 0 {
                continue;
            }
            present.insert(raw.pid);
            let meta = self.meta_for(raw.pid, raw.created);
            let cpu_delta = match prev.get(&raw.pid) {
                Some((created, t)) if *created == raw.created && elapsed > 0.0 => {
                    raw.cpu_time.saturating_sub(*t)
                }
                _ => 0,
            };
            let cpu = if elapsed > 0.0 {
                (cpu_delta as f64 / 1e5 / elapsed / self.cpu_count as f64) as f32
            } else {
                0.0
            };
            self.cpu_prev.insert(raw.pid, (raw.created, raw.cpu_time));
            let io_now = process_io_bytes(raw.pid);
            let disk = match (prev_io.get(&raw.pid), io_now) {
                (Some((created, before)), Some(now_bytes))
                    if *created == raw.created && elapsed >= 0.2 =>
                {
                    Some(now_bytes.saturating_sub(*before) as f64 / elapsed)
                }
                _ => None,
            };
            if let Some(now_bytes) = io_now {
                self.io_prev.insert(raw.pid, (raw.created, now_bytes));
            }

            let key = raw.name.to_lowercase();
            let group = groups
                .entry(key.clone())
                .or_insert_with(|| Group::new(key, raw.name.clone()));
            if group.exe.is_none() {
                group.exe = meta.exe.clone();
            }
            group.count += 1;
            group.ram += raw.ram;
            group.private += raw.private;
            group.cpu += cpu;
            group.procs.push(ProcRow {
                pid: raw.pid,
                created: raw.created,
                session: raw.session,
                ram: raw.ram,
                private: raw.private,
                cpu,
                cpu_delta,
                disk,
                arch: meta.arch,
                mine: meta.mine,
                is_self: meta.is_self,
            });
        }

        self.meta.retain(|pid, _| present.contains(pid));

        for group in groups.values_mut() {
            group.procs.sort_by(|a, b| b.ram.cmp(&a.ram));
            group.cpu = round1(group.cpu);
            group.self_count = group.procs.iter().filter(|p| p.is_self).count() as u32;

            if let Some(reason) = critical_reason(&group.key) {
                group.level = Level::Critical;
                group.reason = reason.to_string();
            } else if group.self_count as usize == group.procs.len() {
                group.level = Level::SelfApp;
                group.reason = "This is RAM Control. Close the window to exit.".to_string();
            } else if group.procs.iter().any(|p| !p.mine && !p.is_self) {
                group.level = Level::System;
                group.reason = "Runs for Windows or a service, not your account (SYSTEM, service account or unreachable process). Closing it can break a driver, a service or a dependent app.".to_string();
            } else if group
                .exe
                .as_deref()
                .map(|e| e.to_lowercase().starts_with(&self.win_dir))
                .unwrap_or(false)
            {
                group.level = Level::Windows;
                group.reason = "A program that ships with Windows. Usually safe to close, but leave it alone if unsure.".to_string();
            } else {
                group.level = Level::Normal;
            }
            group.closable = !matches!(group.level, Level::Critical | Level::SelfApp);
            group.title = group
                .exe
                .as_deref()
                .and_then(|exe| self.description(exe))
                .unwrap_or_else(|| stem(&group.name).to_string());
            if let Some(exe) = &group.exe {
                group.publisher = self
                    .publisher_cache
                    .entry(exe.clone())
                    .or_insert_with(|| version_field(exe, "CompanyName"))
                    .clone();
            }
        }

        let mut list: Vec<Group> = groups.into_values().collect();
        list.sort_by(|a, b| b.ram.cmp(&a.ram));

        let mut ms = unsafe { std::mem::zeroed::<MEMORYSTATUSEX>() };
        ms.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        unsafe { GlobalMemoryStatusEx(&mut ms) };

        let mut pi = unsafe { std::mem::zeroed::<PERFORMANCE_INFORMATION>() };
        pi.cb = std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32;
        let perf_ok = unsafe { GetPerformanceInfo(&mut pi, pi.cb) } != 0;
        let (commit_total, commit_limit, cache) = if perf_ok {
            let page = pi.PageSize as u64;
            (
                pi.CommitTotal as u64 * page,
                pi.CommitLimit as u64 * page,
                pi.SystemCache as u64 * page,
            )
        } else {
            (0, 0, 0)
        };

        let total = ms.ullTotalPhys;
        let available = ms.ullAvailPhys;
        let used = total.saturating_sub(available);
        let percent = if total > 0 {
            used as f32 / total as f32 * 100.0
        } else {
            0.0
        };
        let proc_count = list.iter().map(|g| g.count).sum();
        let group_count = list.len() as u32;

        Snapshot {
            summary: Summary {
                total,
                used,
                percent,
                commit_total,
                commit_limit,
                cache,
                paged: pi.KernelPaged as u64 * pi.PageSize as u64,
                nonpaged: pi.KernelNonpaged as u64 * pi.PageSize as u64,
                threads: pi.ThreadCount as u64,
                handles: pi.HandleCount as u64,
                proc_count,
                group_count,
                time_text: local_time_string(),
            },
            groups: list,
        }
    }

    fn meta_for(&mut self, pid: u32, created: i64) -> Meta {
        if let Some((cached_created, meta)) = self.meta.get(&pid) {
            if *cached_created == created {
                return meta.clone();
            }
        }
        let meta = self.query_meta(pid);
        self.meta.insert(pid, (created, meta.clone()));
        meta
    }

    fn query_meta(&self, pid: u32) -> Meta {
        let mut meta = Meta {
            is_self: pid == self.own_pid,
            ..Meta::default()
        };
        if pid <= 4 {
            return meta;
        }
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return meta;
        }
        meta.exe = query_exe(handle);
        meta.mine = query_mine(handle, &self.me_sid);
        let (mut process, mut native) = (0, 0);
        if unsafe {
            windows_sys::Win32::System::Threading::IsWow64Process2(
                handle,
                &mut process,
                &mut native,
            )
        } != 0
        {
            meta.arch = match if process == 0 { native } else { process } {
                0x014c => "x86",
                0x8664 => "x64",
                0xaa64 => "ARM64",
                0x01c4 => "ARM",
                _ => "n/a",
            };
        }
        unsafe { CloseHandle(handle) };
        meta
    }

    fn description(&mut self, path: &str) -> Option<String> {
        if let Some(cached) = self.desc_cache.get(path) {
            return cached.clone();
        }
        let value = file_description(path);
        self.desc_cache.insert(path.to_string(), value.clone());
        value
    }

    pub fn close(
        &mut self,
        key: &str,
        confirmed: &[(u32, i64)],
        asked: &[(u32, i64)],
        allow_system: bool,
    ) -> CloseResult {
        let groups = self.snapshot();
        let Some(group) = groups.groups.iter().find(|g| g.key == key) else {
            return CloseResult {
                key: key.to_string(),
                title: String::new(),
                closed: 0,
                forced: 0,
                failed: Vec::new(),
                waiting: Vec::new(),
                freed: 0,
                error: Some("This app is no longer running.".to_string()),
            };
        };
        if matches!(group.level, Level::Critical | Level::SelfApp) {
            return CloseResult {
                key: key.to_string(),
                title: group.title.clone(),
                closed: 0,
                forced: 0,
                failed: Vec::new(),
                waiting: Vec::new(),
                freed: 0,
                error: Some("This process is locked and cannot be closed.".to_string()),
            };
        }
        if group.level == Level::System && !allow_system {
            return CloseResult {
                key: key.to_string(),
                title: group.title.clone(),
                closed: 0,
                forced: 0,
                failed: Vec::new(),
                waiting: Vec::new(),
                freed: 0,
                error: Some("System process. Closing it needs confirmation.".to_string()),
            };
        }

        let mut targets: Vec<Target> = Vec::new();
        let mut denied: Vec<u32> = Vec::new();
        for proc in group.closable_procs() {
            if proc.pid == self.own_pid {
                continue;
            }
            if !confirmed.contains(&(proc.pid, proc.created)) {
                continue;
            }
            let access =
                PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
            let handle = unsafe { OpenProcess(access, 0, proc.pid) };
            if handle.is_null() {
                denied.push(proc.pid);
                continue;
            }
            let matches = process_creation_time(handle) == Some(proc.created)
                && query_exe(handle)
                    .map(|path| file_name(&path).to_lowercase() == key)
                    .unwrap_or(false);
            if !matches {
                unsafe { CloseHandle(handle) };
                continue;
            }
            targets.push(Target {
                pid: proc.pid,
                created: proc.created,
                handle,
                ram: proc.ram,
                gone: false,
            });
        }

        if targets.is_empty() {
            return CloseResult {
                key: key.to_string(),
                title: group.title.clone(),
                closed: 0,
                forced: 0,
                failed: denied.clone(),
                waiting: Vec::new(),
                freed: 0,
                error: Some(if denied.is_empty() {
                    "No processes left to close.".to_string()
                } else {
                    "Access denied. Try running as administrator.".to_string()
                }),
            };
        }

        let target_pids: HashSet<u32> = targets.iter().map(|t| t.pid).collect();
        post_close_to_windows(&target_pids);

        let deadline = Instant::now() + Duration::from_millis(GRACEFUL_WAIT_MS);
        loop {
            let mut all = true;
            for target in targets.iter_mut() {
                if !target.gone && unsafe { WaitForSingleObject(target.handle, 0) } == WAIT_OBJECT_0
                {
                    target.gone = true;
                }
                if !target.gone {
                    all = false;
                }
            }
            if all || Instant::now() >= deadline {
                break;
            }
            unsafe { Sleep(50) };
        }

        let alive: Vec<usize> = targets
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.gone)
            .map(|(i, _)| i)
            .collect();
        let was_asked = |i: usize| asked.contains(&(targets[i].pid, targets[i].created));
        // A window that is still open may hold a save prompt. Its helper processes have to survive
        // too, so the whole group waits until the user asks to close it again.
        let first_time: HashSet<u32> = alive
            .iter()
            .filter(|&&i| !was_asked(i))
            .map(|&i| targets[i].pid)
            .collect();
        let hold = has_open_window(&first_time);
        let (alive, waiting): (Vec<usize>, Vec<usize>) =
            alive.into_iter().partition(|&i| !hold || was_asked(i));
        for &i in &alive {
            unsafe { TerminateProcess(targets[i].handle, 1) };
        }

        let deadline = Instant::now() + Duration::from_millis(FORCE_WAIT_MS);
        loop {
            let mut all = true;
            for &i in &alive {
                let target = &mut targets[i];
                if !target.gone && unsafe { WaitForSingleObject(target.handle, 0) } == WAIT_OBJECT_0
                {
                    target.gone = true;
                }
                if !target.gone {
                    all = false;
                }
            }
            if all || Instant::now() >= deadline {
                break;
            }
            unsafe { Sleep(50) };
        }

        let graceful = targets.len() - alive.len() - waiting.len();
        let forced = alive.iter().filter(|&&i| targets[i].gone).count() as u32;
        let mut failed: Vec<u32> = alive
            .iter()
            .filter(|&&i| !targets[i].gone)
            .map(|&i| targets[i].pid)
            .collect();
        failed.extend(denied);
        let waiting = waiting
            .iter()
            .map(|&i| (targets[i].pid, targets[i].created))
            .collect();
        let freed: u64 = targets.iter().filter(|t| t.gone).map(|t| t.ram).sum();

        for target in &targets {
            unsafe { CloseHandle(target.handle) };
        }

        CloseResult {
            key: key.to_string(),
            title: group.title.clone(),
            closed: graceful as u32 + forced,
            forced,
            failed,
            waiting,
            freed,
            error: None,
        }
    }
}

/// Total bytes read and written by a process since it started (all device I/O).
fn process_io_bytes(pid: u32) -> Option<u64> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut counters = std::mem::zeroed::<IO_COUNTERS>();
        let ok = GetProcessIoCounters(handle, &mut counters) != 0;
        CloseHandle(handle);
        ok.then(|| {
            counters
                .ReadTransferCount
                .saturating_add(counters.WriteTransferCount)
        })
    }
}

fn process_creation_time(handle: HANDLE) -> Option<i64> {
    use windows_sys::Win32::System::Threading::GetProcessTimes;

    let (mut created, mut exit, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    (unsafe { GetProcessTimes(handle, &mut created, &mut exit, &mut kernel, &mut user) } != 0)
        .then(|| ((created.dwHighDateTime as i64) << 32) | created.dwLowDateTime as i64)
}

fn query_processes() -> Vec<RawProc> {
    let mut buffer: Vec<u8> = vec![0u8; 1 << 20];
    loop {
        let mut needed = 0u32;
        let status = unsafe {
            NtQuerySystemInformation(
                SYSTEM_PROCESS_INFORMATION_CLASS,
                buffer.as_mut_ptr() as *mut c_void,
                buffer.len() as u32,
                &mut needed,
            )
        };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            let new_len = (needed as usize).max(buffer.len() * 2);
            buffer.resize(new_len, 0);
            continue;
        }
        if status < 0 {
            return Vec::new();
        }
        break;
    }

    let mut result = Vec::with_capacity(256);
    let mut offset = 0usize;
    loop {
        if offset + std::mem::size_of::<SystemProcessInformation>() > buffer.len() {
            break;
        }
        let info = unsafe {
            std::ptr::read_unaligned(buffer.as_ptr().add(offset) as *const SystemProcessInformation)
        };
        let pid = info.unique_process_id as usize as u32;
        let name = if !info.image_name.buffer.is_null() && info.image_name.length > 0 {
            let len = (info.image_name.length / 2) as usize;
            let slice = unsafe { std::slice::from_raw_parts(info.image_name.buffer, len) };
            String::from_utf16_lossy(slice)
        } else if pid == 0 {
            "System Idle Process".to_string()
        } else {
            format!("PID {pid}")
        };
        result.push(RawProc {
            pid,
            name,
            created: info.create_time,
            session: info.session_id,
            cpu_time: (info.user_time.max(0) + info.kernel_time.max(0)) as u64,
            ram: info.working_set_private_size.max(0) as u64,
            private: info.private_page_count as u64,
        });
        if info.next_entry_offset == 0 {
            break;
        }
        offset += info.next_entry_offset as usize;
    }
    result
}

fn current_user_sid() -> Vec<u8> {
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Vec::new();
        }
        let mut needed = 0u32;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut needed);
        let mut sid = Vec::new();
        if needed as usize >= size_of::<TOKEN_USER>() {
            let mut buffer = vec![0u8; needed as usize];
            if GetTokenInformation(
                token,
                TokenUser,
                buffer.as_mut_ptr() as *mut c_void,
                needed,
                &mut needed,
            ) != 0
            {
                let user = std::ptr::read_unaligned(buffer.as_ptr().cast::<TOKEN_USER>());
                let len = GetLengthSid(user.User.Sid) as usize;
                if len > 0 {
                    sid = std::slice::from_raw_parts(user.User.Sid as *const u8, len).to_vec();
                }
            }
        }
        CloseHandle(token);
        sid
    }
}

fn query_exe(handle: HANDLE) -> Option<String> {
    let mut buffer = vec![0u16; 2048];
    let mut size = buffer.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut size) };
    if ok != 0 {
        Some(String::from_utf16_lossy(&buffer[..size as usize]))
    } else {
        None
    }
}

fn query_mine(handle: HANDLE, me_sid: &[u8]) -> bool {
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(handle, TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut needed = 0u32;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut needed);
        let mut mine = false;
        if needed as usize >= size_of::<TOKEN_USER>() {
            let mut buffer = vec![0u8; needed as usize];
            if GetTokenInformation(
                token,
                TokenUser,
                buffer.as_mut_ptr() as *mut c_void,
                needed,
                &mut needed,
            ) != 0
            {
                let user = std::ptr::read_unaligned(buffer.as_ptr().cast::<TOKEN_USER>());
                mine = me_sid.is_empty() || EqualSid(user.User.Sid, me_sid.as_ptr() as PSID) != 0;
            }
        }
        CloseHandle(token);
        mine
    }
}

struct EnumCtx {
    targets: HashSet<u32>,
    sent: u32,
}

unsafe extern "system" fn enum_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = unsafe { &mut *(lparam as *mut EnumCtx) };
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if ctx.targets.contains(&pid) && unsafe { IsWindowVisible(hwnd) } != 0 {
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        ctx.sent += 1;
    }
    1
}

fn post_close_to_windows(pids: &HashSet<u32>) -> u32 {
    let mut ctx = EnumCtx {
        targets: pids.clone(),
        sent: 0,
    };
    unsafe { EnumWindows(Some(enum_windows_cb), &mut ctx as *mut EnumCtx as isize) };
    ctx.sent
}

struct OpenWindowCtx<'a> {
    pids: &'a HashSet<u32>,
    found: bool,
}

unsafe extern "system" fn open_window_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = unsafe { &mut *(lparam as *mut OpenWindowCtx) };
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if ctx.pids.contains(&pid) && unsafe { is_usable_window(hwnd) } {
        ctx.found = true;
        return 0;
    }
    1
}

/// Skips hung windows and the invisible ones store apps and tray apps leave behind.
unsafe fn is_usable_window(hwnd: HWND) -> bool {
    unsafe {
        if IsWindowVisible(hwnd) == 0 || IsHungAppWindow(hwnd) != 0 {
            return false;
        }
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        );
        let mut rect = RECT::default();
        cloaked == 0
            && GetWindowRect(hwnd, &mut rect) != 0
            && rect.right > rect.left
            && rect.bottom > rect.top
    }
}

fn has_open_window(pids: &HashSet<u32>) -> bool {
    let mut ctx = OpenWindowCtx { pids, found: false };
    unsafe { EnumWindows(Some(open_window_cb), &mut ctx as *mut OpenWindowCtx as isize) };
    ctx.found
}

pub fn file_description(path: &str) -> Option<String> {
    version_field(path, "FileDescription")
}

pub fn version_field(path: &str, field: &str) -> Option<String> {
    let path_w = wide(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(path_w.as_ptr(), null_mut());
        if size == 0 {
            return None;
        }
        let mut buffer = vec![0u8; size as usize];
        if GetFileVersionInfoW(path_w.as_ptr(), 0, size, buffer.as_mut_ptr() as *mut c_void) == 0 {
            return None;
        }

        let mut pairs: Vec<(u16, u16)> = vec![(0x0409, 0x04B0)];
        let mut ptr: *mut c_void = null_mut();
        let mut len = 0u32;
        let translation_key = wide("\\VarFileInfo\\Translation");
        if VerQueryValueW(
            buffer.as_ptr() as *const c_void,
            translation_key.as_ptr(),
            &mut ptr,
            &mut len,
        ) != 0
            && len >= 4
            && !ptr.is_null()
        {
            let words = std::slice::from_raw_parts(ptr as *const u16, (len / 2) as usize);
            let mut found = Vec::new();
            for chunk in words.chunks_exact(2) {
                found.push((chunk[0], chunk[1]));
            }
            found.extend(pairs);
            pairs = found;
        }

        for (lang, codepage) in pairs {
            let key = wide(&format!(
                "\\StringFileInfo\\{lang:04x}{codepage:04x}\\{field}"
            ));
            if VerQueryValueW(
                buffer.as_ptr() as *const c_void,
                key.as_ptr(),
                &mut ptr,
                &mut len,
            ) != 0
                && len > 1
                && !ptr.is_null()
            {
                let text = String::from_utf16_lossy(std::slice::from_raw_parts(
                    ptr as *const u16,
                    len as usize,
                ));
                let text = text.split('\0').next().unwrap_or("").trim();
                if !text.is_empty() {
                    return Some(text.to_string());
                }
            }
        }
    }
    None
}

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_require_a_valid_previous_sample() {
        assert_eq!(super::super::metrics::rate(1_750, 250, 2.0), Some(750.0));
        assert_eq!(super::super::metrics::rate(250, 1_750, 2.0), None);
        assert_eq!(super::super::metrics::rate(250, 0, 0.0), None);
    }

    #[test]
    fn executable_stem_accepts_multibyte_names_without_an_extension() {
        assert_eq!(stem("café"), "café");
        assert_eq!(stem("résumé.EXE"), "résumé");
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

fn stem(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, ext)) if ext.eq_ignore_ascii_case("exe") => stem,
        _ => name,
    }
}

fn round1(value: f32) -> f32 {
    (value * 10.0).round() / 10.0
}

fn local_time_string() -> String {
    let mut st = unsafe { std::mem::zeroed::<SYSTEMTIME>() };
    unsafe { GetLocalTime(&mut st) };
    format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond)
}

pub fn fmt1(value: f64) -> String {
    format!("{value:.1}")
}

pub fn fmt0(value: f64) -> String {
    format!("{value:.0}")
}

pub fn fmt_bytes(bytes: u64) -> String {
    if bytes >= 1000 * MB {
        format!("{} GB", fmt1(bytes as f64 / GB as f64))
    } else if bytes >= MB {
        format!("{} MB", fmt0(bytes as f64 / MB as f64))
    } else {
        format!("{} KB", fmt0(bytes as f64 / 1024.0))
    }
}

pub fn fmt_int(value: u64) -> String {
    let text = value.to_string();
    let mut out = String::with_capacity(text.len() + text.len() / 3);
    for (i, ch) in text.chars().enumerate() {
        if i > 0 && (text.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub fn fmt_pct(value: f32) -> String {
    format!("{}%", fmt1(value as f64))
}

fn critical_reason(key: &str) -> Option<&'static str> {
    Some(match key {
        "system idle process" => {
            "A virtual process that shows idle CPU time. It is not a real program."
        }
        "system" => "The Windows kernel. Closing it blue-screens the machine.",
        "registry" => "Keeps the registry in memory. Windows manages it.",
        "memory compression" | "memcompression" => {
            "Windows RAM compression. It actually gives you memory back."
        }
        "secure system" => "Windows security layer (VBS). Leave it alone.",
        "smss.exe" => "Session manager. Closing it blue-screens the machine.",
        "csrss.exe" => "Core Windows subsystem. Closing it blue-screens the machine.",
        "wininit.exe" => "Windows initializer. Closing it blue-screens the machine.",
        "winlogon.exe" => "Sign in and sign out. Closing it ends your session.",
        "services.exe" => "Manages all Windows services. Closing it crashes the system.",
        "lsass.exe" => "Security and password checks. Closing it restarts the computer.",
        "lsaiso.exe" => "Protected credential store.",
        "svchost.exe" => {
            "Hosts Windows services: network, audio, updates, Bluetooth and more. Closing it breaks them."
        }
        "dwm.exe" => "Desktop window manager. It draws everything on screen.",
        "fontdrvhost.exe" => "Font driver.",
        "sihost.exe" => "Shell infrastructure: notifications and the Start menu.",
        "ctfmon.exe" => "Keyboard and input language. Closing it can stop typing.",
        "explorer.exe" => "Taskbar, desktop and Start menu. Closing it removes all three.",
        "taskhostw.exe" => "Windows scheduled tasks.",
        "conhost.exe" => "Console infrastructure. It runs alongside other programs.",
        "runtimebroker.exe" => "Manages permissions for Store apps.",
        "searchhost.exe" => "Windows search.",
        "searchindexer.exe" => "Windows search index.",
        "startmenuexperiencehost.exe" => "Start menu.",
        "shellexperiencehost.exe" => "Taskbar flyouts, clock and notifications.",
        "textinputhost.exe" => "Touch keyboard, emoji panel and text input.",
        "msmpeng.exe" => "Windows Defender antivirus.",
        "mpdefendercoreservice.exe" => "Windows Defender core service.",
        "nissrv.exe" => "Windows Defender network protection.",
        "securityhealthservice.exe" => "Windows Security service.",
        "securityhealthsystray.exe" => "Windows Security tray icon.",
        "smartscreen.exe" => "SmartScreen malware filter.",
        "sgrmbroker.exe" => "System integrity protection.",
        "spoolsv.exe" => "Print spooler.",
        "audiodg.exe" => "Windows audio engine. Closing it mutes sound.",
        "wudfhost.exe" => "Hardware drivers (USB, sensors).",
        "dllhost.exe" => "Hosts Windows components.",
        "wmiprvse.exe" => "System management infrastructure (WMI).",
        "dashost.exe" => "Device pairing (Bluetooth, wireless devices).",
        "userinit.exe" => "Session starter.",
        "lockapp.exe" => "Lock screen.",
        "applicationframehost.exe" => "Window frame for Store apps.",
        _ => return None,
    })
}
