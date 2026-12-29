use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::RemoteDesktop::*;
use windows_sys::Win32::System::Services::*;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::Sleep;

use crate::data::{Snapshot, version_field, wide};
use crate::metrics::wide_ptr;
use crate::trace::Interval;

pub struct User {
    pub id: u32,
    pub name: String,
    pub state: &'static str,
    pub active: bool,
}

pub fn users() -> Vec<User> {
    let mut list = Vec::new();
    unsafe {
        let mut rows = null_mut();
        let mut count = 0;
        if WTSEnumerateSessionsW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut rows, &mut count) == 0
            || rows.is_null()
        {
            return list;
        }
        for row in std::slice::from_raw_parts(rows, count as usize) {
            let id = row.SessionId;
            let mut value = null_mut();
            let mut bytes = 0;
            if WTSQuerySessionInformationW(
                WTS_CURRENT_SERVER_HANDLE,
                id,
                WTSUserName,
                &mut value,
                &mut bytes,
            ) == 0
            {
                continue;
            }
            let name = wide_ptr(value);
            WTSFreeMemory(value.cast());
            if name.is_empty() {
                continue;
            }
            list.push(User {
                id,
                name,
                state: if row.State == WTSActive {
                    "Active"
                } else if row.State == WTSDisconnected {
                    "Disconnected"
                } else {
                    "Connected"
                },
                active: row.State == WTSActive,
            });
        }
        WTSFreeMemory(rows.cast());
    }
    list
}

pub fn disconnect(id: u32) -> Result<(), u32> {
    if unsafe { WTSDisconnectSession(WTS_CURRENT_SERVER_HANDLE, id, 0) } == 0 {
        return Err(unsafe { GetLastError() });
    }
    Ok(())
}

pub struct Service {
    pub name: String,
    pub description: String,
    pub pid: u32,
    pub status: &'static str,
    pub stopped: bool,
    pub can_stop: bool,
    pub group: String,
}

pub struct ServiceList {
    pub rows: Vec<Service>,
    groups: HashMap<String, String>,
}

impl ServiceList {
    pub fn new() -> Self {
        Self {
            rows: Vec::new(),
            groups: HashMap::new(),
        }
    }

    pub fn refresh(&mut self) -> Result<(), u32> {
        let manager = unsafe { OpenSCManagerW(null(), null(), SC_MANAGER_ENUMERATE_SERVICE) };
        if manager.is_null() {
            return Err(unsafe { GetLastError() });
        }
        let mut rows = Vec::new();
        let mut storage = vec![0u64; 32_768];
        let (mut resume, mut needed, mut count) = (0, 0, 0);
        let result = loop {
            let ok = unsafe {
                EnumServicesStatusExW(
                    manager,
                    SC_ENUM_PROCESS_INFO,
                    SERVICE_WIN32,
                    SERVICE_STATE_ALL,
                    storage.as_mut_ptr().cast(),
                    (storage.len() * 8) as u32,
                    &mut needed,
                    &mut count,
                    &mut resume,
                    null(),
                )
            };
            if ok == 0 && unsafe { GetLastError() } != ERROR_MORE_DATA {
                break Err(unsafe { GetLastError() });
            }
            for entry in unsafe {
                std::slice::from_raw_parts(
                    storage.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
                    count as usize,
                )
            } {
                let name = unsafe { wide_ptr(entry.lpServiceName) };
                let group = self.groups.entry(name.clone()).or_insert_with(|| {
                    let path = format!(r"SYSTEM\CurrentControlSet\Services\{name}");
                    registry_text(HKEY_LOCAL_MACHINE, &path, "ImagePath")
                        .and_then(|image| {
                            let mut args = image.split_whitespace();
                            args.find(|arg| arg.eq_ignore_ascii_case("-k"))?;
                            args.next().map(|arg| arg.trim_matches('"').to_owned())
                        })
                        .or_else(|| registry_text(HKEY_LOCAL_MACHINE, &path, "Group"))
                        .unwrap_or_default()
                });
                let s = entry.ServiceStatusProcess;
                rows.push(Service {
                    name,
                    description: unsafe { wide_ptr(entry.lpDisplayName) },
                    pid: s.dwProcessId,
                    status: match s.dwCurrentState {
                        SERVICE_STOPPED => "Stopped",
                        SERVICE_RUNNING => "Running",
                        SERVICE_PAUSED => "Paused",
                        SERVICE_START_PENDING => "Starting",
                        SERVICE_STOP_PENDING => "Stopping",
                        _ => "Pending",
                    },
                    stopped: s.dwCurrentState == SERVICE_STOPPED,
                    can_stop: s.dwControlsAccepted & SERVICE_ACCEPT_STOP != 0,
                    group: group.clone(),
                });
            }
            if ok != 0 {
                break Ok(());
            }
            if count == 0 {
                break Err(ERROR_MORE_DATA);
            }
        };
        unsafe { CloseServiceHandle(manager) };
        if result.is_ok() {
            self.rows = rows;
        }
        result
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
}

pub fn service_action(name: &str, action: ServiceAction) -> Result<(), u32> {
    unsafe {
        let manager = OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT);
        if manager.is_null() {
            return Err(GetLastError());
        }
        let access = match action {
            ServiceAction::Start => SERVICE_START,
            ServiceAction::Stop => SERVICE_STOP,
            ServiceAction::Restart => SERVICE_STOP | SERVICE_START | SERVICE_QUERY_STATUS,
        };
        let handle = OpenServiceW(manager, wide(name).as_ptr(), access);
        let result = if handle.is_null() {
            Err(GetLastError())
        } else {
            let result = change_service(handle, action);
            CloseServiceHandle(handle);
            result
        };
        CloseServiceHandle(manager);
        result
    }
}

fn change_service(handle: SC_HANDLE, action: ServiceAction) -> Result<(), u32> {
    unsafe {
        if action != ServiceAction::Start
            && ControlService(handle, SERVICE_CONTROL_STOP, &mut SERVICE_STATUS::default()) == 0
        {
            return Err(GetLastError());
        }
        if action == ServiceAction::Restart {
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                let mut status = SERVICE_STATUS_PROCESS::default();
                if QueryServiceStatusEx(
                    handle,
                    SC_STATUS_PROCESS_INFO,
                    (&mut status as *mut SERVICE_STATUS_PROCESS).cast(),
                    size_of::<SERVICE_STATUS_PROCESS>() as u32,
                    &mut 0,
                ) == 0
                {
                    return Err(GetLastError());
                }
                if status.dwCurrentState == SERVICE_STOPPED {
                    break;
                }
                if Instant::now() >= deadline {
                    return Err(ERROR_TIMEOUT);
                }
                Sleep(100);
            }
        }
        if action != ServiceAction::Stop && StartServiceW(handle, 0, null()) == 0 {
            return Err(GetLastError());
        }
    }
    Ok(())
}

const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const RAM_CONTROL_ID: &str = "self:ram-control";

pub struct Startup {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub command: String,
    pub enabled: bool,
    pub can_toggle: bool,
    pub file: Option<String>,
    pub package: Option<(String, String)>,
    root: isize,
    source: &'static str,
    item: String,
}

fn run_entries(root: HKEY, path: &str, source: &'static str) -> Vec<Startup> {
    let mut rows = Vec::new();
    let Some(key) = RegistryKey::open(root, path, KEY_QUERY_VALUE) else {
        return rows;
    };
    for index in 0.. {
        let mut name = [0u16; 16_384];
        let mut len = name.len() as u32;
        if unsafe {
            RegEnumValueW(
                key.0,
                index,
                name.as_mut_ptr(),
                &mut len,
                null(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        } != 0
        {
            break;
        }
        let name = String::from_utf16_lossy(&name[..len as usize]);
        if let Some(command) = registry_text(root, path, &name) {
            rows.push(startup_row(root, source, name, command, None));
        }
    }
    rows
}

fn add_ram_control(rows: &mut Vec<Startup>, root: HKEY, exe: &str) {
    let name = "RAM Control";
    if let Some(row) = rows.iter_mut().find(|row| {
        row.file
            .as_deref()
            .is_some_and(|path| path.eq_ignore_ascii_case(exe))
    }) {
        row.id = RAM_CONTROL_ID.into();
        row.name = name.into();
        return;
    }
    let mut item = name.to_owned();
    let mut suffix = 2;
    while rows.iter().any(|row| row.item.eq_ignore_ascii_case(&item)) {
        item = format!("{name} ({suffix})");
        suffix += 1;
    }
    let mut row = startup_row(root, "Run", item, format!(r#""{exe}""#), Some(exe.into()));
    row.id = RAM_CONTROL_ID.into();
    row.name = name.into();
    row.enabled = false;
    rows.push(row);
}

pub fn startup() -> Vec<Startup> {
    let mut rows = run_entries(HKEY_CURRENT_USER, RUN, "Run");
    if let Ok(exe) = std::env::current_exe() {
        add_ram_control(&mut rows, HKEY_CURRENT_USER, &exe.to_string_lossy());
    }
    rows.extend(run_entries(HKEY_LOCAL_MACHINE, RUN, "Run"));
    rows.extend(run_entries(
        HKEY_LOCAL_MACHINE,
        r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run",
        "Run32",
    ));
    for (var, root) in [
        ("APPDATA", HKEY_CURRENT_USER),
        ("ProgramData", HKEY_LOCAL_MACHINE),
    ] {
        let Some(base) = std::env::var_os(var) else {
            continue;
        };
        let path = PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs\Startup");
        let Ok(entries) = fs::read_dir(path) else {
            continue;
        };
        for item in entries.flatten().filter(|item| item.path().is_file()) {
            let name = item.file_name().to_string_lossy().into_owned();
            if name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let file = item.path().to_string_lossy().into_owned();
            rows.push(startup_row(
                root,
                "StartupFolder",
                name,
                file.clone(),
                Some(file),
            ));
        }
    }
    let appmodel = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";
    for package in registry_keys(HKEY_CURRENT_USER, appmodel) {
        let parent = format!(r"{appmodel}\{package}");
        for task in registry_keys(HKEY_CURRENT_USER, &parent) {
            let path = format!(r"{parent}\{task}");
            let Some(state) = registry_bytes(HKEY_CURRENT_USER, &path, "State", RRF_RT_REG_DWORD)
                .and_then(|bytes| bytes.try_into().ok().map(u32::from_le_bytes))
            else {
                continue;
            };
            if registry_bytes(
                HKEY_CURRENT_USER,
                &path,
                "UserEnabledStartupOnce",
                RRF_RT_REG_DWORD,
            )
            .is_none()
            {
                continue;
            }
            let identity = package
                .rsplit_once('_')
                .map_or(package.as_str(), |(name, _)| name);
            let name = task.trim_end_matches("StartupId");
            let name = if name == task {
                identity.strip_prefix("Microsoft.").unwrap_or(identity)
            } else {
                name
            };
            rows.push(Startup {
                id: format!("package:{package}:{task}"),
                name: name.into(),
                publisher: if identity.starts_with("Microsoft.")
                    || identity.starts_with("MicrosoftWindows.")
                {
                    "Microsoft".into()
                } else {
                    String::new()
                },
                command: format!("{identity} · {task}"),
                enabled: matches!(state, 2 | 4),
                can_toggle: false,
                file: None,
                package: Some((package.clone(), task)),
                root: 0,
                source: "",
                item: String::new(),
            });
        }
    }
    rows
}

fn startup_row(
    root: HKEY,
    source: &'static str,
    item: String,
    command: String,
    file: Option<String>,
) -> Startup {
    let enabled = registry_bytes(
        root,
        &format!(r"{APPROVED}\{source}"),
        &item,
        RRF_RT_REG_BINARY,
    )
    .and_then(|state| state.first().copied())
    .is_none_or(|value| value & 1 == 0);
    let file = file.or_else(|| command_file(&command));
    let publisher = file
        .as_deref()
        .and_then(|path| version_field(path, "CompanyName"))
        .unwrap_or_default();
    let name = if source == "StartupFolder" {
        item.rsplit_once('.')
            .map_or(item.as_str(), |(name, _)| name)
            .to_owned()
    } else {
        item.clone()
    };
    Startup {
        id: format!("{}:{source}:{item}", root as isize),
        name,
        publisher,
        command,
        enabled,
        can_toggle: true,
        file,
        package: None,
        root: root as isize,
        source,
        item,
    }
}

fn command_file(command: &str) -> Option<String> {
    let command = command.trim_start();
    let file = if let Some(quoted) = command.strip_prefix('"') {
        quoted.split_once('"')?.0
    } else {
        let end = command.to_ascii_lowercase().find(".exe")? + 4;
        &command[..end]
    };
    std::path::Path::new(file)
        .is_absolute()
        .then(|| file.to_owned())
}

pub fn set_startup(row: &Startup, enabled: bool) -> Result<(), u32> {
    if !row.can_toggle {
        return Err(ERROR_NOT_SUPPORTED);
    }
    let root = row.root as HKEY;
    let register = if row.id == RAM_CONTROL_ID {
        match registry_text(root, RUN, &row.item) {
            Some(command) if command != row.command => return Err(ERROR_ALREADY_EXISTS),
            Some(_) => false,
            None if enabled => true,
            None => return Ok(()),
        }
    } else {
        false
    };
    let mut data = [0u8; 12];
    data[0] = if enabled { 2 } else { 3 };
    if !enabled {
        let mut now = FILETIME::default();
        unsafe { windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime(&mut now) };
        data[4..8].copy_from_slice(&now.dwLowDateTime.to_le_bytes());
        data[8..].copy_from_slice(&now.dwHighDateTime.to_le_bytes());
    }
    let path = format!(r"{APPROVED}\{}", row.source);
    write_registry_value(root, &path, &row.item, REG_BINARY, &data)?;
    if register {
        let command: Vec<_> = wide(&row.command)
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        write_registry_value(root, RUN, &row.item, REG_SZ, &command)?;
    }
    Ok(())
}

fn write_registry_value(
    root: HKEY,
    path: &str,
    name: &str,
    kind: u32,
    data: &[u8],
) -> Result<(), u32> {
    let status = unsafe {
        RegSetKeyValueW(
            root,
            wide(path).as_ptr(),
            wide(name).as_ptr(),
            kind,
            data.as_ptr().cast(),
            data.len() as u32,
        )
    };
    if status == 0 { Ok(()) } else { Err(status) }
}

struct RegistryKey(HKEY);

impl RegistryKey {
    fn open(root: HKEY, path: &str, access: REG_SAM_FLAGS) -> Option<Self> {
        let mut key = null_mut();
        (unsafe { RegOpenKeyExW(root, wide(path).as_ptr(), 0, access, &mut key) } == 0)
            .then_some(Self(key))
    }
}

impl Drop for RegistryKey {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { RegCloseKey(self.0) };
        }
    }
}

pub fn registry_keys(root: HKEY, path: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let Some(key) = RegistryKey::open(root, path, KEY_ENUMERATE_SUB_KEYS) else {
        return keys;
    };
    for index in 0.. {
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        if unsafe {
            RegEnumKeyExW(
                key.0,
                index,
                name.as_mut_ptr(),
                &mut len,
                null(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        } != 0
        {
            break;
        }
        keys.push(String::from_utf16_lossy(&name[..len as usize]));
    }
    keys
}

pub fn registry_bytes(root: HKEY, path: &str, value: &str, flags: u32) -> Option<Vec<u8>> {
    let path = wide(path);
    let value = wide(value);
    let mut size = 0;
    unsafe {
        if RegGetValueW(
            root,
            path.as_ptr(),
            value.as_ptr(),
            flags,
            null_mut(),
            null_mut(),
            &mut size,
        ) != 0
        {
            return None;
        }
        let mut data = vec![0; size as usize];
        (RegGetValueW(
            root,
            path.as_ptr(),
            value.as_ptr(),
            flags,
            null_mut(),
            data.as_mut_ptr().cast(),
            &mut size,
        ) == 0)
            .then(|| {
                data.truncate(size as usize);
                data
            })
    }
}

pub fn registry_text(root: HKEY, path: &str, value: &str) -> Option<String> {
    let data = registry_bytes(root, path, value, RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ)?;
    let utf16: Vec<_> = data
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .take_while(|&ch| ch != 0)
        .collect();
    Some(String::from_utf16_lossy(&utf16))
}

pub fn bios_ms() -> Option<u32> {
    let data = registry_bytes(
        HKEY_LOCAL_MACHINE,
        r"SYSTEM\CurrentControlSet\Control\Session Manager\Power",
        "FwPOSTTime",
        RRF_RT_REG_DWORD,
    )?;
    Some(u32::from_le_bytes(data.try_into().ok()?))
}

pub fn local_dir() -> PathBuf {
    // Tests can point all persisted files at a scratch directory.
    if let Some(dir) = std::env::var_os("RAM_CONTROL_DATA") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    std::env::var_os("LOCALAPPDATA")
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
        .join("RamControl")
}

pub fn write_local(name: &str, content: &str) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MoveFileExW};

    let dir = local_dir();
    fs::create_dir_all(&dir)?;
    let target = dir.join(name);
    let temp = dir.join(format!("{name}.{}.tmp", std::process::id()));
    fs::write(&temp, content)?;
    let utf16 = |path: &std::path::Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    if unsafe {
        MoveFileExW(
            utf16(&temp).as_ptr(),
            utf16(&target).as_ptr(),
            MOVEFILE_REPLACE_EXISTING,
        )
    } == 0
    {
        let error = std::io::Error::last_os_error();
        let _ = fs::remove_file(temp);
        return Err(error);
    }
    Ok(())
}

#[derive(Clone, Default)]
pub struct Usage {
    pub cpu: u64,
    pub net: Option<u64>,
}

pub struct History {
    days: BTreeMap<u32, HashMap<String, Usage>>,
    last_write: Instant,
    dirty: bool,
}

impl History {
    pub fn load() -> Self {
        let mut days: BTreeMap<u32, HashMap<String, Usage>> = BTreeMap::new();
        if let Ok(text) = fs::read_to_string(local_dir().join("usage.tsv")) {
            for line in text.lines() {
                let mut fields = line.splitn(4, '\t');
                if let (Some(day), Some(cpu), Some(net), Some(name)) =
                    (fields.next(), fields.next(), fields.next(), fields.next())
                {
                    if let (Ok(day), Ok(cpu)) = (day.parse(), cpu.parse()) {
                        days.entry(day).or_default().insert(
                            name.to_owned(),
                            Usage {
                                cpu,
                                net: net.parse().ok(),
                            },
                        );
                    }
                }
            }
        }
        let mut history = Self {
            days,
            last_write: Instant::now(),
            dirty: false,
        };
        history.prune();
        history
    }

    pub fn record(&mut self, snapshot: &Snapshot, traffic: &Interval) {
        self.prune();
        let day = self.days.entry(day_number()).or_default();
        for group in &snapshot.groups {
            let cpu = group.procs.iter().map(|p| p.cpu_delta).sum::<u64>();
            let net = group
                .procs
                .iter()
                .filter_map(|p| traffic.for_pid(p.pid).net_bytes)
                .reduce(u64::saturating_add);
            if cpu == 0 && net.unwrap_or(0) == 0 {
                continue;
            }
            let name = group.title.replace(['\t', '\n', '\r'], " ");
            let usage = day.entry(name).or_default();
            usage.cpu = usage.cpu.saturating_add(cpu);
            if let Some(net) = net {
                usage.net = Some(usage.net.unwrap_or(0).saturating_add(net));
            }
            self.dirty = true;
        }
        if self.last_write.elapsed() >= Duration::from_secs(30) {
            let _ = self.save();
        }
    }

    pub fn totals(&self) -> HashMap<&str, Usage> {
        let mut totals: HashMap<&str, Usage> = HashMap::new();
        for day in self.days.values() {
            for (name, value) in day {
                let usage = totals.entry(name).or_default();
                usage.cpu = usage.cpu.saturating_add(value.cpu);
                if let Some(net) = value.net {
                    usage.net = Some(usage.net.unwrap_or(0).saturating_add(net));
                }
            }
        }
        totals
    }

    pub fn clear(&mut self) -> std::io::Result<()> {
        write_local("usage.tsv", "")?;
        self.days.clear();
        self.dirty = false;
        Ok(())
    }

    fn prune(&mut self) {
        let cutoff = day_number().saturating_sub(29);
        self.days.retain(|day, _| *day >= cutoff);
    }

    pub fn save(&mut self) -> std::io::Result<()> {
        if self.dirty {
            let mut text = String::new();
            use std::fmt::Write;
            for (day, rows) in &self.days {
                for (name, usage) in rows {
                    let net = usage.net.map(|value| value.to_string()).unwrap_or_default();
                    let _ = writeln!(text, "{day}\t{}\t{net}\t{name}", usage.cpu);
                }
            }
            write_local("usage.tsv", &text)?;
            self.dirty = false;
        }
        self.last_write = Instant::now();
        Ok(())
    }
}

fn day_number() -> u32 {
    let mut local = SYSTEMTIME::default();
    let mut filetime = FILETIME::default();
    unsafe {
        GetLocalTime(&mut local);
        windows_sys::Win32::System::Time::SystemTimeToFileTime(&local, &mut filetime);
    }
    let ticks = ((filetime.dwHighDateTime as u64) << 32) | filetime.dwLowDateTime as u64;
    (ticks / 864_000_000_000) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_registration_is_opt_in_and_survives_refresh() {
        let path = wide(&format!(r"Software\RamControlTest-{}", std::process::id()));
        let mut root = null_mut();
        let mut created = 0;
        unsafe {
            assert_eq!(
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    path.as_ptr(),
                    0,
                    null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_ALL_ACCESS,
                    null(),
                    &mut root,
                    &mut created,
                ),
                ERROR_SUCCESS
            );
        }
        let key = RegistryKey(root);
        assert_eq!(created, REG_CREATED_NEW_KEY);
        let exe = r"C:\Program Files\RAM Control\RAM Control.exe";
        let load = || {
            let mut rows = run_entries(key.0, RUN, "Run");
            add_ram_control(&mut rows, key.0, exe);
            assert_eq!(rows.len(), 1);
            rows.pop().unwrap()
        };
        let row = load();
        assert!(!row.enabled);
        assert!(RegistryKey::open(key.0, RUN, KEY_READ).is_none());
        set_startup(&row, true).unwrap();
        assert_eq!(
            registry_text(key.0, RUN, "RAM Control").unwrap(),
            format!(r#""{exe}""#)
        );
        assert!(load().enabled);
        set_startup(&load(), false).unwrap();
        assert!(!load().enabled);
        set_startup(&load(), true).unwrap();
        assert!(load().enabled);
        let mut rows = run_entries(key.0, RUN, "Run");
        add_ram_control(&mut rows, key.0, r"D:\Tools\RAM Control.exe");
        assert_eq!(rows.len(), 2);
        assert_ne!(rows[0].item, rows[1].item);
        assert!(!rows[1].enabled);
        drop(key);
        assert_eq!(
            unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, path.as_ptr()) },
            ERROR_SUCCESS
        );
    }
}
