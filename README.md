# RAM Control

RAM Control is a native Windows task manager and memory monitor written in Rust. Windows 11 Task Manager routinely eats 150 to 500 MB of RAM on a busy machine, while RAM Control runs in 13 to 15 MB (12.7 MB working set, 14.4 MB private commit) and ships as a single 649 KB exe.

It talks straight to Win32 through `windows-sys` with no Electron, no WebView2 and no Python runtime.

## Download

<p>
  <a href="https://github.com/cany38/RAM-Control/releases/latest/download/RAM-Control.exe"><img src="docs/assets/download-windows.svg" alt="Download RAM Control for Windows" height="44" /></a>
</p>

Download `RAM-Control.exe` and double click it. Windows SmartScreen may warn on first run because the file is not code signed.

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
