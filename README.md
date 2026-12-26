# RAM Control

RAM Control is a native Windows task manager and memory monitor written in Rust. Windows 11 Task Manager routinely climbs to 150 to 500 MB of RAM on a busy machine. RAM Control sits around 13 to 15 MB while running live (measured at 12.7 MB working set and 14.4 MB private commit) and compiles down to a single 649 KB executable.

It talks straight to Win32, GDI, PDH, ETW, SMBIOS and the Service Control Manager through one Rust dependency, `windows-sys`. There is no Electron, no WebView2, no Python runtime and no installer.

## Download

<p>
  <a href="https://github.com/cany38/RAM-Control/releases/latest/download/RAM-Control.exe"><img src="docs/assets/download-windows.svg" alt="Download RAM Control for Windows" height="44" /></a>
</p>

Download `RAM-Control.exe` and double click it. You can also grab `RAM Control.exe` directly from this repository. Everything runs out of that single file with no setup or background services.

## Screenshots

All screenshots were captured from the live Windows app using the System filter and hardware performance views so no personal apps or user accounts appear.

![Processes view with live memory and commit strip](docs/screenshots/01-processes.png)

![Performance view showing 60 second memory and commit graph](docs/screenshots/02-performance-memory.png)

![Performance view showing CPU usage and system counters](docs/screenshots/03-performance-cpu.png)

![Performance view showing NVMe disk activity and transfer rates](docs/screenshots/04-performance-disk.png)

![Settings and language selector](docs/screenshots/05-settings.png)

## Why it stays small

Most modern desktop monitors ship a browser engine or a scripting runtime just to draw a table and a few line charts. RAM Control draws its own double buffered GDI interface directly in Rust, queries `NtQuerySystemInformation` for process snapshots and compiles with size optimization and LTO enabled. The entire `Cargo.lock` contains only `windows-sys` and `windows-link`.

## What it does

- Processes view with expandable app groups, icons, live search by name, publisher or PID, and `All`, `Apps` and `System` filters. Every column (CPU, Memory, Commit, Disk, Network and GPU) is sortable.
- Memory and Commit shown side by side. Memory tracks active RAM in the working set while Commit tracks total private memory reserved by an app, including what spilled into the page file. A live 5 minute strip sits above the process list so spikes stay visible while you browse.
- Safe task closing. Critical Windows processes keep their close button locked, system processes ask for confirmation and regular apps get a clean close request before forced termination is offered.
- Performance view with 60 second charts for CPU, Memory (RAM and Commit plotted together), physical disks with NVMe/SATA/USB detection, network adapters and GPUs. Memory details read DDR type, form factor, MT/s speed and occupied slots directly from SMBIOS firmware tables, and a compact Memory overview panel is one click away.
- Details, Services, Startup apps, Users and App history pages. Services can be started, stopped and restarted in place. Startup apps shows last BIOS time and toggles standard registry and startup folder entries. App history keeps a 30 day local log recorded while RAM Control is open.
- Right click menus across tables and the search box for ending tasks, inspecting process details, copying paths, opening file properties and revealing executables in Explorer.
- Single instance behavior and remembered layout. Launching a second copy brings the open window to the front, and closing saves window size, monitor position, maximized state and the active filter.
- 15 interface languages under Settings. English is the default, English and Turkish are translated in full, and German, French, Spanish, Italian, Portuguese, Russian, Dutch, Polish, Ukrainian, Arabic, Chinese, Japanese and Korean cover the main interface chrome.

## Disk and network monitoring

Per process disk speed works under a standard user account through process I/O counters. Total machine network speed always appears in the Network column header and on the Performance tab. Windows restricts per process network tracing to elevated sessions, so clicking `Restart as administrator` relaunches RAM Control with UAC approval and turns on kernel ETW tracing for per app network rates and protected system processes.

## Privacy and local files

RAM Control makes zero network connections, sends no telemetry and has no background updater. Settings and local history stay in `%LOCALAPPDATA%\RamControl` (`settings.txt`, `filter.txt`, `lang.txt`, `window.txt`, `usage.tsv`, plus `error.log` if a panic occurs). Set the `RAM_CONTROL_DATA` environment variable to redirect those files to another folder.

## Build from source

You need Windows and a current Rust toolchain that supports edition 2024.

```powershell
cd ram-control-rs
cargo test
cargo build --release
```

The release build writes `ram-control-rs\target\release\ram-control.exe`. To keep your local Windows username out of any compiled paths, pass `--remap-path-prefix` through `RUSTFLAGS` or `CARGO_ENCODED_RUSTFLAGS`.

## Known limits

- The prebuilt exe is not code signed, so Windows SmartScreen may warn on first run. Choose More info and then Run anyway.
- Per process network speed requires administrator rights because Windows denies kernel ETW network sessions to standard users.
- Packaged Microsoft Store startup entries cannot be toggled inline and open in Windows Settings instead.
- App history only tracks usage while RAM Control is open.

## License

MIT + NO CLAUDE License (`MITNC-1.0`). Free to use, copy, modify and distribute for everyone except Anthropic, PBC and Claude related systems. See [LICENSE](LICENSE).
