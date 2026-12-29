# RAM Control project notes

This file holds the architecture, runtime details, local file layout and build steps for contributors and coding agents.

## Architecture and memory budget

RAM Control is a single native Windows executable written in Rust (edition 2024) with one dependency, `windows-sys` (plus its `windows-link` helper in `Cargo.lock`). The release profile uses `opt-level = "z"`, full LTO, a single codegen unit, `panic = "abort"` and symbol stripping. The original build measured 12.7 MB of working set and 14.4 MB of private commit.

The UI is rendered directly with double buffered GDI on a per monitor DPI aware Win32 window (`RamControlNative`). Process snapshots come from `NtQuerySystemInformation`, performance counters from PDH, memory hardware details (DDR type, form factor, MT/s speed and slot usage) from SMBIOS firmware tables (`GetSystemFirmwareTable`), disk bus and medium detection (NVMe, SATA, USB, SSD, HDD) from `DeviceIoControl`, services from the Service Control Manager and per process network traffic from kernel ETW sessions.

## Repository layout

- `RAM Control.exe` is the prebuilt standalone Windows executable.
- `ram-control-rs/Cargo.toml` and `Cargo.lock` define the `ram-control` crate and its `windows-sys` features.
- `ram-control-rs/build.rs` compiles `assets/app.ico`, Win32 version metadata and the Run new task dialog template directly into a `.res` file with no external build crate.
- `ram-control-rs/src/main.rs` handles single instance locking (`Local\RamControlNativeInstance`), window placement restore, the Win32 message loop, elevation relaunch (`--wait-pid`), diagnostic ETW probing (`--probe-trace <file>`) and the panic hook.
- `ram-control-rs/src/data.rs` collects process snapshots, classifies processes (`Critical`, `SelfApp`, `System`, `Windows`, `Normal`), reads file descriptions and publishers, formats English numbers and implements the two step close flow.
- `ram-control-rs/src/metrics.rs` samples CPU, PDH counters, GPUs, disks, network adapters and SMBIOS memory hardware tables.
- `ram-control-rs/src/trace.rs` manages per session ETW kernel tracing (`RamControl-<purpose>-<session>`) for disk and network bytes by PID.
- `ram-control-rs/src/system_pages.rs` implements Users (`WTS`), Services (`OpenSCManagerW`), Startup apps (registry and Startup folder), BIOS boot time (`FwPOSTTime`), atomic file writes and 30 day local App history.
- `ram-control-rs/src/i18n.rs` holds the 15 UI languages keyed by English source strings.
- `ram-control-rs/src/draw.rs` wraps GDI backbuffer drawing, fonts, clipping and shapes.
- `ram-control-rs/src/ui/` contains the workspace state and views (`mod.rs`, `pages.rs`, `performance.rs`, `detail.rs`, `table.rs`, `top.rs`, `overlay.rs`).

## Behavior details

### Memory and commit

Memory shows active private working set held in RAM. Commit shows total private memory reserved by a program, including memory paged out to the page file. Both metrics appear side by side in the Processes table, the 5 minute strip above the table and the 60 second Memory chart on the Performance page.

### Safe task closing

Critical Windows processes keep their close controls locked. System processes running outside the current user token require explicit confirmation through a checkbox. Regular apps receive `WM_CLOSE` first so unsaved work prompts can appear. If a window stays open, a second close attempt within the force window offers `TerminateProcess`.

### Startup apps

RAM Control appears first even before it has a Windows startup entry. Choosing Enable registers the current executable under the user's `Run` key. Subsequent changes use `StartupApproved` like other desktop apps. The icon worker asks the Windows shell for shortcut and package icons and passes the handles back to the window thread.

### Disk and network elevation

Per process disk speed reads process I/O counters and works without administrator rights, except on protected system processes. Total network speed always appears in the Network column header and on the Performance tab. Windows limits kernel ETW per process network tracing to elevated processes, so clicking `Restart as administrator` triggers UAC, launches an elevated instance with `--wait-pid` and closes the non elevated instance once accepted.

### Localization

English source strings live directly in the Rust modules and pass through `i18n::localize` with zero lookup when `Lang::En` is active. English and Turkish are translated in full. German, French, Spanish, Italian, Portuguese, Russian, Dutch, Polish, Ukrainian, Arabic, Chinese, Japanese and Korean translate the main navigation, column headers, buttons and context menus and fall back to English for longer tooltips and explanations.

## Local files and privacy

RAM Control makes zero network requests, sends no telemetry and has no auto updater. Persisted files live in `%LOCALAPPDATA%\RamControl` and are written atomically through temporary files and `MoveFileExW`.

- `settings.txt` stores refresh interval (`1000`, `2000` or `4000` ms), default start page index, sidebar collapse flag and always on top flag.
- `filter.txt` stores the last selected process filter (`all`, `apps` or `system`).
- `lang.txt` stores the selected language code (`en`, `tr`, `de`, etc.).
- `window.txt` stores maximized state and window rectangle, validated against active monitor work areas on launch.
- `usage.tsv` stores daily per app CPU and network totals for the last 30 days.
- `error.log` appends panic output if a panic happens.

Set `RAM_CONTROL_DATA` to redirect all persisted files to a custom directory (used for tests and clean screenshot captures).

## Build and release checks

Run unit tests and build the release binary from `ram-control-rs`.

```powershell
cd ram-control-rs
cargo test
```

To prevent local user paths from leaking into release binaries, pass `--remap-path-prefix` with `CARGO_ENCODED_RUSTFLAGS`.

```powershell
$root = (Resolve-Path "..").Path
$sep = [char]0x1f
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$root=/src$sep--remap-path-prefix=$env:USERPROFILE=/user"
cargo build --release
Copy-Item -Force target\release\ram-control.exe "..\RAM Control.exe"
```

After rebuilding, check `RAM Control.exe` for accidental local usernames or hostnames before publishing a GitHub release asset.

## Known limits

- The prebuilt executable is not code signed, so Windows SmartScreen may warn on first launch (choose More info, then Run anyway).
- Per process network rates require elevation because Windows denies kernel ETW network sessions to standard accounts.
- Packaged Microsoft Store startup entries cannot be toggled inline and open Windows Settings instead.
- App history only records activity while RAM Control is running.
- Process descriptions and Windows service display names come from the host OS locale, so non English Windows installations display localized OS strings for built in system binaries and services.

## License

MIT + NO CLAUDE License (`MITNC-1.0`). See [LICENSE](LICENSE).
