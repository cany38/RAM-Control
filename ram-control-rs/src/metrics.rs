use std::collections::{BTreeMap, HashMap};
use std::ptr::{null, null_mut};
use std::time::Instant;

use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::NetworkManagement::IpHelper::*;
use windows_sys::Win32::System::Performance::*;
use windows_sys::Win32::System::SystemInformation::{
    GetPhysicallyInstalledSystemMemory, GetSystemFirmwareTable,
};
use windows_sys::Win32::System::Threading::GetSystemTimes;

use crate::data::wide;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DeviceKind {
    Disk,
    Network,
    Gpu,
}

pub struct Device {
    pub key: String,
    pub name: String,
    pub detail: String,
    pub kind: DeviceKind,
    pub percent: Option<f64>,
    pub input: Option<f64>,
    pub output: Option<f64>,
    pub activity: Option<f64>,
    pub capacity: Option<f64>,
}

#[derive(Default)]
pub struct Sample {
    pub cpu: Option<f64>,
    pub cpu_mhz: Option<f64>,
    pub disk: Option<f64>,
    pub network: Option<f64>,
    pub gpu: Option<f64>,
    pub installed: u64,
    pub devices: Vec<Device>,
    pub gpu_processes: Option<HashMap<u32, f64>>,
}

pub struct Sampler {
    query: PDH_HQUERY,
    speed: PDH_HCOUNTER,
    disk: PDH_HCOUNTER,
    read: PDH_HCOUNTER,
    write: PDH_HCOUNTER,
    load: PDH_HCOUNTER,
    gpu: PDH_HCOUNTER,
    gpu_memory: PDH_HCOUNTER,
    array: Vec<u64>,
    cpu: Option<(u64, u64)>,
    net: HashMap<u64, (u64, u64)>,
    stamp: Instant,
    installed: u64,
    gpu_names: BTreeMap<String, (String, Option<f64>)>,
    disk_names: HashMap<String, (String, String)>,
}

#[derive(Default)]
pub struct MemoryHardware {
    pub slots: usize,
    pub installed: usize,
    pub kind: &'static str,
    pub form: &'static str,
    pub speed: u32,
}

impl MemoryHardware {
    pub fn read() -> Self {
        let provider = u32::from_be_bytes(*b"RSMB");
        let size = unsafe { GetSystemFirmwareTable(provider, 0, null_mut(), 0) };
        if !(8..=1_048_576).contains(&size) {
            return Self::default();
        }
        let mut table = vec![0u8; size as usize];
        let returned =
            unsafe { GetSystemFirmwareTable(provider, 0, table.as_mut_ptr().cast(), size) };
        if returned < 8 || returned > size {
            return Self::default();
        }
        Self::parse(&table[8..returned as usize])
    }

    fn parse(mut table: &[u8]) -> Self {
        let mut hardware = Self::default();
        while let Some(header) = table.get(..4) {
            let len = header[1] as usize;
            if len < 4 || header[0] == 127 {
                break;
            }
            let Some(data) = table.get(..len) else { break };
            if header[0] == 17 && len >= 21 {
                hardware.slots += 1;
                let size = u16::from_le_bytes([data[12], data[13]]);
                if size != 0 {
                    hardware.installed += 1;
                    hardware.kind = match data[18] {
                        24 => "DDR3",
                        26 => "DDR4",
                        30 => "LPDDR4",
                        34 => "DDR5",
                        35 => "LPDDR5",
                        _ => hardware.kind,
                    };
                    hardware.form = match data[14] {
                        5 => "Chip",
                        9 => "DIMM",
                        13 => "SODIMM",
                        16 => "Chip",
                        _ => hardware.form,
                    };
                    let word = |at| {
                        data.get(at..at + 2)
                            .and_then(|b| b.try_into().ok())
                            .map(u16::from_le_bytes)
                            .unwrap_or(0)
                    };
                    let configured = word(32);
                    let speed = match configured {
                        0 => word(21) as u32,
                        u16::MAX => data
                            .get(88..92)
                            .and_then(|b| b.try_into().ok())
                            .map(u32::from_le_bytes)
                            .unwrap_or(0),
                        value => value as u32,
                    };
                    if speed > 0 && speed != u16::MAX as u32 {
                        hardware.speed = if hardware.speed == 0 {
                            speed
                        } else {
                            hardware.speed.min(speed)
                        };
                    }
                }
            }
            let Some(end) = table[len..].windows(2).position(|pair| pair == [0, 0]) else {
                break;
            };
            table = &table[len + end + 2..];
        }
        hardware
    }
}

impl Sampler {
    pub fn new() -> Self {
        let mut query = null_mut();
        let mut installed = 0;
        unsafe {
            PdhOpenQueryW(null(), 0, &mut query);
            GetPhysicallyInstalledSystemMemory(&mut installed);
        }
        Self {
            query,
            speed: counter(query, r"\Processor Information(_Total)\Processor Frequency"),
            disk: counter(query, r"\PhysicalDisk(*)\% Idle Time"),
            read: counter(query, r"\PhysicalDisk(*)\Disk Read Bytes/sec"),
            write: counter(query, r"\PhysicalDisk(*)\Disk Write Bytes/sec"),
            load: counter(query, r"\PhysicalDisk(_Total)\% Idle Time"),
            gpu: counter(query, r"\GPU Engine(*)\Utilization Percentage"),
            gpu_memory: counter(query, r"\GPU Adapter Memory(*)\Dedicated Usage"),
            array: Vec::new(),
            cpu: None,
            net: HashMap::new(),
            stamp: Instant::now(),
            installed: installed * 1024,
            gpu_names: BTreeMap::new(),
            disk_names: HashMap::new(),
        }
    }

    pub fn sample(&mut self) -> Sample {
        let now = Instant::now();
        let elapsed = now.duration_since(self.stamp).as_secs_f64();
        self.stamp = now;
        let cpu = cpu_times().and_then(|(idle, total)| {
            let (last_idle, last_total) = self.cpu.replace((idle, total))?;
            let total = total.checked_sub(last_total)?;
            let idle = idle.checked_sub(last_idle)?;
            (total > 0).then(|| (1.0 - idle as f64 / total as f64).clamp(0.0, 1.0) * 100.0)
        });
        let mut sample = Sample {
            cpu,
            installed: self.installed,
            ..Sample::default()
        };
        if !self.query.is_null() && unsafe { PdhCollectQueryData(self.query) } == 0 {
            sample.cpu_mhz = value(self.speed);
            sample.disk = value(self.load).map(|idle| (100.0 - idle).clamp(0.0, 100.0));
            let disks = values(self.disk, &mut self.array);
            let read = values(self.read, &mut self.array);
            let write = values(self.write, &mut self.array);
            let disk_names: std::collections::BTreeSet<_> = disks
                .keys()
                .chain(read.keys())
                .chain(write.keys())
                .collect();
            for name in disk_names
                .into_iter()
                .filter(|name| name.as_str() != "_Total")
            {
                let (number, drives) = name.split_once(' ').unwrap_or((name, ""));
                let (model, medium) = self
                    .disk_names
                    .entry(number.to_owned())
                    .or_insert_with(|| disk_description(number));
                let label = if drives.is_empty() {
                    crate::i18n::format("Disk {}", &[number])
                } else {
                    crate::i18n::format("Disk {} ({})", &[number, drives])
                };
                sample.devices.push(Device {
                    key: format!("disk:{name}"),
                    name: label,
                    detail: if model.is_empty() {
                        medium.clone()
                    } else {
                        format!("{medium} · {model}")
                    },
                    kind: DeviceKind::Disk,
                    percent: disks.get(name).map(|idle| (100.0 - idle).clamp(0.0, 100.0)),
                    input: read.get(name).copied(),
                    output: write.get(name).copied(),
                    activity: None,
                    capacity: None,
                });
            }
            self.sample_gpu(&mut sample);
        }
        self.sample_interfaces(&mut sample, elapsed);
        sample.devices.sort_by_key(|d| d.kind);
        sample
    }

    fn sample_gpu(&mut self, sample: &mut Sample) {
        let engines = values(self.gpu, &mut self.array);
        if engines.is_empty() {
            return;
        }
        let mut totals: HashMap<&str, f64> = HashMap::new();
        let mut per_pid: HashMap<u32, f64> = HashMap::new();
        for (instance, pct) in &engines {
            let Some((pid, engine)) = instance
                .strip_prefix("pid_")
                .and_then(|name| name.split_once("_luid_"))
            else {
                continue;
            };
            let Some((adapter, _)) = engine.split_once("_eng_") else {
                continue;
            };
            if !self.gpu_names.contains_key(adapter) {
                self.gpu_names
                    .insert(adapter.into(), gpu_description(adapter).unwrap_or_default());
            }
            if self.gpu_names[adapter].0 == "Microsoft Basic Render Driver" {
                continue;
            }
            *totals.entry(engine).or_default() += pct;
            if let Ok(pid) = pid.parse() {
                let max = per_pid.entry(pid).or_default();
                *max = max.max(*pct);
            }
        }
        let mut adapters: BTreeMap<&str, f64> = BTreeMap::new();
        for (engine, pct) in totals {
            let Some((adapter, _)) = engine.split_once("_eng_") else {
                continue;
            };
            let max = adapters.entry(adapter).or_default();
            *max = max.max(pct.min(100.0));
        }
        if adapters.is_empty() {
            return;
        }
        let memory = values(self.gpu_memory, &mut self.array);
        let mut adapters: Vec<_> = adapters.into_iter().collect();
        adapters.sort_by(|(a, _), (b, _)| {
            self.gpu_names[*b]
                .1
                .unwrap_or(0.0)
                .total_cmp(&self.gpu_names[*a].1.unwrap_or(0.0))
        });
        for (index, (adapter, pct)) in adapters.into_iter().enumerate() {
            let (detail, capacity) = &self.gpu_names[adapter];
            sample.devices.push(Device {
                key: format!("gpu:{adapter}"),
                name: format!("GPU {index}"),
                detail: detail.clone(),
                kind: DeviceKind::Gpu,
                percent: Some(pct),
                input: None,
                output: None,
                activity: memory.get(&format!("luid_{adapter}")).copied(),
                capacity: *capacity,
            });
        }
        sample.gpu = sample
            .devices
            .iter()
            .filter(|d| d.kind == DeviceKind::Gpu)
            .filter_map(|d| d.percent)
            .reduce(f64::max);
        sample.gpu_processes = Some(per_pid);
    }

    fn sample_interfaces(&mut self, sample: &mut Sample, elapsed: f64) {
        let mut table = null_mut();
        if unsafe { GetIfTable2(&mut table) } != 0 || table.is_null() {
            return;
        }
        let mut current = HashMap::new();
        unsafe {
            let rows = std::slice::from_raw_parts(
                std::ptr::addr_of!((*table).Table).cast::<MIB_IF_ROW2>(),
                (*table).NumEntries as usize,
            );
            for row in rows {
                if row.OperStatus != 1 || !matches!(row.Type, 6 | 71) {
                    continue;
                }
                let hardware = row.InterfaceAndOperStatusFlags._bitfield & 1 != 0;
                if !hardware {
                    continue;
                }
                let id = row.InterfaceLuid.Value;
                current.insert(id, (row.InOctets, row.OutOctets));
                let input = self
                    .net
                    .get(&id)
                    .and_then(|prev| rate(row.InOctets, prev.0, elapsed));
                let output = self
                    .net
                    .get(&id)
                    .and_then(|prev| rate(row.OutOctets, prev.1, elapsed));
                let utilization = |bytes: Option<f64>, speed| {
                    bytes
                        .filter(|_| speed > 0 && speed != u64::MAX)
                        .map(|bytes| (bytes * 800.0 / speed as f64).min(100.0))
                };
                let percent = utilization(input, row.ReceiveLinkSpeed)
                    .into_iter()
                    .chain(utilization(output, row.TransmitLinkSpeed))
                    .reduce(f64::max);
                sample.network = sample.network.into_iter().chain(percent).reduce(f64::max);
                sample.devices.push(Device {
                    key: format!("net:{id}"),
                    name: from_utf16(&row.Alias),
                    detail: from_utf16(&row.Description),
                    kind: DeviceKind::Network,
                    percent,
                    input,
                    output,
                    activity: None,
                    capacity: None,
                });
            }
            FreeMibTable(table.cast());
        }
        self.net = current;
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        if !self.query.is_null() {
            unsafe { PdhCloseQuery(self.query) };
        }
    }
}

pub fn rate(current: u64, previous: u64, elapsed: f64) -> Option<f64> {
    if elapsed <= 0.0 || !elapsed.is_finite() {
        return None;
    }
    Some(current.checked_sub(previous)? as f64 / elapsed)
}

fn cpu_times() -> Option<(u64, u64)> {
    let (mut idle, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
        return None;
    }
    let ticks =
        |value: FILETIME| ((value.dwHighDateTime as u64) << 32) | value.dwLowDateTime as u64;
    Some((ticks(idle), ticks(kernel) + ticks(user)))
}

fn counter(query: PDH_HQUERY, path: &str) -> PDH_HCOUNTER {
    let mut counter = null_mut();
    if !query.is_null() {
        unsafe { PdhAddEnglishCounterW(query, wide(path).as_ptr(), 0, &mut counter) };
    }
    counter
}

fn value(counter: PDH_HCOUNTER) -> Option<f64> {
    let mut value = PDH_FMT_COUNTERVALUE::default();
    if counter.is_null()
        || unsafe { PdhGetFormattedCounterValue(counter, PDH_FMT_DOUBLE, null_mut(), &mut value) }
            != 0
    {
        return None;
    }
    formatted(value)
}

fn formatted(value: PDH_FMT_COUNTERVALUE) -> Option<f64> {
    matches!(value.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA)
        .then(|| unsafe { value.Anonymous.doubleValue })
        .filter(|value| value.is_finite())
}

fn values(counter: PDH_HCOUNTER, buffer: &mut Vec<u64>) -> HashMap<String, f64> {
    let mut entries = HashMap::new();
    if counter.is_null() {
        return entries;
    }
    loop {
        let mut size = (buffer.len() * size_of::<u64>()) as u32;
        let mut count = 0;
        let ptr = if buffer.is_empty() {
            null_mut()
        } else {
            buffer.as_mut_ptr().cast()
        };
        match unsafe {
            PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, ptr)
        } {
            PDH_MORE_DATA if (size as usize).div_ceil(8) > buffer.len() => {
                buffer.resize((size as usize).div_ceil(8), 0)
            }
            0 if count > 0 => {
                for item in unsafe { std::slice::from_raw_parts(ptr, count as usize) } {
                    if let Some(value) = formatted(item.FmtValue) {
                        entries.insert(unsafe { wide_ptr(item.szName) }, value);
                    }
                }
                break;
            }
            _ => break,
        }
    }
    entries
}

fn from_utf16(value: &[u16]) -> String {
    String::from_utf16_lossy(value.split(|&v| v == 0).next().unwrap_or(&[]))
}

pub unsafe fn wide_ptr(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0;
    unsafe {
        while *ptr.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
    }
}

fn gpu_description(adapter: &str) -> Option<(String, Option<f64>)> {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_QWORD};

    let (luid, _) = adapter.split_once("_phys_")?;
    let (high, low) = luid.split_once('_')?;
    let high = u32::from_str_radix(high.strip_prefix("0x")?, 16).ok()?;
    let low = u32::from_str_radix(low.strip_prefix("0x")?, 16).ok()?;
    let luid = ((high as u64) << 32) | low as u64;
    let root = r"SOFTWARE\Microsoft\DirectX";
    for subkey in crate::system_pages::registry_keys(HKEY_LOCAL_MACHINE, root) {
        let key = format!(r"{root}\{subkey}");
        let data = crate::system_pages::registry_bytes(
            HKEY_LOCAL_MACHINE,
            &key,
            "AdapterLuid",
            RRF_RT_REG_QWORD,
        );
        if data.as_deref() == Some(&luid.to_le_bytes()) {
            let name = crate::system_pages::registry_text(HKEY_LOCAL_MACHINE, &key, "Description")?;
            let memory = crate::system_pages::registry_bytes(
                HKEY_LOCAL_MACHINE,
                &key,
                "DedicatedVideoMemory",
                RRF_RT_REG_QWORD,
            )
            .and_then(|bytes| bytes.try_into().ok().map(u64::from_le_bytes))
            .map(|bytes| bytes as f64);
            return Some((name, memory));
        }
    }
    None
}

fn disk_description(number: &str) -> (String, String) {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        BusTypeNvme, BusTypeSata, BusTypeUsb, CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE,
        OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::*;

    if number.parse::<u32>().is_err() {
        return (String::new(), "Physical disk".into());
    }
    let path = wide(&format!(r"\\.\PhysicalDrive{number}"));
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            0,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return (String::new(), "Physical disk".into());
    }
    let mut buffer = [0u64; 256];
    let mut returned = 0;
    let mut query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&query as *const STORAGE_PROPERTY_QUERY).cast(),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            &mut returned,
            null_mut(),
        )
    };
    let (mut model, mut bus) = (String::new(), "");
    if ok != 0 && returned as usize >= size_of::<STORAGE_DEVICE_DESCRIPTOR>() {
        let descriptor = unsafe { &*buffer.as_ptr().cast::<STORAGE_DEVICE_DESCRIPTOR>() };
        let data =
            unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), returned as usize) };
        if let Some(product) = data
            .get(descriptor.ProductIdOffset as usize..)
            .filter(|_| descriptor.ProductIdOffset != 0)
        {
            model = String::from_utf8_lossy(product.split(|&v| v == 0).next().unwrap_or(&[]))
                .trim()
                .to_owned();
        }
        bus = if descriptor.BusType == BusTypeNvme {
            "NVMe"
        } else if descriptor.BusType == BusTypeSata {
            "SATA"
        } else if descriptor.BusType == BusTypeUsb {
            "USB"
        } else {
            ""
        };
    }
    query.PropertyId = StorageDeviceSeekPenaltyProperty;
    let mut seek = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
    let has_seek = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&query as *const STORAGE_PROPERTY_QUERY).cast(),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            (&mut seek as *mut DEVICE_SEEK_PENALTY_DESCRIPTOR).cast(),
            size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32,
            &mut returned,
            null_mut(),
        )
    } != 0;
    unsafe { CloseHandle(handle) };
    let medium = if bus == "NVMe" || has_seek && seek.IncursSeekPenalty == 0 {
        "SSD"
    } else if has_seek {
        "HDD"
    } else {
        "Physical disk"
    };
    (
        model,
        if bus.is_empty() {
            medium.into()
        } else {
            format!("{medium} ({bus})")
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One Type 17 structure followed by an empty string area.
    fn memory_module(length: usize, form: u8, kind: u8, rated: u16, configured: u16) -> Vec<u8> {
        let mut table = vec![0u8; length + 2];
        table[0] = 17;
        table[1] = length as u8;
        table[12..14].copy_from_slice(&16384u16.to_le_bytes());
        table[14] = form;
        table[18] = kind;
        table[21..23].copy_from_slice(&rated.to_le_bytes());
        if length >= 34 {
            table[32..34].copy_from_slice(&configured.to_le_bytes());
        }
        table
    }

    #[test]
    fn smbios_reports_shape_and_configured_speed() {
        let hardware = MemoryHardware::parse(&memory_module(40, 13, 34, 5600, 4800));
        assert_eq!(hardware.slots, 1);
        assert_eq!(hardware.installed, 1);
        assert_eq!(hardware.kind, "DDR5");
        assert_eq!(hardware.form, "SODIMM");
        assert_eq!(hardware.speed, 4800);
    }

    #[test]
    fn smbios_falls_back_to_rated_then_extended_speed() {
        let rated = MemoryHardware::parse(&memory_module(40, 9, 26, 3200, 0));
        assert_eq!(rated.kind, "DDR4");
        assert_eq!(rated.form, "DIMM");
        assert_eq!(rated.speed, 3200);

        let mut extended = memory_module(92, 9, 34, 5600, u16::MAX);
        extended[88..92].copy_from_slice(&6000u32.to_le_bytes());
        assert_eq!(MemoryHardware::parse(&extended).speed, 6000);
    }
}

pub fn byte_rate(value: Option<f64>) -> String {
    value.map_or(crate::i18n::localize("n/a").into(), |value| {
        crate::i18n::format("{} MB/s", &[&crate::data::fmt1(value / 1_000_000.0)])
    })
}

pub fn net_rate(value: Option<f64>) -> String {
    value.map_or(crate::i18n::localize("n/a").into(), |value| {
        crate::i18n::format("{} Mb/s", &[&crate::data::fmt1(value * 8.0 / 1_000_000.0)])
    })
}

pub fn percent(value: Option<f64>) -> String {
    value.map_or(crate::i18n::localize("n/a").into(), |value| {
        format!("{}%", crate::data::fmt0(value))
    })
}
