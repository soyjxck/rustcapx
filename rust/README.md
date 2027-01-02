# RustCapX · Frame timing and analysis for Windows

Project source is [soyjxck/rustcapx](https://github.com/soyjxck/rustcapx). Check `BUILD-INFO.txt` in the portable package for the build target and Windows Authenticode status.

**Windows x64** · The [0.6.1 beta](https://github.com/soyjxck/rustcapx/releases/tag/v0.6.1) includes the GPUI desktop with Direct3D 11, a CLI and an MCP server. [Install it manually](#updates-and-recovery) or [bring your settings and recordings over](#upgrading-to-rustcapx) from an earlier version.

The original public CapFrameX code at `46f7632635c42618b958417e90d0a9fd4fa02134` is the reference for file compatibility and measurements.

The desktop measures frame timing, simulates pacing and tests timer accuracy. The target in Analysis is a reference for computing lateness. Compatible games can receive a frame limit at launch. Developer integrations can use the Rust API, C interface or explicit Vulkan pacing layer. Moving a slider in this UI never sets a system or game profile.

## Try it without a game

1. Start `rustcapx.exe` as a normal user. **Harbor flythrough** is labelled synthetic. Its three runs demonstrate charts, comparisons and sensor data. They are generated locally.
2. Open **Capture → Example replay**, choose 15 seconds and press **Start replay**. Stop early if desired. The replay runs the same UI state transitions as a capture, without a trace, sensor access, OBS writes or automatic recording files.
3. In **Analysis → Pacing**, drag across the timeline or choose **Select range** and enter the start and end times in seconds. **Keep selection** and **Exclude selection** create copies. Double-click the plot to reset the range. Toggle **Budget** to show the reference interval as a dashed line when it falls within the chart scale. Hover for a frame’s time and distance from budget. **Fit Y** tightens the vertical scale around the measured range while keeping the peaks visible. In **Consistency**, choose a reference FPS and inspect the largest frame time changes. **Sync & latency** shows which channels the source measured.
4. Pin runs with **+ Compare**. In **Compare**, select a baseline, compare delivery at one reference FPS in **Frame pacing**, change the graph, or review outliers in **Report & outliers** before combining runs. Without pins, the first 32 runs of the current record are shown. Keep simultaneous swap chains separate when summarizing benchmark repetitions.
5. Drop a CSV or JSON file on the window, use **Open record** or pass one or more paths on the command line. The Library lists saved records in the selected folder. Closing a record removes it from the workspace only.
6. On **Overlay** or **Capture**, choose **Replay open run**. If you selected part of the timeline the button reads **Replay selection**. Scrub, pause, loop or change the playback speed. Values use the recorded presentation intervals at their original rate, even when playing at 4×. Use **Stop replay** to leave. This mode never starts a recorder, adds a run to a benchmark series or writes a file.

The replay uses only frames and sensor samples up to the cursor within the selection. Explicit missing readings are blank. After three seconds without a new frame or sample, the corresponding values also go blank. Replaying a recording requires ordered frame timestamps. Sensor tracks with unordered timestamps are skipped and reported.

| Default shortcut | Action |
| --- | --- |
| Ctrl+O | Open a record |
| Ctrl+S | Save a new copy from Library, Analysis, Compare or Sensors |
| Ctrl+E | Export a record or save a PNG of this application window |
| Alt+1 through Alt+7 | Library, Capture, Analysis, Compare, Sensors, Overlay, Settings |
| Alt+8 | Frame pacer |
| Alt+9 | Share a run |
| F11 | Start or stop capture with Global hotkeys enabled |
| Alt+O | Start or stop focused game monitoring with Game shortcut enabled, or toggle the HUD during an existing session |

### Desktop themes

Choose **Hibiki Dusk** or **Hibiki Daylight** in **Settings → Appearance**. The sun in the top right switches to Daylight. The moon switches back to Dusk.

New profiles start in Dusk. On upgrade, existing **Dark** profiles use Dusk and **Light** profiles use Daylight. RustCapX saves the choice immediately, including in portable mode. Switching themes leaves the current session, unsaved capture settings, HUD design and Windows theme unchanged.

### Settings and recordings

Game shortcut starts off and remembers your choice. Global hotkeys for recording, hardware sampling, the floating overlay and OBS output start off each session. The desktop saves preferences automatically. If a write fails, use **Save settings** to retry. **Save layout** changes the overlay layout alone. Unreadable or unsupported settings files are left untouched. A finished real recording is saved as a new file unless you choose **Monitor only**. A failed save leaves the record open for recovery.

Closing the app during a save asks you to wait. After 15 seconds without progress, the exit dialog offers to discard unfinished work. This requires a separate acknowledgement. A copy already handed to a sync tool may still reach other people.

## Monitor a game

### Windows trace permissions

Native capture and the PresentMon console use [Windows event tracing](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-starttracew). For live monitoring and recording, Windows normally requires an elevated session or membership in **Performance Log Users**. You can open and replay files without either.

If Windows denies trace access, ask an administrator to add your usual Windows account to the local **Performance Log Users** group. This grants access to tracing outside RustCapX too. Sign out of Windows and back in, then start RustCapX normally. For a one-time test an administrator can run the app elevated. In-app installation is disabled while elevated. RustCapX never changes group membership itself.

### Start monitoring

1. In **Overlay**, turn on **Game shortcut**. Leave RustCapX open or minimized. This choice takes effect immediately and persists across normal launches.
2. Focus the game window once the launcher has finished. Press **Alt+O** to monitor that process for up to four hours. Press **Alt+O** again to stop, even if another window now has focus. The preview does not save a recording. During replay or a manually started session, the shortcut only toggles the HUD.
3. For a benchmark, first enable **Settings → Session controls → Global hotkeys** for this session, then start the shortcut monitor. **F11** starts a fresh recording of the monitored process. The default duration is 20 seconds. Press **F11** again to stop early. The HUD normally hides while recording. RustCapX can resume the preview if the same game is still running and focused when recording finishes.

If another app has claimed a key, quit the conflicting app or change the binding in **Settings → Keyboard shortcuts**. Turn off Game shortcut and Global hotkeys before editing. Choose F1–F11, F13–F24 or a letter with Ctrl or Alt. The actions must differ. The desktop saves these choices automatically. Existing profiles retain saved bindings and durations.

If a game produces no native frames, expand **PresentMon fallback** and approve a trusted, separately installed console for this session. After four seconds without frames, a manual or shortcut monitor can retry the same process. This does not switch a saved capture or an automatic monitor. For a hidden HUD, try borderless mode or **Large view** on a second display.

In **Recording preferences**, **Capture sounds** plays a short tone on the first preview frames, a different tone after a successful save and a double pulse on failure. A short capture might finish before the first preview. **Attach system details** adds available CPU, GPU, memory, Windows and display driver information to new desktop recordings. This option is independent of sensor sampling. Review it before sharing. Foreground selection, sounds, system details and showing the floating HUD during saved recordings start off.

During file playback the capture shortcut ends playback and starts the configured capture or countdown. Check the selected source first. The floating overlay hides at the end of playback.

With foreground targeting enabled, press the capture shortcut while the game has focus. RustCapX selects that window once. It does not watch the desktop in the background or start a recording when you launch a game. Switching focus before pressing it can select another app. A failed lookup cancels the start. The Start button still uses the selected PID. Pressing the shortcut during a recording stops the original session even if focus has moved.

The file reader supports CapFrameX JSON, RustCapX archives and common PresentMon, OCAT, FrameView, MangoHud and SilkHz CSV layouts. Support depends on the columns present. Check the import notes before relying on a reconstructed time axis or missing timing channels.

Where the clock, process and swap chain columns identify a late PresentMon row, the reader uses the same bounded reordering logic as live capture. It can correct adjacent intervals and discards measurements that cannot be reconstructed at that boundary. Check the warning if the source lacks a usable clock. Coarse timestamps can make a chart look stepped even when the file supplies finer intervals.

**Library → Browse…** opens a folder of existing records for this session. It leaves your save and export folders alone. **Up one level** stops at the selected root. **Back to save folder** returns to the usual location. Each scan reads one level with up to 512 subfolders and 10,000 recently modified files. Navigation is limited to 32 levels below the chosen root. Filter by filename, sort by date or name, and check up to 32 recordings to open in selection order. **Auto-refresh** scans the folder every five seconds only while the page is visible and idle. Scanning lists filenames without opening records. It starts disabled and resets when changing folders or quitting. **Pin** adds a run to Compare. For a record with several runs, the button names the run it will use. The active record uses the current selection and other records use their longest run by frame count. Choose **Compare pinned** after adding two or more.

**Settings → Language** offers English, Deutsch, Français and Español. The choice applies immediately. Some advanced panels, diagnostics and dynamic messages remain in English.

Use **Settings → Game profiles** to save capture options, the reference FPS, timing source and HUD layout under an executable name. Apply a profile manually before a run. Profiles cannot launch programs, select a new PID or enable live sensor permissions. Check the target again after a game restart.

## Upgrading to RustCapX

**Upgrade to 0.6.1 manually**, including from RustCapX 0.6.0. The updater skips GitHub prereleases even with **Install on exit** enabled. If you're coming from RustCap, the program names and release feed changed in 0.5.0.

1. Save your work, close the old app and back up your settings and recordings. Keep the old installation until you have verified the new one.
2. [Download and verify the 0.6.1 beta](#updates-and-recovery). Extract the entire ZIP into a fresh, writable folder outside `target`. Keep the two versions in separate folders.
3. Use the same launch mode as before.
   - **Portable mode** — Copy your existing `RustCapX-Data` folder beside the new executable. If upgrading from RustCap, copy `RustCap-Data` and rename the copy to `RustCapX-Data`. Avoid overwriting an existing profile. Launch `.\rustcapx.exe --portable`.
   - **Normal mode** — Launch `.\rustcapx.exe` under the same Windows account. See [where records go](#where-records-go) for profile lookup.
4. Check your shortcut bindings, update preference and library. Open a previous recording before you archive the old installation. Update any shortcuts and scripts to use `rustcapx.exe` or `rustcapx-cli.exe` and keep any launch flags you need.

**Coming from RustCap.** Old `.rustcap.json` recordings and saved layouts still open. To keep using an existing shared inbox, pick the `RustCap-Share` folder itself in **Share**. RustCapX keeps the old filenames in that folder. Picking its parent creates a separate `RustCapX-Share` inbox on first write.

For [MCP](#local-mcp-server) clients configured for RustCap, change the command to `rustcapx-mcp.exe`, keep the same recording arguments and refresh tool discovery. Tool names now start with `rustcapx_`. Earlier `rustcap_` calls still work for the 15 read-only analysis tools. Optional actions require their new names and the corresponding startup grants. Review the selected files and access flags before reconnecting. Developers should also [rebuild host integrations](DEVELOPER_KIT.md#upgrading-an-integration).

## Updates and recovery

**Install the 0.6.1 beta manually.** This is a GitHub prerelease. The in-app updater skips it. If you already use RustCapX or RustCap, follow the [upgrade steps](#upgrading-to-rustcapx) to preserve your data.

1. Download `rustcapx-0.6.1-x64-unsigned-preview.zip`, its `.zip.sha256` checksum and its detached `.zip.sig` project signature from the [0.6.1 release page](https://github.com/soyjxck/rustcapx/releases/tag/v0.6.1). Keep the three files together with their original names.
2. Follow the verification instructions on the release page before extracting. The project signature covers the entire ZIP. The Windows executables lack Authenticode signatures, so Windows may warn about an unknown publisher or block them.
3. Extract the entire ZIP into a fresh, writable local folder. Run `.\rustcapx.exe` as a standard user, or use `.\rustcapx.exe --portable` to keep your profile beside the program.

**Future regular releases.** Open **Settings → Updates** and choose **Check for updates**. Installing an eligible update requires the complete extracted package and a standard user session. Standalone executables and elevated sessions support checks only.

| Choice | What happens |
| --- | --- |
| Manual (default) | No background requests. Check when you choose. |
| Notify me | Check shortly after startup and daily while idle. Open Settings to review an available release. |
| Install on exit | Also download and verify the update while idle, then apply it on a normal exit. You can discard it before then. |

RustCapX saves this choice immediately in the current profile. To install an available update now, select **Download and verify** and then **Install and restart**. Finish any capture, save your changes and close other copies of RustCapX and its command-line tools first. Restart preserves the portable and opaque modes. Reopen recordings manually. Quitting during download or verification cancels the task.

**Which releases qualify.** RustCapX checks the 30 most recent public [RustCapX releases](https://github.com/soyjxck/rustcapx/releases) for a newer `vX.Y.Z` tag with a Windows ZIP and its matching `.zip.sig` file. It skips drafts, GitHub prereleases and source-only releases. The preview label in a filename is independent of GitHub’s prerelease flag.

**What leaves the PC.** A check makes an anonymous HTTPS request to the GitHub releases API. Downloads contact GitHub and its asset hosts. These services see ordinary request information such as the IP address. The updater sends no recordings, sensor readings, game names, tokens or profile data. It uses Windows PowerShell 5.1 without profiles or a proxy. Windows certificate verification can contact certificate authorities. If GitHub limits requests or your network blocks the connection, retry later or use the manual procedure.

**What gets verified.** RustCapX uses its built-in public key to verify the project signature over the entire ZIP (ECDSA P-256 with SHA-256). It also checks GitHub’s digest, the file list, checksums and executable versions. If the installed package already uses Windows Authenticode, updates must also carry valid timestamped Windows signatures from the same certificate. A certificate change requires a manual upgrade.

**What gets installed.** Run the desktop as a standard user. RustCapX replaces only the 15 package files. A `RustCapX-backup-…` folder beside the desktop keeps the old package. The app leaves other files and your data in place.

**Recovery.** File replacement happens in steps. RustCapX attempts to undo a failed replacement. A power loss or forced stop can leave a mix of versions. If rollback fails, keep the backup, close all RustCapX programs and restore a complete verified package in a fresh folder. Copy your backed-up `RustCapX-Data` there for portable mode. Do not start a partial installation.

## Where records go

| Mode | Preferences | Recordings by default |
| --- | --- | --- |
| Normal | `%LOCALAPPDATA%\RustCapX\preferences.json` | `%USERPROFILE%\Documents\RustCapX\Recordings` |
| `rustcapx.exe --portable` | `RustCapX-Data\preferences.json` beside the executable | `RustCapX-Data\Recordings` beside the executable |

Supply launch flags before any recording paths. Use a writable directory. Portable launches ignore remembered executable and recording paths. Settings from the .NET application are independent. No registry, installer or service changes are part of either launch mode.

To open a comparison directly, run `rustcapx.exe --portable --compare before.rustcapx.json after.rustcapx.json`. A single file with multiple runs works too. The first 32 runs are pinned in file order, with the first run as the baseline. Repeating the same path in that batch adds it only once. Later file opens follow the usual Analysis workflow and leave the pins alone. The command starts no capture or replay.

**Earlier profiles.** If the new preferences file is missing, RustCapX looks for `RustCap` and then `CapFrameX-Rust` under `%LOCALAPPDATA%`. Portable mode checks `RustCap-Data` and then `CapFrameX-Data` beside the executable. Saving settings writes the new preferences file and leaves the originals in place. If the new default recording folder is absent, the old library can remain in use at its existing location. Check the save path before moving that library. Older `.rustcap.json` and `.cfx.json` recordings still open.

The GPUI desktop uses Direct3D 11. The floating overlay uses a separate, click-through Windows bitmap. To disable the external overlay for a session, use `rustcapx.exe --opaque` or `rustcapx.exe --portable --opaque`. The command line works without a graphics context.

To try the bundled sample immediately, launch `rustcapx.exe --demo-replay` for an in-app preview or `rustcapx.exe --demo-hud` to include the floating window. Both work with `--portable`. `--opaque` keeps the replay inside the app. Passing a recording path takes precedence over these demo switches. Playback never starts a live capture or polls sensors.

The sidebar shows **Ref. FPS** when idle. This is the reference rate for analysis and pacing simulations. It does not cap a running game. The same space shows the measured rate during capture or monitoring, and the rate from the recording during replay.

Recording saves have a dedicated queue, independent of library reads. If the desktop encounters a graphics failure and can still shut down, it tries to finish the active recording and pending writes for up to 12 seconds. **Settings → Recover unsaved edits** also tries to save unsaved copies to the recordings folder. It starts off each launch because copies may include personal labels. Choosing to discard changes skips recovery. A forced termination, power loss, full disk or stalled device can still lose data. Keep a separate copy of work you need.

**Save copy** makes a CapFrameX-compatible JSON file. Original files are retained. In that format, sensor tracks share a time axis, several unavailable timings are represented as zero, and unmeasured floating-point channels may contain the string `"NaN"`. Some legacy tools fill gaps for their own calculations. Use **Export → RustCapX archive** for a full-fidelity copy of the Rust data model with its individual sensor clocks. This archive can be reopened in RustCapX. A single input is limited to 512 MiB.

The compatible JSON writer adds a `Native` extension for missing-value flags, stream identities and individual clocks. A legacy application can skip this extension and lose it when saving again. Keep the original or the archive if those distinctions matter.

For concurrent processes or swap chains, legacy CapFrameX sees the stream with the most frames in each recording. A cut keeps every surviving part of the chosen stream. Merging several recordings makes the choice independently for each source. Repeated benchmarks stay separate. Rust keeps the other streams in `NativeStreams` and restores their order on reopen. Use `rustcapx-cli.exe import input.json --run 2 --output second.json` to give an older reader a specific stream. Previews older than 0.2 may reject files with multiple selected fragments.

Large records need more working memory than their file size. The JSON reader rejects calculated expansions over 2 GiB for the main frame and sensor arrays, including missing samples on shared clocks. This estimate excludes parsing and other metadata. Open large files individually.

**Export** places files in the `Exports` subfolder. Summary reports cover full runs. Keep a time selection first to export just that part. HTML, JSON and CSV summaries omit identifying labels by default. Opt in explicitly with **Include names, hardware and date** or `--include-labels`. Raw frames, sensor names, full records, screenshots and archives can contain private information. Review them before sharing. Screenshot export requests the app's own viewport only.

**Raw frames CSV** preserves an unknown drop status with `DroppedUnknown=1`. The old CSV reader treats a blank drop flag as a dropped frame, so it receives `Dropped=0` for unknown status. A zero in that column alone cannot prove display. Check the additional flag or use the RustCapX archive.

## Frame pacing

### Limit a compatible game

Choose the target in **Pacer → Frame limit**. Expand **Game frame limit at launch** and choose the engine your game actually uses. Launch options round to whole FPS. The simulation policy controls RustCapX's own pacing, so it has no effect on another engine's algorithm.

| Option | What the game receives at 120 FPS |
| --- | --- |
| [Source](https://help.ea.com/en/articles/apex-legends/change-and-cap-fps/) | `+fps_max 120` for titles that accept it. The game may clamp or remember the value. |
| [Godot 4.2+](https://docs.godotengine.org/en/stable/tutorials/rendering/jitter_stutter.html) | `--max-fps 120` where supported. Game code can override the setting. |
| [DXVK 2.x](https://github.com/doitsujin/dxvk/blob/v2.7.1/README.md) | `DXVK_FRAME_RATE=120` in the child environment. |
| [DXVK 3.x](https://github.com/doitsujin/dxvk/wiki/Configuration) | `DXVK_CONFIG=dxvk.maxFrameRate=120` replaces any inherited inline configuration for that launch. |

Copy the arguments for use in a compatible launcher, or paste a trusted local game executable, select **Review launch**, check the path and choose **Launch once**. The game inherits RustCapX's permissions. Run as a normal user. Use the approved launcher for protected titles. Environment variables require a launcher that supports them. The DXVK options require a game already using that renderer. RustCapX installs no renderer and changes no global profile.

Use only one limiter. For other games, try their own controls or a per-game [NVIDIA Max Frame Rate](https://www.nvidia.com/content/Control-Panel-Help/vLatest/en-us/mergedProjects/3D%20Settings/Manage_3D_Settings_%28reference%29.htm) setting. Open a recorded run and choose **Pacer → Check a recorded frame limit → Check this run**. Match the target to the launch value. Each block accumulates consecutive Present intervals until it spans at least one second. The checker counts blocks more than 1% above or below target and flags individual intervals more than 1% short. Gaps reset a block. Missing or leftover intervals reduce coverage. An average below the limit cannot prove a limiter is active.

Additional presets cover Unreal Engine 5, CryEngine and ioquake3. Apex Legends, Arma Reforger and VRChat offer copy-only arguments for the game's own launcher. Check the resulting FPS in a recording. Engines and individual builds can ignore these settings.

### Simulate and test the timer

Open **Pacer** and try **Steady**, **Variable** and **Stalls** at 60 and 144 FPS. Gray bars show work, white shows time spent waiting and amber marks work that finished late. The horizontal line marks one frame period. Hover a bar for the release interval and deadline miss. **Open comparison** creates a new, unsaved pair of synthetic runs. Existing comparison pins and original data are preserved.

Choose how to respond to a late frame. At 100 FPS the target spacing is 10 ms. For a sequence of workloads lasting 4, 25, 4 and 4 ms, the three policies produce these release intervals.

| Policy | Release intervals in ms | Behaviour |
| --- | --- | --- |
| **Cadence** (default) | 10, 25, 5, 10 | Keep deadlines on an absolute grid. Skip missed slots. The next interval can be shorter. |
| **Balanced** | 10, 25, 10, 10 | Preserve the grid through small wake-up delays. Restart at the actual release when work finishes past its deadline or the wake-up is at least a quarter of a period late. |
| **Strict** | 10, 25, 10, 10 | Wait at least one full period after each release. Late wake-ups lower the average rate. |

Read the **shortest interval** alongside the effective rate. Even a run averaging the target can have closely spaced releases. RustCapX counts intervals more than 1 µs below the target period. In the example above, Cadence has one such interval at 5 ms. The other two modes have none. The allowance avoids counting rounding differences, and the displayed minimum uses all samples. The CLI JSON summary exposes `min_interval_ms`, `short_intervals` and `spacing_tolerance_ms`. These measurements concern releases in the calling process.

To use a recording, choose **GPU busy**, **CPU busy** or **Present interval**. Choose a run and starting row. The desktop reads up to 96 consecutive samples. A gap stops the simulation until you choose another region or column. Each number represents serial work. Real CPU and GPU work can overlap, and Present intervals already include waits. These results cannot predict display cadence or input latency.

**Test local timer** performs a short sequence of real, low-CPU waits in a worker thread. The lateness chart preserves the largest delay in each column. Hover to inspect a release. Gold marks skipped slots. **Keep as reference** retains the last complete result in memory for the next test. **Copy timer readings** copies every sample as a tab-separated table. It never launches another application. An operating system can wake a thread late. For repeated tests use `rustcapx-cli pace`. The timer and simulation report the nearest-rank P99 release interval and lateness. The ordinary analysis of a saved run uses the measurement conventions below.

```powershell
.\rustcapx-cli.exe pace --fps 120 --work-ms 4,6,11,5 --frames 96 --output simulated.rustcapx.json
.\rustcapx-cli.exe pace --fps 100 --policy strict --work-ms 4,25,4,4 --samples --json
.\rustcapx-cli.exe pace --fps 144 --capture run.csv --run 1 --column gpu --start 2 --frames 100 --json
.\rustcapx-cli.exe pace --fps 60000/1001 --probe 60 --json --samples
```

The separate [developer kit](DEVELOPER_KIT.md) contains a C header and example, a software HUD texture for applications that composite it into their own frame, and an explicit Vulkan pacing layer. None of those components needs to be installed to run this desktop preview. Use only one limiter and follow the host application's rules.

## Sharing between PCs

In **Share → Personal cloud**, look for your OneDrive folder or choose a local or synced directory. Check the location first. Creating the empty RustCapX-Share folder and writing a copy are separate actions. Paste a record ID or its first eight or more hexadecimal characters to find a copy. A local file cannot confirm delivery to another PC.

Choose **Share** and select a local folder. An existing sync tool can move those files between machines. RustCapX does not sign in to that tool or control who has access. Use a private folder and review its sharing settings first. The folder choice is temporary. There are no background uploads or automatic imports.

1. Select one run. The default **Summary** includes rounded results and an optional public note of up to 80 characters. Use a neutral label such as `Stock clocks`. Equal results with the same note can share one ID. The note is visible to everyone with access. Changing it clears your preview.
2. Choose **Check folder & list** (or **Refresh list**), then **Preview copy**. Full archives include program, process, machine and sensor details. Preview text is shortened and cannot show every field. Check the recording and confirm the warning before **Write shared copy**. A local matching file is reused. An online-only file must be made available locally before comparison.
3. On the receiving PC, select the same folder and choose **Check folder & list** (or **Refresh list**). Check the folder, modified date and ID. **Read summary** shows verified measurements. **Open only** loads recognized fields into memory. **Save original** opens an exact copy in the recordings folder and preserves newer fields. Saving an edited copy can omit fields this version cannot read. A content ID checks the bytes without identifying the sender.

```powershell
.\rustcapx-cli.exe share send run.json --run 1 --folder D:\Shared
.\rustcapx-cli.exe share send run.json --run 1 --folder D:\Shared --apply
.\rustcapx-cli.exe share list --folder D:\Shared --json
.\rustcapx-cli.exe share inspect $summaryId --folder D:\Shared
.\rustcapx-cli.exe share receive $archiveId --folder D:\Shared --output local.rustcapx.json --apply
```

The first command previews. The second writes a summary. To label it, use the same `--note "Stock clocks"` on both. To share an archive, use `--full` on both commands and omit `--note`. Add `--expect-id $reviewedId` on apply to reject a change since preview. Use the complete 64-character IDs printed by the CLI. Run `share receive $archiveId --folder D:\Shared` without `--apply` for a read-only inspection first.

The app creates `RustCapX-Share` on the first write. Use a local, offline-available folder. Windows rejects network drives and redirected folders for the exchange itself. A third-party virtual drive may fetch files without reporting them as online-only. Summaries have a 64 KiB limit and archives 256 MiB. A failed write may still leave a temporary copy or sync history. Check both before assuming nothing was shared.

## Game screenshots and video on Windows

In **Capture → Game screenshots and video**, choose one visible window and a destination folder. **Save screenshot (PNG)** saves one frame at the window’s resolution. **Record video (MP4)** starts a silent H.264 clip. Choose 10, 30 or 60 seconds. The bar above the workspace shows the elapsed time and offers **Stop and save** and **Discard clip**. Keep the game window open at its original size. Closing, minimizing or resizing it discards the unfinished clip.

The source can have up to 10 million pixels and 8,192 pixels per side. Clips fit within 1920 × 1080 at up to 30 fps and have an 80 MiB file limit. Windows 10 version 2004 or later, Windows Graphics Capture and a compatible D3D11 device are required. Video also requires the Windows Media Foundation H.264 encoder. Some games or protected windows may block capture or return black frames.

The timing recorder, automatic monitoring, replay, shortcuts and viewport export do not start game media capture. The selected window can show private content. Review screenshots and videos before sharing and choose the destination carefully if it syncs to another device.

## Live capture on Windows

**Automatic monitoring** is optional and lasts for this session only. Select **Native Windows**, **Monitor only** and **Find windows**, then choose the actual rendering window and enable **Auto-monitor**. It checks the focused process at most twice per second, even when RustCapX is minimized. A matching executable path in focus for one second starts a preview. The preview uses the selected HUD setting and omits sensors, OBS output, system information, the countdown and saving. When the timer ends, the watcher waits for a new process ID, so a game restart can start another preview. Re-enable it if Windows reuses the old PID. Manual start or stop, changing the source or target, a capture error or closing RustCapX disarms it.

**Analysis → Frame delivery** compares recorded Present and Display intervals with a count of the observations behind each. A missing drop flag leaves the result unknown. Check classification coverage before interpreting generated-frame counts. Instrumented PC latency needs readings on at least 40% of selected rows. The live HUD applies that threshold to the most recent second.

Choose a target by process ID or click **Find windows**. Pick the process that renders the game. Select a duration and optional start delay. **Record** keeps the session. **Monitor only** retains a bounded preview and only the latest hardware reading per sensor. It discards them on stop. The **Monitor for** timer starts from the selected capture duration. You can set 5 or 30 minutes, 1 or 4 hours, or enter seconds. A monitor timer applies to this session only and never changes the recording timer. Optional OBS output still writes its own text file during monitoring. The overlay and OBS clear frame statistics after three seconds without new events. ETW can deliver several frames at once.

During monitoring, **Start recording** stops the existing trace and discards its rolling samples. A new trace starts for the same PID after the folder check and configured delay. There is a gap between the two traces. The capture shortcut normally stops monitoring without saving. You can opt into using it to start a recording for the current monitoring session. Press it again during the switch or countdown to cancel.

For benchmark series, **Allow game restarts** can group a new PID when the executable name, graphics runtime and capture options match. The option starts off. Identical filenames in different installations can match. Verify the scene and settings yourself.

| Source | What it measures | Limits |
| --- | --- | --- |
| Native Windows | Pairs DXGI and Direct3D 9 Present starts and returns for the selected PID and swap chain. Rejected and test calls are excluded when results are available. The report flags missing results, occlusion and fallback to starts alone. | Experimental. Call spacing and time inside Present cannot establish display cadence, frame generation, drops, PC latency or GPU busy time. Multiplane overlay presents and other APIs need another source. |
| PresentMon | Starts a user-selected [PresentMon 2 console](https://github.com/GameTechDev/PresentMon/blob/main/README-ConsoleApplication.md) process. Columns depend on the tool and game. | Use a trusted, locally installed console executable. Filename and option checks cannot authenticate a program. No automatic download, installation or elevation. |
| Example replay | Deterministic synthetic data. | Demonstrates UI behavior only. |

Windows controls [ETW access](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-starttracew). A restricted account can read existing recordings even when starting live capture is denied. The app does not repair counters, grant permissions or change group membership. Stop normally and let the app finish. Killing a process can leave its trace active until Windows restarts. Full recordings stop after 3 million frames at the latest. The desktop allows up to one hour for a saved recording and four hours for monitoring.

**RTX 4090** — Start with a frametime recording with frame generation off and the overlay disabled. Compare the same scene using the same settings. For a separate frame-generation test, use a source with measured display intervals and examine coverage and dropped frames. A generic application label cannot prove whether generation was active. Measure responsiveness with instrumented latency data when available. Do not equate display FPS with input rate.

### Benchmark series

Enable **Capture → Benchmark series** before the first run. Pick 3–10 runs, a median statistic and a deviation threshold. Start each repetition with the same source, target, duration, settings and scene. Only the stream with the most recorded rows contributes to the group. Each original recording still contains all streams. Monitoring pauses the series.

To time subsequent runs automatically, turn on **Repeat automatically**, choose a 1–300 second pause and start the first recording yourself. RustCapX waits for the recording to save and pass the series checks. It does not reset a scene or move the player. Use a repeatable benchmark loop, or leave this off and start each run by hand. Changes to the target, capture options or quality checks can stop the sequence. Outlier replacements are manual.

Excluded recordings stay open for inspection. The series rejects confirmed trace loss and significant missing time. The time allowance is the largest of 10%, half a second and two mean frame periods. Smaller gaps at the start or end can still be highlighted. A separate check applies to each of the following counts. Each check allows up to 1% of the relevant rows.

- Unreadable PresentMon rows or native returns without a recorded start, counted across the recording. A single unreadable row or unmatched return is allowed even in a short recording because it can straddle the recording boundary.
- Presents reported invisible on the selected stream.
- Calls with unknown outcomes on a stream using nonblocking Present, where a refused retry could inflate FPS.

The thresholds are screening choices. A recording within them still needs review. For a manually stopped run, set the requested duration close to the actual scene length. Check the explanation beside each exclusion.

**Replace outliers** uses the next manually started repetition in place of the largest deviation. The median updates and prior recordings remain available. **Combine when complete** opens an unsaved group. Reset clears only the series history. Check that you played the same scene each time.

### Overlay studio

**Companion** opens a separate dashboard on a second display. Select a monitor in the menu during replay or monitoring. The main window can be minimized. Closing the companion leaves capture running. Disconnecting the selected monitor closes the dashboard.

**Large view** turns the main RustCapX window into a dashboard. Put it on a second monitor when an exclusive fullscreen game obscures the floating HUD. Choose **Capture** or **Overlay** during live monitoring, recording or replay. You can also enable global shortcuts and leave it waiting for the next capture. **Back** or **Esc** leaves Large view without ending the session. It uses the existing window and does not draw into the game.

New desktop profiles start with **Graphite**. Open **Overlay → Editor → Presets** and choose **Classic** for the original colored readings. Switching palettes keeps the current metrics, scale, position and timing settings. **Undo** restores the previous layout, including custom colors. Use **Save layout** to keep the change. Existing saved designs retain their colors.

The overlay is a separate transparent window for windowed and borderless use. Pick a monitor in the editor. The primary monitor is the fallback if a selected display is disconnected. Exclusive fullscreen, protected surfaces and composition settings can hide it. The desktop loads no code into the game. No private CapFrameX OSD assemblies, Vulkan registration, RTSS shared memory or game hooks are required.

To use it with a game, open **Overlay → Set up game HUD**. This selects **Monitor only** and enables the external overlay for the session. Select the game under **Find windows**, check the frame source and **Monitor for** timer, then press **Start monitoring**. The HUD appears on the chosen display. It can remain visible over other windows while you switch apps. Use **Stop monitoring** to close it. For a saved capture, select **Record** or use **Start recording** during monitoring. The floating HUD pauses during a saved recording by default to reduce overhead. You can opt in from Settings before starting. Keep it disabled for baseline measurements. Native Windows capture requires DXGI or D3D9 Present events. Start after the game loads. If a game reports through both runtimes, inspect each stream separately. Adding their counts can double-count frames. For other graphics APIs, choose a compatible PresentMon console if available. This is closest to CapFrameX’s Hook-Free mode. By default it stays on the selected monitor. **Follow a borderless game across displays** temporarily moves the overlay when the focused target fills another monitor. Leaving that mode restores the editor’s chosen display. A window that fills the desktop can still be hidden by exclusive fullscreen. The **REPLAY** tag above a floating design means the readings come from a recording or demonstration. Stop the replay before starting a live session.

On Windows the floating overlay uses [per-pixel transparency](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-updatelayeredwindow). Its CPU renderer skips unchanged frames, updates at most 20 times per second and slows down for expensive layouts. This rate controls the picture on the desktop. Frame statistics still use timestamps from the capture. The bitmap limits are 8,192 pixels per side and 8,294,400 pixels in total. If a layout exceeds those limits, reduce its scale and turn the overlay back on. After a window error RustCapX retries twice, one second apart. If the problem persists, it turns the overlay off and leaves the recording running.

In **Overlay → Dashboards**, try **Frame pacing**, **Display cadence**, **GPU vitals**, **GPU cooling**, **Memory and clocks**, **Processor activity** or **Benchmark series**. These layouts are part of the executable and work with a recording or replay. Select **Use this design for this session** to switch the live layout, then turn on **External overlay** when you want the window. Switching designs clears that selection. The editor keeps your position, monitor and editable preset. If a sensor was unavailable, its tile shows a dash.

**Graphite** is the default for a new profile. **Classic** restores the previous mint and lavender colors. Choosing either replaces the panel, labels and individual metric colors, keeping your position, order, opacity and scale. **Undo** restores the previous layout, including custom colors. Saved layouts and imported dashboards retain their original colors when opened.

Choose one of five presets and edit the arrangement, position, colors and visible metrics. **Export layout** saves the editable settings as JSON. **Import design** opens a preview, with a 2 MiB file limit. Legacy row configurations convert supported entries and colors. Their average rows show current values in the editor. Imported tile designs can average frame and busy times over up to 20 seconds. Review the omissions and choose **Apply to editor**. The source bundle includes four synthetic layouts and four starter designs for testing the vector renderer. It draws monitor, chip and speedometer icons, CPU heat maps and individual CPU readings. Numbered places follow cores and then threads. An untyped Windows counter cannot populate P-core or E-core groups. Embedded PNGs render from the design itself with limits of 512 KiB per file, 2,048 pixels per side and 8,388,608 pixels across the design. External files, URLs, custom fonts, other icons and nested row overlays are omitted. A moving average over sensor readings displays the latest value and a warning. Check the compatibility notes for each design. Imported tile activation lasts for the current session only. No design can turn on capture, hardware access or the overlay.

The Capture Session design shows completed runs from the current benchmark series. The bottom row shows medians of usable results. Outlier replacement and a combined result are available on the Capture page. Use the editor's optional pixel orbit to shift the external window slightly on a timer. The app ignores shift settings in imported tile designs.

**GPU source** filters the readings shown in the HUD, preview, replay and live OBS feed. Automatic selects one adapter at a time. To see hot spot, GPU memory temperature or fan RPM from a connected HWiNFO feed, choose **HWiNFO**. Selecting a source never enables it or changes which tracks are recorded. Unavailable readings stay blank. This avoids accidentally filling in one card’s temperature from another card.

The preview uses up to the latest 1,500 valid or missing frame rows. Each graph uses up to 240 valid intervals. Display intervals come from recorded display changes. The display mean uses the last 500 ms of frame rows. After 500 ms without a valid display sample, both the mean and the graph clear. Mixed charts line up the most recent reporting rows. They cannot tell which exact Present reached the screen. P1 and 1% low need 100 valid Present intervals. P0.2 and 0.2% low need 500, P0.1 and 0.1% low need 1,000. Animation error shows the signed peak from the last 500 ms, with the latest sample winning ties. Unsupported readings display a placeholder. The full-record statistics in Analysis can differ from a rolling preview.

## Sensors and OBS

Live sensor sources start only when selected for a recording or monitor session. Replaying a record uses only its stored measurements. Windows CPU and GPU load samples are placed at the midpoint of the interval they describe. No additional poll is requested at stop, so the end of a run can lack up to one interval of data. Check the coverage and the capture warnings before comparing runs.

- **Read RustBurner** uses the CPU, memory and selected GPU readings from RustBurner 0.2.0 or later. Enable **Settings → Integrations → Share sensor readings on this PC** in RustBurner. In RustCapX, enable **Read RustBurner** in Capture or Settings and choose the same GPU number. The HUD's **GPU source → RustBurner** filter also works with saved recordings. The desktop choice lasts for this session. Both applications must run under the same Windows account in the same session.
- For the CLI, add `--rustburner 0` to a capture command. Replace 0 with the desired GPU index. This replaces `--sensors` and `--hwinfo` to avoid polling hardware twice. You can still add `--logical-cpu`. RustCapX reads the latest shared measurement at each poll, deduplicates cached readings and records gaps on interruption. It never starts RustBurner, changes a tune or saves readings taken before the capture.

- **Logical CPU loads** reads Windows processor counters for the Processor activity dashboard and compatible heat maps. The minimum requested interval is one second, even when other sensors run faster. RustCapX keeps the first 128 logical processors and up to one million samples across them. At the storage limit the oldest readings expire. Unavailable readings show `--`. Processor numbers alone cannot establish physical core types.
- **Read hardware sensors** samples CPU, memory and GPU readings. NVIDIA data uses [NVML](https://docs.nvidia.com/deploy/nvml-api/index.html) from the installed driver when available. RAM total is the memory available to Windows. VRAM in use and total VRAM come from the same read. [NVIDIA fan target](https://docs.nvidia.com/deploy/nvml-api/620/api/group__nvmlDeviceQueries.html) is a requested percentage that can exceed 100. It cannot confirm a fan is spinning or give its measured RPM. RustCapX also samples Windows 3D, compute and dedicated memory counters for other adapters when NVML is active. Their labels identify the source. These are adapter-wide measurements and can include other programs. **Settings → Read system details** runs a separate one-time query.
- **Read HWiNFO** connects to an existing shared memory feed on request. Recognized CPU, GPU and memory measurements remain available alongside system sensors, including supported hot spot, memory junction and fan readings. RustCapX never starts HWiNFO or changes its settings. Stale readings become gaps. An initial reading that might predate the recording can appear live and is excluded from the saved file. A short recording can finish before the next poll. Without a shared lock the reader compares two snapshots and warns that values could still span two polls. A missing source leaves measured frames intact.
- **Sensors** shows time-weighted measurements, sample coverage and gaps. Where performance-counter timestamps are available, readings can span a swap-chain change in the same process. During an overlap the stream with more frames takes priority. A pause longer than three seconds yields to an active sibling. Each reading is assigned once at most. External power logs use a manual offset in seconds relative to the first frame. No clock-drift correction is inferred.
- Use comma-separated UTF-8 input with decimal points. Wide logs have a header such as `time_s,GPU Power [W],CPU Power [W]`. Long logs use `time_s,key,name,unit,value`. Either form accepts `time_ms` in place of `time_s`. Leave unavailable readings blank. Overlapping readings attach to a new copy.
- **OBS text output** creates a dedicated UTF-8 file on the first opted-in recording. Use the file path shown in Capture with an OBS text source. The app reuses it between captures in the same folder and clears live readings on normal stop. Updates retry a sharing conflict for up to five seconds. A crash or persistent lock can leave stale readings. Pick a local directory outside cloud sync.

## Command line

Run `rustcapx-cli --help` or `rustcapx-cli help <command>` to see all options. These examples use files in the current directory. Output filenames must be new.

```powershell
.\rustcapx-cli.exe list . --details
.\rustcapx-cli.exe import .\run.csv --output .\record.json
.\rustcapx-cli.exe import .\run.csv --archive --output .\record.rustcapx.json
.\rustcapx-cli.exe analyze .\record.json --timing display --range 5..30 --json
.\rustcapx-cli.exe analyze .\record.json --pacing 120 --json
.\rustcapx-cli.exe analyze .\record.json --sensors
.\rustcapx-cli.exe attach .\record.json .\power.csv --run 1 --offset -1 --output .\aligned.json
.\rustcapx-cli.exe trim .\record.json --keep 5..30 --output .\section.json
.\rustcapx-cli.exe compare .\before.json .\after.json
.\rustcapx-cli.exe compare .\before.json .\after.json --pacing 120 --timing display --json
.\rustcapx-cli.exe merge .\before.json .\after.json --output .\group.json
.\rustcapx-cli.exe export .\group.json --format html --output .\group.html
.\rustcapx-cli.exe export .\aligned.json --run 1 --format sensors --output .\readings.csv
```

If a renderer might need PresentMon, add `--try-native-first` to a capture with an explicitly trusted console. This starts a fresh console recording only after a clean absence of native events, so the initial probe is outside the result. Permission failures, lost events and cancellations do not trigger fallback. This mode cannot request PC latency.

```powershell
.\rustcapx-cli.exe capture --try-native-first --presentmon C:\Tools\PresentMon.exe --pid 4242 --duration 60 --output auto.json
```

For an intentional live session choose exactly one of `capture --native` and `capture --presentmon <console.exe>`. Both require `--pid <number> --duration <seconds> --output <new.json>`. Native timing starts with the session. PresentMon timing starts with its first accepted frame. You can combine `--sensors`, `--logical-cpu` and `--hwinfo`. With any of them, `--sensor-ms` selects the sampling interval from 250 to 5,000 ms (default 500). Logical CPU counters have a 1,000 ms minimum. Only the console supports `--pc-latency`. Use Ctrl+C once to stop and finish. The second press discards the capture. Closing the console requests cancellation and cleanup, which can discard unsaved frames.

Desktop and CLI recordings made with PresentMon include the console filename, SHA-256 digest and numeric PE version in the capture metadata when available. The full path stays local. The digest identifies the file inspected at launch and does not verify its publisher. Images beyond the 32 MiB inspection limit have no digest or version.

PresentMon may take several seconds to deliver the first batch even when the target is already submitting frames. The desktop shows **Waiting for PresentMon** and the CLI announces the first usable frame. Before that point, stopping can leave nothing to save. The desktop progress bar, elapsed time, overlay and OBS output follow the span of received frames across swap chains. They can pause between batches. Startup time and time spent finishing the trace are outside that span. Use native DXGI for short tests when you only need Present timing.

CLI analysis JSON can contain local metadata. Use summary exports when preparing a report.

## Local MCP server

Point an MCP client's command at the absolute path of `rustcapx-mcp.exe`. Supply each selected CSV or JSON path as a separate argument. This example uses the synthetic recording from the repository.

```json
{
  "mcpServers": {
    "rustcapx": {
      "command": "C:/Tools/RustCapX/rustcapx-mcp.exe",
      "args": ["C:/Projects/rustcapx/fixtures/synthetic/recordings/SyntheticPresentMon.csv"]
    }
  }
}
```

The server uses standard input and output and opens no network listener. Your client may send the results to a model. With file arguments alone it exposes 15 read-only tools. Start with `rustcapx_list_sessions`. Session and run numbers start at 1. Synthetic examples cannot establish game performance.

| Task | Tools with the `rustcapx_` prefix |
| --- | --- |
| Inspect | `list_sessions`, `analyze_run`, `frame_samples`, `diagnostics`, `insights` |
| Find slow frames | `stutters`, `freezes`, `low_fps_windows` |
| Compare | `compare_runs`, `run_consistency`, `regressions` |
| Inspect timing and sensors | `frame_delivery`, `latency_coverage`, `sensor_summary`, `sensor_timeline` |

Additional access must be granted by whoever launches the server. A tool call cannot choose a file path, grant permissions or change the target process.

| Startup arguments | Additional tools and limits |
| --- | --- |
| `--library <folder>` instead of file arguments | `refresh_library` appends new local JSON and CSV files. Scans the top level, newest first. Restart to reload edited files. |
| `--allow-capture-pid 4242` | `start_capture` with `duration_s` from 1 to 300, `stop_capture`, `get_capture_status`. Requires that exact Windows process and existing ETW access. Poll for completion. Up to eight live sessions are retained in memory. |
| `--allow-sensors` | `get_live_sensor_snapshot` samples system counters on request. |
| `--profile <preferences.json>` | `get_settings`, `get_overlay` inspect visual fields of one existing file. |
| `--profile <preferences.json> --allow-visual-edits` | Also enables `set_settings` for appearance and reference FPS, and `edit_overlay` for visual layout. Close the desktop before editing. Changes apply on next launch. |

At startup the file budget is 64 recordings and 512 MiB total. Refreshing a library can bring the total to 96 recordings and 768 MiB. Unreadable files have a separate scan limit. If a refresh reports that it was limited, try again to continue or narrow the folder. Live sessions are separate. Profile tools require the desktop feature. A changed profile must be reopened before another edit. RustCapX keeps an empty lock file beside preferences to coordinate writers. To revoke access, stop the server and remove the relevant startup arguments before reconnecting.

## Measurement conventions

**Analysis → Insights** compares frame timing with available sensor readings in one-second buckets. A correlation is a clue to check in a matched run. It cannot identify the cause of a stall. CSV import preserves input, click-to-photon, instrumented latency and simulation intervals separately from measured PC latency (`MsPCLatency`). A frame-generation multiplier alone never labels a frame as generated.

- Timestamps are seconds. Intervals are milliseconds. Windows include both endpoints. Streams stay separate by process and swap chain. A supported table with intervals but no time column gets a reconstructed timeline and an import warning.
- **Present** uses recorded present intervals. **Display** uses positive display intervals. **Application** can use deltas between the timestamps of application frames across intervening generated frames. When labels cannot separate them the present series is the fallback. Treat unknown labels as inconclusive.
- Average FPS is `1000 × valid frame count / sum of interval milliseconds`. Missing and non-positive intervals do not increase the frame count. P1 FPS interpolates sorted rates using R-8. P99 ms interpolates durations. Since 0.6.0, the 1% low average is 1,000 divided by the mean duration in milliseconds of the slowest 1% of intervals. The R-8 rank sets how many intervals count, with a minimum of one. The same rule applies to 0.1% low. The 0.5.1 beta included every tie at the percentile boundary, which can raise the reported lows on capped runs.
- A very short run or selection can make a single slow frame look like a persistent problem. The analysis screen, comparisons, CLI text and HTML reports warn below 100 valid intervals for the 1% tail and below 1,000 for the 0.1% tail. These are minimum sample sizes. Longer, repeated runs give more reliable comparisons. The numerical CSV and JSON outputs keep their original values.
- Stutter time is the share of valid interval time above the moving stutter threshold. A fresh selection starts a fresh baseline. The frame budget shows both the fraction of frames that exceeded the period and the share of time in those frames. Mean successive change reveals alternating short and long intervals even when average FPS is steady.
- A frame counts as late only when it exceeds the budget by more than one microsecond. This avoids calling a rounded 16.667 ms interval late at 60 FPS. Raw durations, averages and percentiles retain their original precision.
- **Consistency** counts an absolute change between two consecutive valid durations only if both are selected. Gaps in present or application intervals break steps and streaks. Display timing follows successive measured display changes, which can span dropped presents. P99 change includes zero. A 10 ms frame at a 120 FPS target contributes 10 ms to time in late frames and about 1.67 ms to total excess. The 500 ms trend divides frames by summed time. Adaptive standard deviation compares instantaneous FPS to its local average.
- **Compare → Frame pacing** uses the same reference period on each full run. Use **Inspect** for the selected run's timeline. Mean step and P99 step have independent scales. The late-frame bar always runs from zero to 100%. The comparison never treats a boundary between runs as a frame-time step. On the CLI use `compare --pacing FPS` with separate runs, optionally with `--range START..END`. Combining that command with `--aggregate` is refused.
- A comparison needs one timing source. If all rows use the present fallback, `compare --json` reports the effective timing and the original request. When only some rows fall back, choose a common timing before comparing. Summary exports keep the individual sources and omit rankings in this case.
- A frame generation multiplier belongs to the recording. It cannot label individual rows. Bursts are only a hint. Neither value is used to invent a display interval or divide FPS into a supposed render rate. When the report warns about bursts, switch to **Display** if measured intervals exist.
- A sensor gap is distinct from a measured zero. Verify the selected power track and coverage before comparing FPS per 10 W.
- The HUD uses roughly one second of Present intervals for current FPS. Lows, percentiles and stutter use Display intervals when there are at least eight valid, non-dropped display samples, the most recent within half a second, and at least 95% coverage across both the rolling history and the last second. Otherwise they use Present timing. Built-in captions identify the clock. Imported captions keep their original text.
- The PC latency readout requires positive, finite instrumented measurements for at least 40% of rows in the last second. It clears after a one-second gap.
- Low FPS statistics require enough data. P1 and 1% low need 100 intervals. P0.2 and 0.2% low need 500. P0.1 and 0.1% low need 1,000. Lows and stutter use up to 1,500 recent frames. When several GPUs report, the HUD uses load to rule out an idle card if another is busy. It favors the previously selected GPU when it reports again. Each HUD update uses one adapter and leaves gaps in that adapter’s readings. The efficiency calculation also considers GPU load before selecting a power reading. These heuristics cannot prove which GPU rendered the game.

## Build from source

Use stable Rust 1.100 or newer for `x86_64-pc-windows-msvc`, Visual Studio C++ build tools and a Windows SDK. [RustBurner’s GPUI fork](https://github.com/soyjxck/gpui/tree/v0.3.0-hibiki.1) compiles Direct3D 11 shaders using the SDK’s `fxc.exe`. If the build cannot find it, check the SDK installation or set `GPUI_FXC_PATH` to the full path of that executable in your PowerShell session.

From the development checkout root, fetch the [locked registry and Git dependencies](SOURCE_BUNDLE.md#build-the-extracted-copy) once. The remaining commands can use `--offline` with a populated Cargo cache.

```powershell
cargo fetch --locked --target x86_64-pc-windows-msvc
cargo build --workspace --locked -j 1
cargo run --locked -j 1 --bin rustcapx
cargo build --release --locked -j 1
```

To build only the CLI and MCP server, use `cargo build --locked --no-default-features -j 1`. For a host application that only needs a HUD texture, enable the `hud` feature without the default `desktop` feature. The [host SDK](host-sdk/README.md) uses this smaller build and renders HUD pixels with `epaint` independently of GPUI.

For a release-profile build with dependency checks, see [Build the Windows programs](PACKAGING.md#build-the-windows-programs). The separate [Windows validation guide](WINDOWS_VALIDATION.md) explains the offline evidence checker and remaining live tests. The Rust application builds independently of the inherited solution. It does not provide the original account service, injection-based fullscreen overlay or privileged sensor services.

## Measure HUD work on a saved recording

```powershell
cargo run --release --locked -j 1 --example hud_cost -- fixtures/synthetic/recordings/SyntheticFrameView2x.csv
```

For a file with multiple streams, add `--run 1` or the number of the stream you need.
The example uses one warm-up and 20 timed updates at least 150 ms apart. It reports median,
95th percentile and maximum elapsed microseconds for statistics and default HUD rasterization
in memory at 100% scale. It excludes file loading, sampling hardware, the desktop window,
the Windows compositor and the game. Use these values to compare renderer changes. To measure
a game's FPS impact, repeat a matched scene with the actual overlay off and on.

Saved desktop measurements include the requested HUD state and OBS opt-in in
`metadata.rustcapx_desktop`. A HUD request cannot prove visibility. Benchmark series keep
different requests apart and skip runs in which the HUD was switched during recording.

## Offline verification

After [fetching the build dependencies](#build-from-source), run these checks from the repository root in Windows PowerShell. They use local test data and require no private release key.

```powershell
.\rust\tools\test_update_fetch.ps1
.\rust\tools\test_update_verification.ps1
cargo test --locked -j 1 --lib -- desktop::updates --test-threads=1
```

```powershell
cargo fmt --all --check
cargo clippy --workspace --locked --all-targets --all-features -j 1 -- -D warnings
cargo clippy --workspace --locked --all-targets --no-default-features -j 1 -- -D warnings
cargo test --workspace --locked --all-targets --all-features -j 1 -- --test-threads=1
cargo test --workspace --locked --all-targets --no-default-features -j 1 -- --test-threads=1
cargo test --workspace --locked --all-features --doc -j 1 -- --test-threads=1
cargo build --locked -j 1 --bin rustcapx-cli
python -B -X utf8 -m unittest discover -s rust/tools -p "test_*.py"
python -B rust/tools/verify_metrics.py
python -B rust/tools/check_pacing.py --keep
cargo run --release --locked -j 1 --features preview --example desktop_preview -- --output target/previews
```

The Python checks use the Python 3.11 standard library. Build the debug CLI before running the measurement scripts. The metrics check reads all nine generated CSV fixtures independently. Run `python -B rust/tools/generate_recordings.py --check` to verify their bytes. Tests marked as requiring original recordings or layouts are optional and need separate, locally supplied inputs.

The [source history check](SOURCE_BUNDLE.md#check-the-public-git-history) covers complete local Git checkouts.

The pacing check verifies two synthetic runs at 100 FPS, all three release policies after a stall and 6,000 simulated fractional-rate intervals. With `--keep` it prints the new `pacing-demo.json` path. Open that file and compare runs, then try **Consistency** at 100 FPS. Mean change is 0 ms on the steady run and 8 ms on the alternating one. See [source bundles](SOURCE_BUNDLE.md) to reproduce an independent checkout.

The preview example renders GPUI pages into offscreen Direct3D 11 textures. The renderer can use the WARP software adapter on machines without a GPU. These commands render the built-in **Harbor flythrough** in Hibiki Dusk (`dark`) and Hibiki Daylight (`light`) at 125% display scaling. The `--scale` option accepts 100 to 300 percent and defaults to 100. Width and height stay in output pixels.

```powershell
cargo run --release --locked -j 1 --features preview --example desktop_preview -- --page Analysis --theme dark --width 1586 --height 992 --scale 125 --output target/previews/dark
cargo run --release --locked -j 1 --features preview --example desktop_preview -- --page Analysis --theme light --width 1585 --height 992 --scale 125 --output target/previews/light
```

These previews check layout and readability. Live ETW delivery, driver telemetry, game compatibility, real display timing and floating HUD behavior still require [Windows testing](WINDOWS_VALIDATION.md).

### Optional check against CapFrameX

For compatibility testing only, point the following command at a separate, trusted [CapFrameX 1.9.3.3 source checkout](https://github.com/CXWorld/CapFrameX/tree/46f7632635c42618b958417e90d0a9fd4fa02134).

```powershell
python -B rust/tools/verify_legacy.py --capframex ..\CapFrameX
```

This check compiles the original record classes and isolated CSV reader methods in a folder under `target` using a .NET 10 or 11 SDK and its copy of Newtonsoft.Json. It never starts the original app. RustCapX builds and runs without this checkout or the .NET SDK.
