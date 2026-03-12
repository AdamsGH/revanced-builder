# revanced

A terminal tool for downloading, patching, and sideloading Android APKs via [ReVanced](https://revanced.app).  
Ships a full ratatui TUI and a CLI that does the same things without it.

**No Java on the host.** ReVanced CLI runs inside Docker (`eclipse-temurin:17-jre-alpine`).

---

## Requirements

- Rust (stable) — to build the binary
- Docker — to run ReVanced CLI and apply patches
- `curl`, `unzip` — used for APK downloads and APKS bundles
- `adb` (optional) — push/install to a connected device
- A SOCKS5 or HTTP proxy (optional) — APKMirror can be geo-restricted

---

## Install

```sh
git clone https://github.com/you/revanced
cd revanced
just install        # builds release binary, symlinks to /usr/local/bin/revanced
revanced update     # pulls latest ReVanced CLI + patches, builds Docker image
```

Or without `just`:

```sh
cargo build --release
sudo ln -sf "$(pwd)/target/release/revanced" /usr/local/bin/revanced
```

---

## TUI

```sh
revanced            # launches TUI (default when no subcommand given)
```

| Screen | How to reach | What it does |
|---|---|---|
| Dashboard | startup | overview, status, navigation hints |
| Update | `u` | build / rebuild Docker image, streaming log |
| Downloads | `d` | pick app → version → download APK from APKMirror |
| Library | `p` | all APKs in `apks/`, grouped by app |
| Patch Config | `Enter` on source APK | toggle patches, then patch |
| Patching | `Enter` in Patch Config | streaming Docker log |
| Settings | `s` | arch, proxy, ADB push path |

**Library actions** (when a file is selected):

| Key | Action |
|---|---|
| `Enter` | open Patch Config (source APKs only) |
| `d` | re-download this app (version picker) |
| `a` | `adb push` to configured device path |
| `i` | `adb install` (shows confirm popup with installed version and arch check) |
| `x` | delete with confirmation |

---

## CLI

```sh
revanced status                                    # image versions, ADB device, library count
revanced update [--force]                          # build / force-rebuild Docker image
revanced download <package> [--arch] [--version]   # download APK from APKMirror
revanced download <package> --list                 # list available versions
revanced patch <apk|package> [--dry-run]           # patch using saved selection
revanced patch <apk> --enable p1,p2 --disable p3   # override patch selection
revanced list <package> [--enabled] [--filter str] # list patches
revanced versions [package]                        # recommended versions from patches
revanced push <file|package>  [--dest /path]       # adb push
revanced install <file|package>                    # adb install (routes .apks automatically)
revanced config show                               # print current config
revanced config set arch arm64-v8a                 # set a value and save
```

Package arguments accept either a full package name (`com.google.android.youtube`) or the short name matched against files in `apks/` (`youtube`).

---

## Configuration

Config lives at `~/.config/revanced/config.toml`.  
Edit manually or via `revanced config set` / the Settings screen in TUI.

```toml
arch = "arm64-v8a"          # arm64-v8a | armeabi-v7a | x86_64 | x86
proxy = "10.0.0.1:1080"     # host:port → socks5; http://host:port → http proxy
adb_path = "/sdcard/Download"

[apps.com.google.android.youtube]
org  = "google-inc"
repo = "youtube"

[apps.com.google.android.apps.youtube.music]
org  = "google-inc"
repo = "youtube-music"

[patches.com.google.android.youtube]
enabled  = ["Return YouTube Dislike"]   # patches enabled on top of defaults
disabled = ["Theme"]                    # patches disabled from defaults
```

`arch` controls which APK variant is downloaded and is shown in the install-confirm popup to warn on mismatch.  
`proxy` is passed to every `curl` call — APKMirror enforces geo-restrictions.

---

## How it works

```
APKMirror RSS feed
    → version list
    → variant page (HTML scrape) → arch/bundle detection
    → two-hop URL resolution (downloadButton → key= link → CDN)
    → curl download to apks/

Docker run
    → eclipse-temurin:17-jre-alpine
    → revanced-cli --patch /input/<apk> --out /output/<apk>
    → patched APK appears in apks/output/

adb push / adb install-multiple
    → push to /sdcard/Download or custom path
    → install via adb install -r or adb install-multiple (APKS bundles)
```

Image versions are baked as Docker labels (`revanced.cli.version`, `revanced.patches.version`) and read back via `docker inspect` to detect when an update is needed.

---

## Project layout

```
src/
  main.rs          entry point (25 lines)
  cli.rs           all CLI commands
  tui/
    mod.rs         terminal setup
    app.rs         state, event loop, async tasks
    ui.rs          ratatui rendering
    events.rs      event type re-exports
  apkmirror.rs     RSS feed, HTML scraping, download
  docker.rs        image build, patch run, version parsing
  adb.rs           device detection, push, install, APKS bundles
  config.rs        config.toml, patch selection persistence
  github.rs        latest release fetching
Dockerfile
docker-entrypoint.sh
justfile
```
