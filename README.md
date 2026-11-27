# GeoPoint

A Windows desktop app for cutting a large KMZ/KML file down to one area and exporting it. Import a
file, pick the area on the map (a radius or a traced outline), preview what falls inside, then export
a standalone KMZ — plus CSV, XLSX, PDF and a printable summary. The original file is never modified
and nothing leaves the computer.

Tauri 2 (Rust) shell, React + MapLibre in the window.

## Download

**[Latest release →](https://github.com/aipiary045-spec/geopoint-desktop/releases/latest)**

| File | What it is |
|---|---|
| `GeoPoint-windows-x64-setup.exe` | The installer. Double-click and click through. Installs for the current user (no admin rights), adds Start-menu and desktop shortcuts, and installs Microsoft Edge WebView2 first if the machine doesn't already have it. This is the file to send to another computer. |
| `GeoPoint-windows-x64.zip` | The portable folder: `GeoPoint.exe`, `WebView2Loader.dll`, `START-HERE.txt`. Unzip anywhere and run the exe. The machine must already have WebView2 — Windows 11 does, a fully updated Windows 10 does. |

Neither file is code-signed, so Windows shows "Windows protected your PC" on first run:
**More info → Run anyway**. Windows 11 with Smart App Control switched on can refuse an unsigned app
outright; that needs a paid signing certificate, not a change to the app.

Each release is built by `.github/workflows/windows-build.yml` on a Windows runner from the tagged
commit, and the release notes for that version say what changed.

## Working on it

```sh
npm ci
npm run dev     # the interface in a browser, on demo data — no Rust, no WebView needed
npm test        # front-end unit tests
npm run build   # tsc + vite build
cargo test --workspace
npx tauri dev   # the real desktop window (needs the Rust toolchain and WebView2)
```

The browser dev server runs in demo mode: fourteen fictional features, no import or export. The
desktop window uses the real library and file commands.

```sh
npx tauri build --bundles nsis --features custom-protocol
```

`--features custom-protocol` is what embeds the built front end in the exe; a release build refuses to
compile without it, because without it the window opens on the dev-server URL and shows a refused
connection.

## Where things are

| Path | What |
|---|---|
| `src/` | The window: `App.tsx` (map, area panel, explorer), `styles.css`, `api.ts` (the invoke bridge). |
| `crates/geopoint-core`, `crates/geopoint-app` | KMZ/KML parsing, area maths, the library, the five export writers. |
| `src-tauri/` | The Tauri shell — its own Cargo workspace, Windows-only. |
| `TECHNICAL_DECISIONS.md` | Every design decision, with the reasoning (ADRs). |
| `DEVELOPMENT_PLAN.md` | The work log: what changed, what was verified, what was not. |
| `RELEASE.md` | The release runbook and the current known limitations. |
| `PROJECT_ARCHITECTURE.md` | The wider architecture, including parts that are still planned. |
