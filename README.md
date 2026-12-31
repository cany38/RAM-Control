# <img src="docs/assets/logo.png" width="36" height="36" align="absmiddle" alt=""> RAM Control

RAM Control is a Windows task manager written entirely in Rust. It talks directly to Win32 through `windows-sys`. The 665 KB executable runs on its own, so you don't need to install anything.

The original build used 12.7 MB of RAM and committed 14.4 MB of private memory. You can see both figures for each app in the **Memory** and **Commit** columns.

## Download

<p>
  <a href="https://github.com/cany38/Rusty-RAM-Control/releases/latest/download/RAM-Control.exe"><img src="docs/assets/download-windows-button.svg" alt="Download RAM Control for Windows (.exe)" height="44" /></a>
</p>

Download `RAM-Control.exe` and double click it. Windows SmartScreen may show a warning the first time you open it because the file isn't signed.

## Start RAM Control when you sign in

This is off by default. Put the `.exe` in the folder where you want to keep it. In RAM Control, open **Startup apps**, select the first row and click **Enable**. You can turn it off there too.

The list uses Windows icons for Microsoft Store apps and shortcuts. If Windows can't find an icon, you'll see the app's initial instead.

## Screenshots

Captured with the System filter and hardware performance views so no personal apps or user accounts appear.

![Processes view with live memory and commit strip](docs/screenshots/01-processes.png)

![Performance view showing 60 second memory and commit graph](docs/screenshots/02-performance-memory.png)

![Performance view showing CPU usage and system counters](docs/screenshots/03-performance-cpu.png)

![Performance view showing NVMe disk activity and transfer rates](docs/screenshots/04-performance-disk.png)

![Settings and language selector](docs/screenshots/05-settings.png)

## Highlights

- Grouped processes with sortable CPU, Memory, Commit, Disk, Network and GPU columns, search and `All / Apps / System` filters.
- Live 5 minute Memory and Commit strip above the process list and 60 second hardware graphs for CPU, Memory, disks, network and GPUs.
- Safe closing that locks critical Windows processes, asks before ending system processes and sends a normal close request before forcing.
- Details, Services, Startup apps, Users and 30 day local App history pages.
- 15 interface languages under Settings (English default) with zero telemetry and no network calls.

## Build from source

Requires Windows and a Rust toolchain supporting edition 2024.

```powershell
cd ram-control-rs
cargo test
cargo build --release
```

Architecture notes, local storage paths, elevation details and known limits live in [AGENTS.md](AGENTS.md).

## License

MIT + NO CLAUDE License (`MITNC-1.0`). Free to use, copy, modify and distribute for everyone except Anthropic, PBC and Claude related systems. See [LICENSE](LICENSE).
