# Functional Test Plan

Manual test checklist to verify all features before release.
Mark each case **Pass / Fail / N/A** as you go.

---

## 1. First Launch

| # | Test | Expected |
|---|------|----------|
| 1.1 | Launch `revanced` with no config file | Starts without error; header shows `image: not built` |
| 1.2 | Header versions | CLI and patches show `—` when image not built |
| 1.3 | Dashboard layout | Five rows (p/d/u/s/q) with correct descriptions |
| 1.4 | Footer | Shows `p d u s q` hints |
| 1.5 | Settings auto-defaults | arch = `arm64-v8a`, proxy = empty, ADB path = `/sdcard/Download` |

---

## 2. Settings

| # | Test | Expected |
|---|------|----------|
| 2.1 | Open Settings (`s`) | Screen switches; Architecture block focused |
| 2.2 | Navigate arch with `↑↓` | Cursor moves; `●` stays on saved arch |
| 2.3 | Select different arch with `Enter` | `●` moves to new row immediately |
| 2.4 | Navigate to Proxy field | Border turns accent-coloured |
| 2.5 | Edit proxy with `Enter` | Cursor `█` appears; typing works |
| 2.6 | Clear proxy with `x` | Field shows `(empty)` |
| 2.7 | `Esc` inside editing | Editing stops; cursor stays on field |
| 2.8 | Navigate to ADB push path | Correct field highlighted |
| 2.9 | Edit ADB path | Value updates in real-time |
| 2.10 | Save with `q` | Returns to Dashboard; `config.toml` written |
| 2.11 | Re-open Settings | Previously saved values pre-filled |
| 2.12 | Dashboard status bar | Shows updated arch after save |

---

## 3. Update (Docker Image Build)

| # | Test | Expected |
|---|------|----------|
| 3.1 | Press `u` on Dashboard | Switches to Update screen; log starts |
| 3.2 | Log shows CLI + patches tags | e.g. `CLI 5.0.1 | patches 5.50.2` |
| 3.3 | Log streams Docker output | Lines appear in real-time |
| 3.4 | Successful build | Log ends with `✓ Done.`; image status = `built ✓` |
| 3.5 | Header updates | CLI and patches versions appear after build |
| 3.6 | `u` while busy | Key ignored; no double-spawn |
| 3.7 | Scroll log with `↑↓` | Scrolls through history |
| 3.8 | `q` during build | Ignored while busy |
| 3.9 | `q` after build | Returns to Dashboard |

---

## 4. Downloads — App List

| # | Test | Expected |
|---|------|----------|
| 4.1 | Press `d` on Dashboard | Downloads screen; app list loads |
| 4.2 | App list non-empty | Shows apps from `revanced-cli list-versions` |
| 4.3 | Downloadable apps | Show `↓` icon in green |
| 4.4 | Recommended version | Shown in yellow; `any` in green |
| 4.5 | Human names load | Names update from APKMirror RSS asynchronously |
| 4.6 | `/` opens search | Search bar appears at bottom |
| 4.7 | Typing filters list | Results update per character |
| 4.8 | `Esc` closes search | Bar hides; full list restores |
| 4.9 | No results message | `No results for "…"` shown |
| 4.10 | Press `d` again | List reuses cached data (no reload) |
| 4.11 | `q` back to Dashboard | No state corruption |
| 4.12 | App without APKMirror config | `↓` absent; Enter does nothing |

---

## 5. Downloads — Version Picker

| # | Test | Expected |
|---|------|----------|
| 5.1 | Select downloadable app, press `Enter` | Switches to version picker; versions load |
| 5.2 | Recommended version starred `★` | Highlighted in green |
| 5.3 | Navigate versions `↑↓` | Cursor moves |
| 5.4 | `/` filter | Filters by substring |
| 5.5 | No RSS results + Enter | Triggers APKMirror HTML search |
| 5.6 | `Searching APKMirror…` shown | Visible during search |
| 5.7 | HTML search returns results | List populates |
| 5.8 | `Esc` with no query | Returns to App List |
| 5.9 | `Esc` when entered from Library | Returns to Library (not App List) |

---

## 6. Download

| # | Test | Expected |
|---|------|----------|
| 6.1 | Select version, press `Enter` | Switches to Downloading screen |
| 6.2 | Progress bar appears | Shows filename + downloaded / total MB |
| 6.3 | Status text updates | `Fetching versions…` → `Fetching variants…` → `Downloading…` |
| 6.4 | Download completes | Switches to Library; file visible |
| 6.5 | Correct arch downloaded | Filename contains configured arch |
| 6.6 | Proxy used if configured | Download succeeds through proxy |
| 6.7 | Download with no internet | Error logged; returns to App List |
| 6.8 | File saved to `apks/` | Verifiable with `ls apks/` |

---

## 7. Library

| # | Test | Expected |
|---|------|----------|
| 7.1 | Press `p` on Dashboard | Library opens; files listed |
| 7.2 | Group headers | Files grouped by app name |
| 7.3 | Source files | No icon, normal style |
| 7.4 | Patched files | `✓` icon, green colour |
| 7.5 | Bundle files (APKS) | `⚠` icon, yellow |
| 7.6 | Status bar | Shows full filename of selected file |
| 7.7 | Navigate `↑↓` | Cursor skips header rows |
| 7.8 | Empty library | `No APKs found. Press d to download.` |

---

## 8. Patching

| # | Test | Expected |
|---|------|----------|
| 8.1 | Select source APK, `Enter` | Opens Patch Config screen |
| 8.2 | Patch list loads | All compatible patches shown |
| 8.3 | Enabled patches first | Sorted: enabled → disabled |
| 8.4 | `●` / `○` indicators | `●` = enabled (green); `○` = disabled (dim) |
| 8.5 | `Space` toggles patch | State flips instantly |
| 8.6 | `Enter` starts patching | Switches to Patching screen |
| 8.7 | Docker log streams | Lines appear with `│` prefix |
| 8.8 | Success | `✓ Done.`; output APK in `apks/output/` |
| 8.9 | Output APK appears in Library | With `✓` icon on next Library open |
| 8.10 | `Enter` on output/bundle file | Nothing happens (correctly ignored) |
| 8.11 | `Enter` on patch while loading | Ignored |

---

## 9. Library — Delete

| # | Test | Expected |
|---|------|----------|
| 9.1 | Press `x` on any file | Title changes to `Delete? [y confirm / any key cancel]`, border turns red |
| 9.2 | Press `y` | File deleted; library refreshes |
| 9.3 | Press any other key | Confirm dismissed; file intact |
| 9.4 | Press `Esc` | Same as above — dismissed |

---

## 10. Library — ADB Push (`a`)

| # | Test | Expected |
|---|------|----------|
| 10.1 | Press `a` with ADB path set and device connected | Toast `✓ Pushed to /sdcard/Download/…` appears |
| 10.2 | ADB path not set | Toast `✗ ADB push path not set — configure it in Settings` |
| 10.3 | Device not connected | Toast `✗ No adb device connected — connect device and enable USB debugging` |
| 10.4 | Remote path doesn't exist | Toast `✗ Remote path does not exist: /sdcard/Download` |
| 10.5 | Toast disappears after ~4 seconds | Clears automatically |
| 10.6 | Log on Dashboard | Push result also logged (navigable after the fact) |
| 10.7 | `a` while busy | Key ignored |

---

## 11. Library — ADB Install (`i`)

| # | Test | Expected |
|---|------|----------|
| 11.1 | Press `i` on any file | Install confirm popup appears centered |
| 11.2 | Popup shows App, Package, Version, Arch, Type, Size | All fields populated correctly |
| 11.3 | Press `y` or `Enter` | Install starts; popup closes |
| 11.4 | Successful install | Toast `✓ Installed successfully` |
| 11.5 | No device connected | Toast `✗ No adb device connected` |
| 11.6 | `pm install` failure (e.g. signature mismatch) | Toast shows `Failure [INSTALL_FAILED_…]` |
| 11.7 | Press `Esc` in popup | Popup closes; no install |
| 11.8 | Press any other key | Same — popup closes; no install |
| 11.9 | `Esc` while popup is open | Does NOT exit Library |

---

## 12. Library — Download from Library (`d`)

| # | Test | Expected |
|---|------|----------|
| 12.1 | Press `d` on file with known APKMirror config | Opens Version Picker directly |
| 12.2 | `Esc` from Version Picker | Returns to Library (not App List) |
| 12.3 | Press `d` on file without config | Falls back to App List |

---

## 13. Quit Guard

| # | Test | Expected |
|---|------|----------|
| 13.1 | Press `q` once on Dashboard | Footer changes to `q confirm quit`; app stays open |
| 13.2 | Press `q` again within 2 seconds | App exits |
| 13.3 | Press `q`, wait >2 seconds, press `q` again | Countdown resets; requires another `q` |
| 13.4 | Press `q`, then any other key | Guard cancelled; normal footer restores |
| 13.5 | `Ctrl+C` at any time | Exits immediately (no guard) |

---

## 14. Proxy

| # | Test | Expected |
|---|------|----------|
| 14.1 | `host:port` format | Treated as SOCKS5; DNS resolved through proxy |
| 14.2 | `socks5://host:port` | Same as above |
| 14.3 | `http://host:port` | Uses `--proxy` flag |
| 14.4 | Empty proxy | No proxy args passed to curl |
| 14.5 | Invalid proxy | curl error propagated to log / toast |

---

## 15. Config File

| # | Test | Expected |
|---|------|----------|
| 15.1 | Config written to `~/.config/revanced/config.toml` | File exists after first Settings save |
| 15.2 | Manual edit of `config.toml` is picked up on next launch | Values appear correctly |
| 15.3 | Legacy `apps.toml` migrated | Slugs imported into new format |
| 15.4 | Corrupt `config.toml` | Warning printed; falls back to defaults |
| 15.5 | `REVANCED_DIR` env var | work_dir resolves to that path |

---

## 16. Edge Cases

| # | Test | Expected |
|---|------|----------|
| 16.1 | Terminal resize during any screen | Layout reflows; no crash |
| 16.2 | Very long proxy URL in Settings | Truncated in display; full value saved |
| 16.3 | APK with legacy URL-encoded filename | Parsed correctly in Library |
| 16.4 | Library with 0 files | Empty state shown; `d` still works |
| 16.5 | Patch list empty for package | Empty PatchConfig; Enter still triggers patch |
| 16.6 | APKMirror unreachable | Error in log; Version Picker shows empty list |
| 16.7 | Docker not installed | `image: not built`; Update fails gracefully with error log |
| 16.8 | Two simultaneous patch/download attempts | Second key press ignored while `is_busy` |
