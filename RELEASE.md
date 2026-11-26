# GeoPoint — Windows release runbook

**Status: draft, and nothing in it has been run.** Version 0.1.3 exists as source
and a portable ZIP build script; **no installer has been built, installed,
upgraded, uninstalled or signed**. Every checklist step below is a plan to be
executed on a Windows machine and recorded, not a report of something that
passed.

Where this document states a path or a setting, it was read from the code
(`src-tauri/tauri.conf.json`, `crates/geopoint-app/src/startup.rs`,
`crates/geopoint-app/src/lib.rs`) or from `TECHNICAL_DECISIONS.md` ADR-016.
Where it states what Windows or the installer *will* do, it is an expectation
to be confirmed by the checklist.

---

## 1. What is being released

| | |
|---|---|
| Product | GeoPoint — export the KMZ for an area |
| Version | 0.1.3 (pre-release) |
| Bundle identifier | `com.geopoint.desktop` |
| Target OS | Windows 10 22H2 x64, Windows 11 x64 |
| Installer formats configured | NSIS `-setup.exe` and MSI (both unbuilt) |
| Install mode | `currentUser` — no administrator prompt |
| WebView2 | `embedBootstrapper` (~1.8 MB; no download needed when the runtime is already present) |
| Signing | **none** — the build is unsigned |
| Portable alternative | `scripts/build-windows.sh` produces `artifacts/GeoPoint-windows-x64.zip` with `GeoPoint.exe`, `WebView2Loader.dll` and `START-HERE.txt` |

Tauri's expected artefact names for this version are
`GeoPoint_0.1.3_x64-setup.exe` and `GeoPoint_0.1.3_x64_en-US.msi`; confirm them at
build time rather than trusting this line.

**Licence page:** `tauri.conf.json` currently has no `licenseFile` and no
publisher/copyright metadata. If the release keeps those empty, the installer
shows no licence page and Windows shows "Unknown publisher". That is a decision
for the release, not something this document can fix; see §9.

---

## 2. Install notes

### Requirements

* Windows 10 22H2 or Windows 11, x64.
* Microsoft Edge WebView2 Runtime. Windows 11 and Windows 10 1803+ normally have
  it; the installer's embedded bootstrapper fetches it when missing, which needs
  an internet connection for that one step.
* No Rust, Visual Studio, Node or Git. No administrator account.
* No GDAL, PROJ or VC++ redistributable is required by the current build.

### Steps

1. Check the download: compare the SHA-256 of the `.exe` with the published
   value (`Get-FileHash .\GeoPoint_0.1.3_x64-setup.exe -Algorithm SHA256`).
2. Run the installer as a normal user. Expect no UAC prompt (the `currentUser`
   mode installs under `%LOCALAPPDATA%`). **The exact install folder is not
   asserted here:** read it from the installer's summary page and record it in
   the checklist.
3. Windows will show a SmartScreen warning because the file is unsigned — see
   §3 before clicking anything.
4. Finish the installer, launch GeoPoint from the Start menu.
5. First launch creates the data folder described in §4. An empty library is
   normal; import a KMZ to check the round trip.

### What the installer touches

* The install directory under `%LOCALAPPDATA%` (program files and the
  uninstaller).
* A Start-menu shortcut.
* An entry in Settings → Apps.
* Windows' own WebView2 runtime, only if it was missing.

It does **not** write to the data folder until the app is first started. That
separation is the point of ADR-016: upgrades replace program files and leave
user data alone.

### Portable ZIP

The ZIP is not an installer: keep its files together and run `GeoPoint.exe`. It
writes the same data folder, so a portable run and an installed run share one
library. `START-HERE.txt` in the ZIP carries the short version of §2–§3.

---

## 3. SmartScreen and Smart App Control

The build is unsigned, so Windows cannot identify a publisher. Expect this on
first run of the installer (and sometimes the portable exe):

1. A blue "Windows protected your PC" panel: **More info → Run anyway**.
2. If the button is absent, the file was blocked by policy rather than
   reputation; do not work around a managed machine's policy.
3. Windows 11 with **Smart App Control** enabled can refuse an unsigned
   application outright, with no "Run anyway". That is a documented limitation,
   not a bug: turning Smart App Control off is a system-wide security change the
   user has to make deliberately (Settings → Privacy & security → Windows
   Security → App & browser control → Smart App Control). A signed build is the
   only real fix, and it needs a paid certificate.
4. Microsoft Defender may also scan a freshly downloaded unsigned EXE; that is
   normal and is not the same as a detection. If Defender *detects* something,
   stop: the file is not the build you think it is.

A warning that has to be clicked through is acceptable for a personal build. A
**block** on a machine where Smart App Control is on is acceptable only if it is
written down as a limitation; both are exit-criteria items in §8.

---

## 4. Data locations

The data root is Tauri's app-data directory for the bundle identifier, computed
by `startup::data_dir_for` as `%APPDATA%` joined with `com.geopoint.desktop`:

```
%APPDATA%\com.geopoint.desktop\
  library.db              SQLite index (WAL; also library.db-wal, library.db-shm)
  originals\<sha256>.kmz  imported archives, content-addressed, the source of truth
  exports\                default folder offered when saving an export
  scratch\                decoding workspace; wiped on every start
  logs\startup.log        one line per startup stage (rotates to startup.1.log)
  logs\                   crash reports from the panic hook
  prefs.json              units, basemap, last selection, window preferences
  instance.lock           single-instance lock, released by the OS
```

Notes that matter for support:

* `library.db` is **derived**: everything in it can be rebuilt by re-importing
  the files in `originals\`. `originals\` cannot be rebuilt from the index.
* Importing the same archive twice is detected by content hash, so a re-import
  after losing `library.db` recreates the dataset rather than duplicating it.
* `scratch\` may be deleted at any time; it is emptied on start anyway.
* `exports\` is only a default. Exported files are ordinary files wherever the
  user saved them; deleting the app does not delete them.
* Each Windows account has its own `%APPDATA%`, so two users see two libraries.

**Where this differs from the architecture document:** `PROJECT_ARCHITECTURE.md`
§13 describes a richer planned layout (`config.json`, `datasets\`, `selections\`,
`backups\`, `cache\tiles\`, a relocatable root). The current code has none of
those; settings live in `prefs.json`, there is no tile cache, no backup folder
and no relocation setting. This document describes what ships today. The
architecture text should be corrected when those features exist or are dropped.

---

## 5. Backup and restore

**There is no backup feature.** No `backups\` folder, no `.geopointbackup`
format, no pre-migration snapshot and no in-app restore. The architecture
describes them as planned; the code does not implement them. Backups are manual
folder copies, done here.

### Back up

1. Quit GeoPoint. Do not copy `library.db` while the app is running: SQLite's
   WAL means a live copy can be inconsistent, and the lock file will be stale.
2. Copy the whole `%APPDATA%\com.geopoint.desktop` folder, including
   `library.db-wal` and `library.db-shm` if present.
3. Store it somewhere else (another drive, a network share, an archive). Keep
   the folder name; restore expects it.
4. Optional but cheap: record `Get-FileHash` for every file in `originals\` so a
   later restore can prove the archives are byte-identical.

Copying `originals\` is the expensive part. A "database only" copy is a valid
lightweight backup *if* the originals are kept elsewhere unchanged: the index
can be rebuilt by re-importing them, but the dataset names, import reports and
any settings about them would be lost.

### Restore

1. Quit GeoPoint.
2. Move the current `%APPDATA%\com.geopoint.desktop` aside (do not delete it
   until the restore is verified).
3. Copy the backup into `%APPDATA%\` so the folder is again
   `com.geopoint.desktop`.
4. Start GeoPoint. The dataset list should match the backup; open one and check
   counts and a measurement.
5. If the app refuses to start or the library looks empty, put the old folder
   back and stop — a partial restore is worse than the state you started from.

### Partial losses

| Lost | Effect | Recovery |
|---|---|---|
| `library.db` (and WAL) | Dataset list is empty; `originals\` still holds the data | Re-import the files from `originals\`; content hashes deduplicate them |
| `originals\` | Index still lists features, but export and validation cannot read the source | Re-import the original KMZ files from wherever they came from; nothing can rebuild them from the index |
| `prefs.json` | Units, basemap and window preferences reset | None needed; defaults are used |
| `exports\` | Nothing | Exports are copies; the index is unaffected |
| `logs\` | No crash or startup history | Recreated on next start |

---

## 6. Upgrade and downgrade behaviour

### Upgrade

Installing a newer build over an older one replaces program files and leaves the
data folder untouched. On first start after an upgrade, the index is migrated in
place: `SCHEMA_VERSION` is 6, and an index written by any earlier build is
re-measured from its own indexed geometry (no source file, no re-import). That
one-time pass costs roughly 0.6–0.7 s per 100 000 features, measured on the
development VM.

**There is no pre-migration backup** — the plan's Phase 7 work item asks for one,
and this build does not make it. Back up manually before upgrading (§5).

### Downgrade

**Downgrade is not refused.** An older build opening a v6 index runs its own
migration rule, writes its older version number back into the database, and
carries on. The data survives, but areas are then computed by whichever build is
running, and the next upgrade re-runs the migration. The architecture and plan
both say "downgrade refused"; that is not implemented. Treat downgrade as
unsupported and restore from a backup instead.

---

## 7. Known limitations

User-facing, current as of 0.1.3:

1. **Unsigned.** SmartScreen warning on first run; Smart App Control can block
   the app outright (§3).
2. **No installer has been built or tested.** This runbook is the test plan.
3. **No built-in backup or restore**, and no pre-migration snapshot (§5, §6).
4. **Downgrade is not refused** and silently re-stamps the schema (§6).
5. **No GPS or address search.** Radius and drawn-polygon selection work; the
   search phase's GPS and geocoding pieces are not built.
6. **The basemap needs the internet** for OpenStreetMap tiles. There is an
   offline grid mode, and there is no tile cache: panning re-requests tiles.
7. **Measurements are local approximations.** Area projects each ring onto a
   local plane with WGS84 radii (within 0.1% of GeographicLib for parcel-sized
   rings); length is spherical haversine. Neither is a geodetic survey result,
   and both degrade for very large or polar polygons.
8. **KMZ clipping supports convex regions only.** A concave drawn region is
   refused rather than clipped incorrectly; circle clipping is supported.
9. **The PDF report has no map snapshot.** It is generated from the index so it
   can be produced without a window; the document says so.
10. **No file from this app has been opened in Excel, Google Earth or a PDF
    reader** during development. The writers are checked by reading the files
    back programmatically, which is not the same thing. This is Phase 6's open
    exit criterion and one of the checklist steps below.
11. **Windows-only release.** Linux and macOS builds are not configured or
    tested.
12. **0.1.3 is a pre-release.** Data formats may change between pre-release
    builds; the schema migration handles the index, not external tooling.

---

## 8. Clean-VM checklists

Run each on **both** Windows 10 22H2 x64 and Windows 11 x64, from a clean
snapshot with no Rust/VS/Node and no previous GeoPoint. Record OS build,
WebView2 version, installer filename, SHA-256, date and tester.

Useful checks before starting, in PowerShell:

```powershell
[Environment]::OSVersion.Version                 # OS build
(Get-Item "$env:LOCALAPPDATA\Microsoft\EdgeWebView\Application\*\msedgewebview2.exe").VersionInfo.FileVersion
Get-FileHash .\GeoPoint_<version>_x64-setup.exe -Algorithm SHA256
```

### A. Install

| # | Step | Expected | Record |
|---|---|---|---|
| A1 | Run the installer as a standard user | No UAC prompt; SmartScreen handling per §3 | Warning shown? Run anyway available? |
| A2 | Note the install folder from the installer | Under `%LOCALAPPDATA%`, no admin-owned path | Exact path |
| A3 | Launch from Start menu | Window opens with the map, no blank webview | Launch time (cold), window shown? |
| A4 | Inspect `%APPDATA%\com.geopoint.desktop` | Folder created with `library.db`, `originals\`, `exports\`, `scratch\`, `logs\`, `instance.lock`; `prefs.json` appears after the first preference change | Files present |
| A5 | Import a small KMZ fixture | Feature count matches; map shows it; explorer lists it | Counts, import time |
| A6 | Export KMZ, CSV, XLSX, PDF, summary for an area | Files written; counts match the preview | Exported sizes |
| A7 | **Open each export in its real application** (Excel, Google Earth, a PDF reader) | Opens without repair prompts; content matches the summary | Result per format — this closes Phase 6's open criterion |
| A8 | Change units and basemap, restart | Preferences persist (`prefs.json`) | Persisted? |
| A9 | Launch a second copy | "GeoPoint is already running" dialog; second window exits | Behaviour |
| A10 | Idle with the window open | No runaway CPU; memory recorded | Idle RAM MB |
| A11 | Delete the WebView2 runtime (snapshot first) and re-run the installer with network | Bootstrapper installs the runtime, app launches | Worked offline? (expected no) |

Also record **installer size** and **portable ZIP size**, and **warm launch
time** on the second start.

### B. Upgrade (v1 → v2)

This needs two builds. Until a second version exists, use 0.1.3 as v1 and the
next build as v2; the steps are the same.

| # | Step | Expected | Record |
|---|---|---|---|
| B1 | Snapshot the VM after A5–A8: v1 installed, one dataset imported, prefs changed | — | Snapshot name |
| B2 | Record the data folder: dataset count, feature count, `originals\` hashes, `library.db` size, `PRAGMA user_version` (optional, with sqlite3 or DB Browser) | — | Values |
| B3 | Run the v2 installer over v1, without uninstalling | Same install folder; no UAC; data folder untouched | Install folder same? |
| B4 | Launch v2 | Dataset still listed; counts and measurements match B2 | Matches? |
| B5 | Check the migration | `user_version` = 6; reopening the app is fast (migration runs once) | Version, second-open time |
| B6 | Verify origins | `Get-FileHash` of every file in `originals\` equals B2 | All identical? |
| B7 | Export again | Works, and numbers agree with the explorer | Works? |
| B8 | Downgrade: install v1 over v2 | **Not refused** (known limitation). Data intact; version stamp changes; v2 re-migrates later | What happened |
| B9 | Restore from the B1 snapshot if B8 left the VM in an odd state | — | — |

### C. Uninstall

| # | Step | Expected | Record |
|---|---|---|---|
| C1 | Record the data folder tree and hashes again | — | Snapshot of hashes |
| C2 | Uninstall via Settings → Apps (or the uninstaller in the install folder) | Install folder and Start-menu shortcut removed; entry gone | Removed? |
| C3 | Check `%APPDATA%\com.geopoint.desktop` | Still present, byte-identical to C1 | Intact? |
| C4 | Reinstall the same version and launch | Dataset reconnects without re-importing | Reconnected? |
| C5 | If the installer offers to delete app data, read the prompt | Data is only deleted when explicitly chosen | Prompt text, choice |
| C6 | Uninstall again and confirm user data remains | Same as C3 | Intact? |

### Measurements to publish

| Metric | Where from | Value |
|---|---|---|
| Installer size (NSIS), MSI size | File properties | not measured |
| Portable ZIP size | File properties | not measured |
| Cold launch (first ever start), warm launch | Stopwatch from click to map interactive | not measured |
| Idle memory with a dataset loaded | Task Manager / Resource Monitor | not measured |
| Import time for the fixture | App progress panel | not measured |

---

## 9. What is still missing before this is a release

1. Build the NSIS and MSI artefacts (`npm run tauri build`) on Windows, or the
   portable ZIP on Linux (§2).
2. Decide on signing. Unsigned is documented above; a shared build needs an OV
   certificate, and that changes §3 from "run anyway" to "no warning".
3. Fill in `publisher`, `copyright` and, if wanted, `licenseFile` in
   `src-tauri/tauri.conf.json`; otherwise Windows reports an unknown publisher
   and there is no attribution page (ADR-016 asks for one).
4. Produce `THIRD_PARTY_NOTICES.md` from the licence audit (ADR-017) as a build
   artefact.
5. Add the pre-migration backup and the downgrade refusal the plan promises, or
   amend the plan to drop them. Until then §5–§6 describe manual backups and an
   unsupported downgrade.
6. Correct `PROJECT_ARCHITECTURE.md` §13/§14 where it describes storage and
   upgrade behaviour the code does not have.
7. Execute §8 on clean VMs and record the numbers; only then can Phase 7's exit
   criteria be checked.
