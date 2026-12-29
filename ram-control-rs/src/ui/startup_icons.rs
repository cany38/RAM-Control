use super::*;
use crate::system_pages::Startup;
use windows_sys::Win32::Storage::Packaging::Appx::{
    ClosePackageInfo, GetPackageApplicationIds, GetPackagesByPackageFamily,
    OpenPackageInfoByFullName,
};
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows_sys::Win32::UI::Shell::{
    SHFILEINFOW, SHGFI_ICON, SHGFI_PIDL, SHGetFileInfoW, SHParseDisplayName,
};

struct Icon(isize);

impl Drop for Icon {
    fn drop(&mut self) {
        unsafe { DestroyIcon(self.0 as HICON) };
    }
}

#[derive(Default)]
pub(super) struct StartupIcons {
    icons: HashMap<String, Icon>,
    pending: Option<Receiver<(String, Option<Icon>)>>,
}

impl StartupIcons {
    pub fn get(&self, id: &str) -> Option<HICON> {
        self.icons.get(id).map(|icon| icon.0 as HICON)
    }

    pub fn load(&mut self, rows: &[Startup]) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.icons
            .retain(|id, _| rows.iter().any(|row| &row.id == id));
        let entries: Vec<_> = rows
            .iter()
            .map(|row| (row.id.clone(), row.file.clone(), row.package.clone()))
            .collect();
        // Shell extensions can block. Keep them off the window thread.
        thread::spawn(move || {
            if unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) } < 0 {
                return;
            }
            for (id, file, package) in entries {
                let icon = if let Some((family, task)) = package {
                    package_icon(&family, &task)
                } else {
                    file.as_deref().and_then(file_icon)
                };
                if tx
                    .send((id, icon.map(|handle| Icon(handle as isize))))
                    .is_err()
                {
                    break;
                }
            }
            unsafe { CoUninitialize() };
        });
    }

    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.pending else {
            return false;
        };
        let mut changed = false;
        loop {
            match rx.try_recv() {
                Ok((id, Some(icon))) => {
                    self.icons.insert(id, icon);
                    changed = true;
                }
                Ok((id, None)) => changed |= self.icons.remove(&id).is_some(),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending = None;
                    break;
                }
            }
        }
        changed
    }
}

fn file_icon(path: &str) -> Option<HICON> {
    let file = std::path::Path::new(path);
    if path.starts_with(r"\\") || !file.is_file() {
        return None;
    }
    if file
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        && let Some(icon) = extract_icon(path)
    {
        return Some(icon);
    }
    let path = data::wide(path);
    unsafe { shell_icon(path.as_ptr(), SHGFI_ICON) }
}

fn package_icon(family: &str, task: &str) -> Option<HICON> {
    let ids = application_ids(family);
    let id = select_application(&ids, family, task)?;
    let path = data::wide(&format!(r"shell:AppsFolder\{id}"));
    let mut pidl = null_mut();
    unsafe {
        if SHParseDisplayName(path.as_ptr(), null_mut(), &mut pidl, 0, null_mut()) < 0 {
            return None;
        }
        let icon = shell_icon(pidl.cast(), SHGFI_ICON | SHGFI_PIDL);
        CoTaskMemFree(pidl.cast());
        icon
    }
}

unsafe fn shell_icon(item: *const u16, flags: u32) -> Option<HICON> {
    let mut info = SHFILEINFOW::default();
    let ok = unsafe { SHGetFileInfoW(item, 0, &mut info, size_of::<SHFILEINFOW>() as u32, flags) };
    (ok != 0 && !info.hIcon.is_null()).then_some(info.hIcon)
}

fn select_application<'a>(ids: &'a [String], family: &str, task: &str) -> Option<&'a str> {
    let package = family.rsplit_once('_')?.0;
    let task = task.strip_suffix("StartupId").unwrap_or(task);
    // One package can register separate startup tasks for several apps.
    for name in [task, package, "App"] {
        if let Some(id) = ids.iter().find(|id| {
            id.split_once('!')
                .is_some_and(|(_, app)| app.eq_ignore_ascii_case(name))
        }) {
            return Some(id);
        }
    }
    ids.first().map(String::as_str)
}

fn application_ids(family: &str) -> Vec<String> {
    let family = data::wide(family);
    let mut count = 0;
    let mut len = 0;
    let mut ids = Vec::new();
    unsafe {
        let status = GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            null_mut(),
            &mut len,
            null_mut(),
        );
        if status != ERROR_INSUFFICIENT_BUFFER || count == 0 {
            return ids;
        }
        let mut names = vec![null_mut(); count as usize];
        let mut buffer = vec![0u16; len as usize];
        if GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            names.as_mut_ptr(),
            &mut len,
            buffer.as_mut_ptr(),
        ) != 0
        {
            return ids;
        }
        for name in names.into_iter().take(count as usize) {
            let mut info = null_mut();
            if OpenPackageInfoByFullName(name, 0, &mut info) != 0 {
                continue;
            }
            let mut size = 0;
            let mut apps = 0;
            let status = GetPackageApplicationIds(info, &mut size, null_mut(), &mut apps);
            // The buffer starts with an array of pointers followed by UTF-16 strings.
            let mut data = vec![null::<u16>(); (size as usize).div_ceil(size_of::<*const u16>())];
            if status == ERROR_INSUFFICIENT_BUFFER
                && GetPackageApplicationIds(info, &mut size, data.as_mut_ptr().cast(), &mut apps)
                    == 0
            {
                for &ptr in data.iter().take(apps as usize) {
                    ids.push(metrics::wide_ptr(ptr));
                }
            }
            ClosePackageInfo(info);
        }
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_uses_the_shell_for_files_without_embedded_icons() {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), r"\Cargo.toml");
        assert!(unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) } >= 0);
        let icon = file_icon(file).map(|handle| Icon(handle as isize));
        unsafe { CoUninitialize() };
        assert!(icon.is_some());
        assert!(file_icon("").is_none());
    }

    #[test]
    fn startup_task_selects_its_own_app_in_a_shared_package() {
        let ids = ["Suite_pub!People".into(), "Suite_pub!Calendar".into()];
        assert_eq!(
            select_application(&ids, "Suite_pub", "CalendarStartupId"),
            Some("Suite_pub!Calendar")
        );
        let ids = ["Chat_pub!Helper".into(), "Chat_pub!Chat".into()];
        assert_eq!(
            select_application(&ids, "Chat_pub", "SignIn"),
            Some("Chat_pub!Chat")
        );
        assert_eq!(select_application(&[], "Chat_pub", "SignIn"), None);
    }
}
