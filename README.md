<img src="assets/cover.svg" width="100%" alt="RustInspector">

<p align="center">
  <strong>A Windows process monitor with a local timeline</strong><br>
  Find the process behind a spike and see which files and hosts it touched, even after it exits.
</p>

<p align="center">
  <a href="https://github.com/Anerson-Auf/RustInspector/releases/latest"><strong>Windows x64 installer</strong></a>
  &nbsp; · &nbsp; <a href="https://github.com/Anerson-Auf/RustInspector/releases/latest/download/RustInspector.exe">Portable EXE</a>
  &nbsp; · &nbsp; <a href="README.ru.md" lang="ru">Русский</a>
</p>

<img src="assets/window.png" width="100%" alt="Processes and the selected run’s CPU and memory charts using sample data">

### Find an app or a single PID

**Processes → By app** groups running processes by executable path. Each group shows its process count and totals for CPU, memory, I/O and TCP connections. The memory column sums working sets, so shared pages can count more than once. Files with the same name in different folders stay separate, as do processes whose path Windows cannot provide.

Click a group or press **Enter** to expand it. **→** enters an open group and **←** returns to its header. Select a PID to inspect its own history or end that process. Use **By PID** for a flat list. An exact PID in the search box takes priority over partial matches.

Icons load in the background for visible rows from executables on local fixed drives. A letter stands in for a missing icon. Check the path before trusting a familiar name or icon.

### What launched cmd.exe?

Search **History** for `cmd.exe` or part of an argument. Right-click a row and choose **Launch details**. **Command line** shows the recorded arguments. **Open parent** follows the matching parent run when available. Choose **Copy command** to inspect the text elsewhere. Treat unfamiliar commands as untrusted.

Right-click any process or event to narrow the list without opening its card. **Only this process** follows a single launch, even if Windows reuses its PID. Other actions match a name, exact address, file path, operation or protocol. Right-click a group to expand it or filter by name.

After a restart, the process card can fill in a missing path or command line from the archive when both PID and start time match. A trailing ellipsis marks a shortened command and counts toward the 4 KiB limit.

If the latest known parent run ended before the child started, the card leaves the parent link out. It never links to an earlier run with the same PID.

### Investigate a spike

1. Open **Activity** while the machine is busy. The cause column shows which resource stands out for each process. **Processes** lets you sort by a specific counter.
2. Select a row to check its executable path, parent PID and start time. Scroll through the samples to see how CPU, working set, private bytes and I/O changed.
3. If the process has already exited, search **History** by name or PID. Each launch has its own record. A reused PID starts a separate timeline. An unknown status means monitoring missed the exit.
4. Choose **Process files** or **Process network** to follow just that run. **All processes** removes the run filter.

### From overview to individual events

<img src="assets/files.png" width="100%" alt="File activity filtered by time and operation with a selected write event, using sample data">

| View | Each row shows |
| --- | --- |
| **Overview** | A process and one path or address, with totals for the selected period |
| **Operations** | One minute of activity grouped by process, target and operation or protocol |
| **Details** | A file operation, DNS or HTTP event, or transfer totals for one TCP or UDP sampling interval |
| **Packets** (Network only) | A preview of one outbound packet with application data, captured on demand |

Choose a time range and a protocol or file operation. Search by name, PID, path or address. **Errors** limits the file list to events with a known failure status. Select a row to copy the target, filter by it or open the details for that process. The first three views share filters. Packets have a separate, temporary buffer. **Reset** returns to the last 15 minutes across all processes.

Typed searches match part of a name, path or address regardless of case, including Cyrillic text. The path and address buttons in the event card match the exact target. Opening details for `report.txt` excludes `report.txt.bak`. Esc closes the card first, then clears the search.

The monitor matches each event to the latest known start of its PID at the event time. It skips events that fall after a known exit and before the next start. A TCP connection visible in two sampling intervals counts as two observations even if neither interval reported any bytes.

If an exit arrives before the start record, the archive uses the PID and start time from the exit. A late start fills in the launch details without reopening the run.

### Inspect outgoing packets

<details>
<summary>Packet menu and masked HTTP headers</summary>

<img src="assets/packets.png" width="100%" alt="Right-click filters and HTTP headers for a sample packet">

</details>

1. Install [Npcap](https://npcap.com/) if needed. Other views work without it.
2. In **Processes**, expand the app, right-click a live PID and choose **Inspect packets… → Start**. Reproduce the activity, then select **Stop**. Pause also ends capture.
3. Select a packet to see its endpoints, HTTP/1 headers and readable payload. **Hex** displays the masked preview. Recognized encrypted and binary data show only metadata. RustInspector does not decrypt TLS or reassemble streams.
4. When file events are available, **Overview → Process reads** shows reads in the preceding minute. Timing alone cannot establish what was sent.

Each session runs for up to two minutes and keeps the latest 128 previews in memory. Each preview uses at most the first 2 KiB of application data. **Clear**, a new capture or closing the app discards the buffer. Masking can miss secrets, especially across packet boundaries. Review text before copying or sharing it.

Socket ownership is sampled. Short connections, shared UDP ports, rapidly reused ports and busy adapters can lead to missing or incorrectly attributed packets. Capture uses up to four adapters and 128 source port filters per adapter.

Use the arrow keys to select individual previews, including rows with the same timestamp.

When viewing reads before a send, “All processes” leaves the one-minute window and restores the regular time range. The operation and search filters stay in place.

### Coverage and limits

At normal startup, choose **OK** and approve the Windows UAC prompt to restart RustInspector as administrator. **Continue without elevation**, **Esc** or cancelling UAC starts basic monitoring. The prompt is skipped when already elevated and during update restarts.

The status bar shows the active collection mode. Event Tracing for Windows (ETW) may require administrator rights. Saved history remains accessible without an active trace.

| Source | Available information |
| --- | --- |
| Windows snapshots every 2 seconds | Running processes, CPU, memory, process I/O, volume and interface throughput, remote IPv4 and IPv6 TCP endpoints |
| Kernel and DNS events | Short-lived processes between samples, TCP and UDP traffic, system DNS query names and types |
| Kernel file events | Open, create, read, write, rename and delete activity. Requested size, offset and NTSTATUS appear when Windows supplies them and completion can be matched |
| WinINet and WinHTTP | Method, host or path for supported requests. Some WinINet events include payload format, length and response status |
| Startup | Run and RunOnce keys, startup folders and automatic services. Flags highlight temporary locations, interpreters and unquoted paths with spaces |

**Privacy.** The network archive stores metadata and excludes packet previews. File events record paths and operations without opening files. Process history stores up to 4 KiB of command-line text per launch when available. Older entries and protected processes can lack arguments. Common password and token options are masked, but commands, paths and domains may still contain private information. Review the database before sharing it.

**Gaps.** Monitoring runs while the app is open. Short connections and processes can fall between snapshots. Apps with their own networking stacks may expose only an address and port. File events can lack a usable path, PID or completion status. The file counter includes events dropped by the app. RustInspector excludes its own file operations. A dash means either zero or unavailable data.

**Interpreting load.** The disk figure sums volume traffic. Process I/O can include devices and network traffic. Activity ranks each process by its largest relative contribution against reference values of 5% CPU, 1 MiB/s reads or writes and 512 KiB/s network traffic. These signals help prioritize investigation. Windows may hide activity from user-mode monitoring, and the app cannot establish whether a process is malicious.

**Memory growth.** A sample is saved every 30 seconds. A process appears under **Memory growth** when private bytes grow by at least 32 MiB over ten minutes with increases in at least 16 of 20 intervals. A gap longer than 90 seconds resets the estimate. Check whether growth continues at idle, since a warming cache can look similar.

### Language and controls

**×** or **Alt + F4** hides the window in the Windows notification area. Monitoring and history continue while table refreshes stop. Click the RustInspector icon to return to the same tab, or right-click it and choose **Exit** to stop monitoring and quit. If the icon is missing, check the hidden icons next to the clock.

The first launch follows the Windows display language. Russian locales use Russian, all other locales fall back to English. Choose **Settings → Language → Automatic**, **English** or **Русский**. Changes apply immediately and persist across launches.

| Shortcut | Action |
| --- | --- |
| <kbd>Ctrl</kbd> + <kbd>F</kbd> | Search the current tab |
| <kbd>Ctrl</kbd> + <kbd>1</kbd> … <kbd>7</kbd> | Switch tabs |
| <kbd>Ctrl</kbd> + <kbd>,</kbd> | Toggle settings |
| <kbd>↑</kbd> <kbd>↓</kbd> | Move the table selection |
| <kbd>Esc</kbd> | Close settings, cancel confirmation, close details or clear search |

**Pause** freezes the table while collection continues. Ending a process requires confirmation. RustInspector rechecks the creation time and critical-process flag before termination. Save any open work first.

### Storage

History lives in `%LOCALAPPDATA%\RustInspector\history.sqlite`. Records expire after seven days or sooner under heavy activity. Every 30 seconds, file and network logs are trimmed to 100,000 rows each. Every five minutes, resource samples are trimmed to 1.2 million rows and connection summaries to 150,000 rows. Completed runs outside the latest 50,000 IDs are removed with their dependent records.

SQLite reuses freed pages. To clear history, choose **Exit** from the tray menu and remove the database and any adjacent `history.sqlite-wal` and `history.sqlite-shm` files. The language preference is stored separately.

### Installation and updates

1. Open the [latest release](https://github.com/Anerson-Auf/RustInspector/releases/latest) and run the file ending in `-windows-x64-setup.exe`.
2. Setup installs RustInspector for the current user under `%LOCALAPPDATA%\Programs\RustInspector` and adds a Start menu shortcut. The desktop shortcut is optional. Uninstall through **Settings → Apps**. Your history and preferences remain in `%LOCALAPPDATA%\RustInspector`.
3. For updates, install [GitHub CLI](https://cli.github.com/) in its default Program Files location and run `gh auth login` once with an account that can read the repository.

Release builds check for a newer stable version at startup. Choose **Download** or **Later** to defer that version for 24 hours. **Update** checks immediately, even during the delay. Set `RUSTINSPECTOR_NO_UPDATE=1` to skip startup checks.

**Restart and install** appears after verification. The updater checks an RSA signature covering the version and SHA-256 digest of the update, replaces the executable and reopens the app. If the new window fails to start within 90 seconds, the updater attempts to restore the previous version. The setup and portable executables do not carry an Authenticode signature.

Prefer a portable copy? Keep `RustInspector.exe` under that name in a writable folder. It uses the same history and built-in update key. Switching to the installer leaves the portable copy in place.

### Archive tests

For archive tests with synthetic events and temporary databases, without starting ETW or sampling the host, use

```powershell
cargo test --locked -p rustinspector --bin rustinspector -j 2 -- --test-threads=1 history:: activity:: monitor::tests::archive_ monitor::tests::trend_ files::device_paths_and_object_reuse events::strips_credentials_and_query
```

### Build

Use Rust for Windows x64 MSVC, Visual Studio Build Tools with C++ support and the Windows SDK. The desktop UI uses GPUI through gpui-kit. SQLite builds from source.

```powershell
cargo build --locked --release -p rustinspector -j 2
cargo test --locked -p rustinspector --bin rustinspector -j 2 -- --test-threads=1
```

### Publishing a release

Push a tag matching the package version, `vX.Y.Z`. GitHub Actions tests the Windows binary, builds the Inno Setup installer, checks installation and removal, and uploads the release candidate. For public releases the signing script verifies both files with GitHub CLI against the workflow, tag and commit. From a clean checkout at the tagged commit, run the following in PowerShell 7.4+ under the Windows profile holding the non-exportable CNG signing key.

```powershell
$version = (cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json).packages[0].version
./packaging/windows/finish.ps1 -Version $version -Commit (git rev-parse HEAD)
```

The script verifies the revision, signs the update locally, compares each draft asset with its GitHub digest and publishes the release. Preserve the signing profile. Losing the key requires distributing a new trust key to existing installations manually.
