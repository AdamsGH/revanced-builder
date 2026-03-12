use super::app::{App, LogLevel, Screen};
use crate::config::KNOWN_ARCHES;
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, Borders, Cell, Gauge, List, ListItem, ListState,
        Paragraph, Row, Table, TableState,
    },
    Frame,
};

const ACCENT: Color = Color::Rgb(255, 87, 51);
const DIM:    Color = Color::Rgb(100, 100, 120);
const OK:     Color = Color::Rgb(80, 200, 120);
const WARN:   Color = Color::Rgb(255, 200, 50);
const ERR:    Color = Color::Rgb(220, 60, 60);
const DOCKER: Color = Color::Rgb(100, 180, 255);
const SEL_FG: Color = Color::Black;

// ============================================================================
// Entry point
// ============================================================================

pub fn draw(f: &mut Frame, app: &App) {
    let area = f.area();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(0), Constraint::Length(1)])
        .split(area);

    draw_header(f, app, chunks[0]);

    match app.screen {
        Screen::Dashboard        => draw_dashboard(f, app, chunks[1]),
        Screen::Library          => draw_library(f, app, chunks[1]),
        Screen::PatchConfig      => draw_patch_config(f, app, chunks[1]),
        Screen::Patching         => draw_log(f, app, chunks[1]),
        Screen::AppList          => draw_app_list(f, app, chunks[1]),
        Screen::ApkVersionPicker => draw_version_picker(f, app, chunks[1]),
        Screen::Downloading      => draw_downloading(f, app, chunks[1]),
        Screen::Update           => draw_log(f, app, chunks[1]),
        Screen::Settings         => draw_settings(f, app, chunks[1]),
    }

    draw_footer(f, app, chunks[2]);

    if let Some((msg, is_error, shown_at)) = &app.status_msg {
        if shown_at.elapsed().as_secs() < 4 {
            draw_toast(f, msg, *is_error, area);
        }
    }
}

// ============================================================================
// Header
// ============================================================================

fn draw_header(f: &mut Frame, app: &App, area: Rect) {
    // Show update indicator if image is outdated
    let image_outdated = app.image_exists
        && !app.cli_version.is_empty() && app.cli_version != "—"
        && !app.image_cli.is_empty()
        && (strip_v(&app.image_cli)     != strip_v(&app.cli_version)
        ||  strip_v(&app.image_patches) != strip_v(&app.patches_version));

    let mut spans = vec![
        Span::styled("  ReVanced Builder", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
        Span::styled("  │  ", Style::default().fg(DIM)),
    ];
    if image_outdated {
        // Image lags behind — show old → new
        spans.extend([
            Span::styled(&app.image_cli, Style::default().fg(WARN)),
            Span::styled(" / ", Style::default().fg(DIM)),
            Span::styled(&app.image_patches, Style::default().fg(WARN)),
            Span::styled("  →  ", Style::default().fg(DIM)),
            Span::styled(strip_v(&app.cli_version).to_string(), Style::default().fg(OK)),
            Span::styled(" / ", Style::default().fg(DIM)),
            Span::styled(strip_v(&app.patches_version).to_string(), Style::default().fg(OK)),
            Span::styled("  ↑ update available", Style::default().fg(WARN).add_modifier(Modifier::BOLD)),
        ]);
    } else if !app.image_cli.is_empty() {
        // Up to date — one version is enough
        spans.extend([
            Span::styled(&app.image_cli, Style::default().fg(OK)),
            Span::styled(" / ", Style::default().fg(DIM)),
            Span::styled(&app.image_patches, Style::default().fg(OK)),
        ]);
    } else {
        // Image not built yet — show GitHub versions dimmed
        spans.extend([
            Span::styled(strip_v(&app.cli_version).to_string(), Style::default().fg(DIM)),
            Span::styled(" / ", Style::default().fg(DIM)),
            Span::styled(strip_v(&app.patches_version).to_string(), Style::default().fg(DIM)),
        ]);
    }
    spans.extend([
        Span::styled("  │  ", Style::default().fg(DIM)),
        Span::raw("image: "),
        if app.image_exists {
            Span::styled(&app.image_status, Style::default().fg(OK))
        } else {
            Span::styled(&app.image_status, Style::default().fg(ERR))
        },
        Span::styled("  │  ", Style::default().fg(DIM)),
        Span::raw("adb: "),
        match &app.adb_device {
            Some(serial) => Span::styled(serial.as_str(), Style::default().fg(OK)),
            None         => Span::styled("no device", Style::default().fg(DIM)),
        },
    ]);
    f.render_widget(
        Paragraph::new(Line::from(spans))
            .block(Block::default().borders(Borders::ALL).border_style(Style::default().fg(ACCENT))),
        area,
    );
}

// ============================================================================
// Dashboard
// ============================================================================

fn draw_dashboard(f: &mut Frame, app: &App, area: Rect) {
    let cfg = crate::config::global_config();
    let proxy_label = if cfg.proxy.is_empty() {
        Span::styled("none", Style::default().fg(DIM))
    } else {
        Span::styled(cfg.proxy.clone(), Style::default().fg(OK))
    };

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(0), Constraint::Length(4)])
        .split(area);

    let rows = vec![
        Row::new(vec![
            Cell::from(kbd("p")),
            Cell::from(Span::styled("Patcher", Style::default().add_modifier(Modifier::BOLD))),
            Cell::from(Span::styled("Browse local APKs, configure patches, patch", Style::default().fg(DIM))),
        ]),
        Row::new(vec![
            Cell::from(kbd("d")),
            Cell::from(Span::styled("Downloads", Style::default().add_modifier(Modifier::BOLD))),
            Cell::from(Span::styled("Download APKs from APKMirror", Style::default().fg(DIM))),
        ]),
        Row::new(vec![
            Cell::from(kbd("u")),
            Cell::from(Span::styled("Update image", Style::default().add_modifier(Modifier::BOLD))),
            Cell::from(if app.image_exists {
                Span::styled("Pull latest CLI + patches, rebuild Docker image", Style::default().fg(DIM))
            } else {
                Span::styled("Docker image not built — run this first", Style::default().fg(WARN))
            }),
        ]),
        Row::new(vec![
            Cell::from(kbd("s")),
            Cell::from(Span::styled("Settings", Style::default().add_modifier(Modifier::BOLD))),
            Cell::from(Span::styled("arch, proxy", Style::default().fg(DIM))),
        ]),
        Row::new(vec![
            Cell::from(kbd("q")),
            Cell::from(Span::styled("Quit", Style::default())),
            Cell::from(Span::raw("")),
        ]),
    ];

    let table = Table::new(rows, [Constraint::Length(5), Constraint::Length(16), Constraint::Min(0)])
        .block(Block::default().title(" Commands ").borders(Borders::ALL).border_style(Style::default().fg(DIM)));
    f.render_widget(table, chunks[0]);

    // Status bar: current arch + proxy
    let status = Line::from(vec![
        Span::styled("  arch: ", Style::default().fg(DIM)),
        Span::styled(cfg.arch.clone(), Style::default().fg(WARN).add_modifier(Modifier::BOLD)),
        Span::styled("   proxy: ", Style::default().fg(DIM)),
        proxy_label,
    ]);
    f.render_widget(
        Paragraph::new(status)
            .block(Block::default().borders(Borders::ALL).border_style(Style::default().fg(DIM))),
        chunks[1],
    );
}

// ============================================================================
// Library
// ============================================================================

fn draw_library(f: &mut Frame, app: &App, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(0), Constraint::Length(3)])
        .split(area);

    let (hint, border_color) = if app.lib_delete_confirm {
        (" Delete? [y confirm / any key cancel] ", ERR)
    } else {
        (" Library ", ACCENT)
    };

    let block = Block::default()
        .title(hint)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(border_color));

    if app.lib_files.is_empty() {
        f.render_widget(
            Paragraph::new(vec![
                Line::from(Span::styled("  No APKs found.", Style::default().fg(DIM))),
                Line::from(Span::styled("  Press  d  to download from APKMirror.", Style::default().fg(DIM))),
            ]).block(block),
            chunks[0],
        );
    } else {
        // Build rows with group headers between different packages.
        // Track a mapping from visual row index → lib_files index for selection.
        let mut rows: Vec<Row> = Vec::new();
        let mut row_to_file: Vec<Option<usize>> = Vec::new(); // None = header row
        let mut last_pkg = "";

        for (i, file) in app.lib_files.iter().enumerate() {
            // Group header when package changes
            if file.package != last_pkg {
                last_pkg = &file.package;
                rows.push(
                    Row::new(vec![
                        Cell::from(""),
                        Cell::from(Span::styled(
                            format!("── {} ", file.display_name),
                            Style::default().fg(DIM).add_modifier(Modifier::BOLD),
                        )),
                        Cell::from(""), Cell::from(""), Cell::from(""),
                    ])
                    .style(Style::default().fg(DIM))
                );
                row_to_file.push(None);
            }

            let sel  = i == app.lib_sel;
            let base = sel_style(sel);

            let (icon, icon_color) = if file.is_output { ("✓", OK) }
                                     else if file.is_bundle { ("⚠", WARN) }
                                     else { (" ", DIM) };
            let icon_style = if sel { base } else { Style::default().fg(icon_color) };
            let name_style = if sel { base } else if file.is_output { Style::default().fg(OK) } else { Style::default() };

            rows.push(Row::new(vec![
                Cell::from(Span::styled(icon,                  icon_style)),
                Cell::from(Span::styled("  ".to_string() + if file.is_output { "patched" } else { "source" },
                    if sel { base } else { Style::default().fg(DIM) })),
                Cell::from(Span::styled(file.version.clone(),  if sel { base } else { Style::default().fg(WARN) })),
                Cell::from(Span::styled(file.arch.clone(),     if sel { base } else { Style::default().fg(DIM) })),
                Cell::from(Span::styled(
                    format!("{:.1} MB", file.size_mb),
                    if sel { base } else { name_style },
                )),
            ]));
            row_to_file.push(Some(i));
        }

        // Find visual row for current lib_sel
        let visual_sel = row_to_file.iter()
            .position(|r| *r == Some(app.lib_sel))
            .unwrap_or(0);

        let mut state = TableState::default();
        state.select(Some(visual_sel));
        f.render_stateful_widget(
            Table::new(rows, [
                Constraint::Length(2),
                Constraint::Min(10),
                Constraint::Length(15),
                Constraint::Length(14),
                Constraint::Length(9),
            ]).block(block),
            chunks[0],
            &mut state,
        );
    }

    // Status bar: selected file path
    let status_text = app.lib_files.get(app.lib_sel)
        .map(|f| f.path.file_name().unwrap_or_default().to_string_lossy().to_string())
        .unwrap_or_default();
    f.render_widget(
        Paragraph::new(Span::styled(format!("  {status_text}"), Style::default().fg(DIM)))
            .block(Block::default().borders(Borders::ALL).border_style(Style::default().fg(DIM))),
        chunks[1],
    );

    // Install confirm popup
    if app.lib_install_confirm {
        if let Some(file) = app.lib_files.get(app.lib_sel) {
            draw_install_confirm(f, file, app, area);
        }
    }
}

fn draw_install_confirm(f: &mut Frame, file: &super::app::LibFile, app: &App, area: Rect) {
    // Arch check only for plain APKs — APKS bundles contain all splits, device picks its own
    let arch_warn: Option<String> = if file.is_bundle {
        None
    } else {
        match (&app.adb_device_abi, file.arch.as_str()) {
            (Some(dev_abi), apk_arch) if apk_arch != "universal" => {
                let compat = apk_arch == dev_abi
                    || (dev_abi == "arm64-v8a" && apk_arch == "armeabi-v7a");
                if !compat {
                    Some(format!("⚠ arch mismatch: APK={apk_arch}, device={dev_abi}"))
                } else {
                    None
                }
            }
            _ => None,
        }
    };

    let has_warn  = arch_warn.is_some();
    let popup_h   = if has_warn { 14u16 } else { 12u16 }; // +1 for Method row
    let popup_w   = (area.width * 55 / 100).max(52);
    let popup = Rect {
        x: area.x + (area.width.saturating_sub(popup_w)) / 2,
        y: area.y + (area.height.saturating_sub(popup_h)) / 2,
        width:  popup_w,
        height: popup_h,
    };

    f.render_widget(ratatui::widgets::Clear, popup);

    let kind   = if file.is_output { "patched" } else { "source" };
    let method = if file.is_bundle { "install-multiple (APKS)" } else { "install" };
    let size   = format!("{:.1} MB", file.size_mb);
    let installed_str;
    let installed = match &app.adb_installed_version {
        None                     => "…",
        Some(v) if v.is_empty()  => "not installed",
        Some(v)                  => { installed_str = v.clone(); installed_str.as_str() }
    };

    let arch_warn_str = arch_warn.unwrap_or_default();
    let mut rows: Vec<Row> = vec![
        Row::new(vec![Cell::from(""), Cell::from("")]),
        Row::new(vec![
            Cell::from(Span::styled("  App",        Style::default().fg(DIM))),
            Cell::from(Span::styled(file.display_name.as_str(), Style::default().fg(OK).add_modifier(Modifier::BOLD))),
        ]),
        Row::new(vec![
            Cell::from(Span::styled("  Package",    Style::default().fg(DIM))),
            Cell::from(Span::styled(file.package.as_str(), Style::default().fg(OK).add_modifier(Modifier::BOLD))),
        ]),
        Row::new(vec![
            Cell::from(Span::styled("  Installing", Style::default().fg(DIM))),
            Cell::from(Span::styled(file.version.as_str(), Style::default().fg(OK).add_modifier(Modifier::BOLD))),
        ]),
        Row::new(vec![
            Cell::from(Span::styled("  Installed",  Style::default().fg(DIM))),
            Cell::from(Span::styled(installed, Style::default().fg(OK).add_modifier(Modifier::BOLD))),
        ]),
        Row::new(vec![
            Cell::from(Span::styled("  Arch",       Style::default().fg(DIM))),
            Cell::from(Span::styled(file.arch.as_str(),
                if has_warn { Style::default().fg(ERR).add_modifier(Modifier::BOLD) }
                else        { Style::default().fg(OK).add_modifier(Modifier::BOLD) })),
        ]),
        Row::new(vec![
            Cell::from(Span::styled("  Type",       Style::default().fg(DIM))),
            Cell::from(Span::styled(kind, Style::default().fg(OK).add_modifier(Modifier::BOLD))),
        ]),
        Row::new(vec![
            Cell::from(Span::styled("  Method",     Style::default().fg(DIM))),
            Cell::from(Span::styled(method, Style::default().fg(OK).add_modifier(Modifier::BOLD))),
        ]),
        Row::new(vec![
            Cell::from(Span::styled("  Size",       Style::default().fg(DIM))),
            Cell::from(Span::styled(size.as_str(), Style::default().fg(OK).add_modifier(Modifier::BOLD))),
        ]),
    ];

    if has_warn {
        rows.push(Row::new(vec![Cell::from(""), Cell::from("")]));
        rows.push(Row::new(vec![
            Cell::from(""),
            Cell::from(Span::styled(arch_warn_str.as_str(), Style::default().fg(ERR).add_modifier(Modifier::BOLD))),
        ]));
    }

    let border_color = if has_warn { ERR } else { WARN };
    let title = if has_warn {
        " Install via adb?  [y/Enter confirm anyway  any key cancel] "
    } else {
        " Install via adb?  [y/Enter confirm  any key cancel] "
    };

    f.render_widget(
        Table::new(rows, [Constraint::Length(13), Constraint::Min(0)])
            .block(Block::default()
                .title(title)
                .borders(Borders::ALL)
                .border_style(Style::default().fg(border_color))),
        popup,
    );
}

// ============================================================================
// Patch config
// ============================================================================

fn draw_patch_config(f: &mut Frame, app: &App, area: Rect) {
    let enabled_count = app.patch_items.iter().filter(|p| p.enabled).count();
    let title = if app.patch_loading {
        " Patches  loading… ".to_string()
    } else {
        format!(" Patches  {}/{} ", enabled_count, app.patch_items.len())
    };

    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(ACCENT));

    if app.patch_loading {
        f.render_widget(
            Paragraph::new(Span::styled("  Loading patches…", Style::default().fg(DIM))).block(block),
            area,
        );
        return;
    }

    let items: Vec<ListItem> = app.patch_items.iter().map(|p| {
        let (dot, dot_color) = if p.enabled {
            ("●", OK)
        } else {
            ("○", DIM)
        };
        ListItem::new(Line::from(vec![
            Span::styled(format!("{dot}  "), Style::default().fg(dot_color)),
            Span::raw(p.info.name.clone()),
        ]))
    }).collect();

    let mut state = ListState::default();
    state.select(Some(app.patch_sel));
    f.render_stateful_widget(
        List::new(items)
            .block(block)
            .highlight_style(Style::default().fg(SEL_FG).bg(ACCENT).add_modifier(Modifier::BOLD))
            .highlight_symbol(""),
        area,
        &mut state,
    );
}

// ============================================================================
// App list (Downloads)
// ============================================================================

fn draw_app_list(f: &mut Frame, app: &App, area: Rect) {
    let show_search = app.app_search_active || !app.app_search_query.is_empty();
    let chunks = if show_search {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(0), Constraint::Length(3)])
            .split(area)
    } else {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(0)])
            .split(area)
    };
    let list_area   = chunks[0];
    let search_area = if show_search { Some(chunks[1]) } else { None };

    let block = Block::default()
        .title(" Downloads ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(ACCENT));

    if app.apps_loading {
        f.render_widget(
            Paragraph::new(Span::styled("  Loading app list…", Style::default().fg(DIM))).block(block),
            list_area,
        );
        if let Some(sa) = search_area { draw_search_bar(f, &app.app_search_query, app.app_search_active, sa); }
        return;
    }

    let filtered = app.filtered_apps();

    if app.apps.is_empty() {
        f.render_widget(
            Paragraph::new(Span::styled(
                "  No apps — build Docker image first (Dashboard → u)",
                Style::default().fg(ERR),
            )).block(block),
            list_area,
        );
        return;
    }

    if filtered.is_empty() {
        f.render_widget(
            Paragraph::new(Span::styled(
                format!("  No results for \"{}\"", app.app_search_query),
                Style::default().fg(DIM),
            )).block(block),
            list_area,
        );
        if let Some(sa) = search_area { draw_search_bar(f, &app.app_search_query, app.app_search_active, sa); }
        return;
    }

    let rows: Vec<Row> = filtered.iter().enumerate().map(|(i, entry)| {
        let sel  = i == app.app_sel;
        let base = sel_style(sel);

        let dl_icon = if entry.can_download() { "↓" } else { " " };
        let dl_style = if sel { base } else if entry.can_download() { Style::default().fg(OK) } else { Style::default().fg(DIM) };

        let rec = entry.recommended_version();
        let ver_style = if sel { base } else { Style::default().fg(if rec == "any" { OK } else { WARN }) };

        Row::new(vec![
            Cell::from(Span::styled(dl_icon,               dl_style)),
            Cell::from(Span::styled(entry.display_name.clone(), base)),
            Cell::from(Span::styled(rec.to_string(),        ver_style)),
            Cell::from(Span::styled(entry.package.clone(),  if sel { base } else { Style::default().fg(DIM) })),
        ])
    }).collect();

    let mut state = TableState::default();
    state.select(Some(app.app_sel));
    f.render_stateful_widget(
        Table::new(rows, [
            Constraint::Length(2),
            Constraint::Min(18),
            Constraint::Length(16),
            Constraint::Min(20),
        ]).block(block),
        list_area,
        &mut state,
    );

    if let Some(sa) = search_area {
        draw_search_bar(f, &app.app_search_query, app.app_search_active, sa);
    }
}

fn draw_search_bar(f: &mut Frame, query: &str, active: bool, area: Rect) {
    let cursor = if active { "█" } else { "" };
    let style = if active {
        Style::default().fg(Color::White)
    } else {
        Style::default().fg(DIM)
    };
    f.render_widget(
        Paragraph::new(Span::styled(format!("  /{query}{cursor}"), style))
            .block(Block::default().borders(Borders::ALL).border_style(style)),
        area,
    );
}

// ============================================================================
// Version picker (Downloads)
// ============================================================================

fn draw_version_picker(f: &mut Frame, app: &App, area: Rect) {
    let show_search = app.dl_search_active || !app.dl_search_query.is_empty();
    let chunks = if show_search {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(0), Constraint::Length(3)])
            .split(area)
    } else {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(0)])
            .split(area)
    };

    let app_name_owned = app.selected_app()
        .map(|a| a.display_name.clone())
        .unwrap_or_else(|| super::app::package_to_name(&app.dl_package));
    let app_name = app_name_owned.as_str();
    let title = if app.dl_versions_loading {
        format!(" {app_name} — loading… ")
    } else {
        format!(" {app_name} ")
    };

    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(ACCENT));

    if app.dl_versions_loading {
        f.render_widget(
            Paragraph::new(Span::styled("  Fetching from APKMirror…", Style::default().fg(DIM))).block(block),
            chunks[0],
        );
        return;
    }

    let filtered = app.filtered_versions();
    if filtered.is_empty() {
        f.render_widget(
            Paragraph::new(if app.dl_search_query.is_empty() {
                Line::from(Span::styled("  No versions found", Style::default().fg(DIM)))
            } else if app.dl_versions_loading {
                Line::from(Span::styled(
                    format!("  Searching APKMirror for \"{}\"…", app.dl_search_query),
                    Style::default().fg(WARN),
                ))
            } else {
                Line::from(vec![
                    Span::styled(format!("  No results for \"{}\"  ", app.dl_search_query), Style::default().fg(DIM)),
                    Span::styled("↵ search APKMirror", Style::default().fg(ACCENT)),
                ])
            }).block(block),
            chunks[0],
        );
    } else {
        // Highlight the recommended version
        let rec_version = app.selected_app()
            .map(|a| a.recommended_version().to_string())
            .unwrap_or_default();

        let items: Vec<ListItem> = filtered.iter().enumerate().map(|(i, v)| {
            let sel = i == app.dl_version_sel;
            let is_rec = !rec_version.is_empty() && v.version == rec_version;
            let style = if sel {
                sel_style(true)
            } else if is_rec {
                Style::default().fg(OK)
            } else {
                Style::default()
            };
            let marker = if is_rec { " ★ " } else { "   " };
            ListItem::new(Span::styled(format!("{marker}{}", v.name), style))
        }).collect();

        let mut state = ListState::default();
        state.select(Some(app.dl_version_sel));
        f.render_stateful_widget(
            List::new(items).block(block),
            chunks[0],
            &mut state,
        );
    }

    if show_search {
        draw_search_bar(f, &app.dl_search_query, app.dl_search_active, chunks[1]);
    }
}

// ============================================================================
// Log (Patching / Update)
// ============================================================================

fn draw_log(f: &mut Frame, app: &App, area: Rect) {
    let title = match app.screen {
        Screen::Patching => " Patching ",
        Screen::Update   => " Updating Image ",
        _                => " Log ",
    };
    let busy = if app.is_busy { "  ⠇ running…" } else { "  done —  q  to go back" };

    let items: Vec<ListItem> = app.log.iter().map(|line| {
        let (color, prefix) = match line.level {
            LogLevel::Info    => (Color::White, "  "),
            LogLevel::Success => (OK,           " ✓ "),
            LogLevel::Error   => (ERR,          " ✗ "),
            LogLevel::Docker  => (DOCKER,       " │ "),
        };
        ListItem::new(Span::styled(format!("{prefix}{}", line.text), Style::default().fg(color)))
    }).collect();

    let mut state = ListState::default();
    if !app.log.is_empty() {
        state.select(Some(app.log_scroll.min(app.log.len() - 1)));
    }

    f.render_stateful_widget(
        List::new(items).block(Block::default()
            .title(format!("{title}{busy}  [↑↓ scroll]"))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(ACCENT))),
        area,
        &mut state,
    );
}

// ============================================================================
// Downloading
// ============================================================================

fn draw_downloading(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .title(" Downloading APK ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(ACCENT));

    match &app.download_progress {
        Some(p) => {
            let inner = Layout::default()
                .direction(Direction::Vertical)
                .margin(1)
                .constraints([Constraint::Length(1), Constraint::Length(1)])
                .split(block.inner(area));
            f.render_widget(block, area);
            f.render_widget(
                Paragraph::new(Span::styled(format!("  {}", p.status), Style::default().fg(Color::White))),
                inner[0],
            );
            if !p.filename.is_empty() {
                if let Some(total) = p.total {
                    // Known size — filling progress bar
                    let ratio = (p.downloaded as f64 / total as f64).clamp(0.0, 1.0);
                    let label = format!(" {}  {:.1} / {:.1} MB",
                        p.filename,
                        p.downloaded as f64 / 1_048_576.0,
                        total as f64 / 1_048_576.0);
                    f.render_widget(
                        Gauge::default()
                            .gauge_style(Style::default().fg(ACCENT).bg(Color::Rgb(40, 40, 40)))
                            .ratio(ratio)
                            .label(label),
                        inner[1],
                    );
                } else {
                    // Unknown size — bouncing block
                    let bar_w   = inner[1].width.saturating_sub(2) as usize;
                    let block_w = (bar_w / 5).max(3);
                    let travel  = bar_w.saturating_sub(block_w);
                    let ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as usize;
                    let period = (travel * 2).max(1);
                    let phase  = (ms / 8) % period;
                    let pos    = if phase <= travel { phase } else { period - phase };

                    let mut bar: Vec<char> = vec![' '; bar_w];
                    for i in pos..(pos + block_w).min(bar_w) {
                        bar[i] = '█';
                    }
                    let label: Vec<char> = format!(" {:.1} MB ", p.downloaded as f64 / 1_048_576.0)
                        .chars().collect();
                    let label_pos = bar_w.saturating_sub(label.len()) / 2;
                    for (i, &c) in label.iter().enumerate() {
                        if label_pos + i < bar_w { bar[label_pos + i] = c; }
                    }
                    f.render_widget(
                        Paragraph::new(Line::from(vec![
                            Span::raw(" "),
                            Span::styled(bar.into_iter().collect::<String>(),
                                Style::default().fg(ACCENT).bg(Color::Rgb(40, 40, 40))),
                        ])),
                        inner[1],
                    );
                }
            }
        }
        None => {
            f.render_widget(
                Paragraph::new(Span::styled("  Starting…", Style::default().fg(DIM))).block(block),
                area,
            );
        }
    }
}

// ============================================================================
// Settings
// ============================================================================

fn draw_settings(f: &mut Frame, app: &App, area: Rect) {
    let n       = KNOWN_ARCHES.len();
    let cur     = app.settings_cursor;
    let editing = app.settings_editing;

    // Outer block
    let outer = Block::default()
        .title(" Settings ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(ACCENT));
    let inner = outer.inner(area);
    f.render_widget(outer, area);

    // Layout: arch block | gap | proxy field | gap | adb field
    let arch_h  = 2 + KNOWN_ARCHES.len() as u16; // border + items
    let field_h = 3u16;                           // border + 1 line
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(arch_h),
            Constraint::Length(1),
            Constraint::Length(field_h),
            Constraint::Length(1),
            Constraint::Length(field_h),
            Constraint::Min(0),
        ])
        .split(inner);

    // ── Architecture ─────────────────────────────────────────────────────────
    let arch_items: Vec<ListItem> = KNOWN_ARCHES.iter().enumerate().map(|(i, &arch)| {
        let is_cur   = i == cur;
        let is_saved = i == app.settings_arch_sel;
        let dot = if is_saved { "●" } else { "○" };
        ListItem::new(Line::from(vec![
            Span::styled(
                format!(" {dot} {arch}"),
                if is_cur {
                    Style::default().fg(Color::Black).bg(WARN).add_modifier(Modifier::BOLD)
                } else if is_saved {
                    Style::default().fg(OK)
                } else {
                    Style::default().fg(DIM)
                },
            ),
        ]))
    }).collect();

    let mut arch_state = ListState::default();
    if cur < n { arch_state.select(Some(cur)); }
    f.render_stateful_widget(
        List::new(arch_items)
            .highlight_style(Style::default())
            .block(Block::default()
                .title(" Architecture ")
                .borders(Borders::ALL)
                .border_style(Style::default().fg(if cur < n { WARN } else { DIM }))),
        chunks[0],
        &mut arch_state,
    );

    // ── Text field helper ─────────────────────────────────────────────────────
    let draw_field = |f: &mut Frame, area: Rect, label: &str, value: &str, is_cur: bool, is_editing: bool| {
        let border_style = if is_cur || is_editing {
            Style::default().fg(WARN)
        } else {
            Style::default().fg(DIM)
        };

        let display = if value.is_empty() && !is_editing {
            Line::from(Span::styled(" (empty)", Style::default().fg(DIM)))
        } else {
            let cursor = if is_editing { "█" } else { "" };
            Line::from(Span::styled(
                format!(" {value}{cursor}"),
                if is_editing { Style::default().fg(WARN) } else { Style::default().fg(OK) },
            ))
        };

        let hint = if is_editing { format!(" {label}  [Enter/Esc done] ") } else { format!(" {label} ") };
        f.render_widget(
            Paragraph::new(display)
                .block(Block::default()
                    .title(hint)
                    .borders(Borders::ALL)
                    .border_style(border_style)),
            area,
        );
    };

    draw_field(f, chunks[2], "Proxy", &app.settings_proxy,
        cur == n, cur == n && editing);
    draw_field(f, chunks[4], "ADB push path", &app.settings_adb_path,
        cur == n + 1, cur == n + 1 && editing);
}

// ============================================================================
// Footer
// ============================================================================

fn draw_toast(f: &mut Frame, msg: &str, is_error: bool, area: Rect) {
    let (color, icon) = if is_error { (ERR, "✗") } else { (OK, "✓") };

    // Wrap message into lines fitting 60% of terminal width
    let max_w = (area.width * 3 / 5).max(40).min(80);
    let inner_w = max_w.saturating_sub(4) as usize; // 2 border + 2 padding

    // Word-wrap manually
    let mut lines: Vec<String> = Vec::new();
    let prefix = format!("{icon} ");
    let mut current = prefix.clone();
    for word in msg.split_whitespace() {
        if current.len() + word.len() + 1 > inner_w && current.trim() != icon.trim_end() {
            lines.push(current.trim_end().to_string());
            current = "  ".to_string(); // indent continuation lines
        }
        if current.len() > 2 { current.push(' '); }
        current.push_str(word);
    }
    if !current.trim().is_empty() { lines.push(current.trim_end().to_string()); }

    let popup_h = (lines.len() as u16 + 2).min(area.height.saturating_sub(4));
    let popup_w = max_w;
    let popup = Rect {
        x: area.x + (area.width.saturating_sub(popup_w)) / 2,
        y: area.y + (area.height.saturating_sub(popup_h)) / 2,
        width:  popup_w,
        height: popup_h,
    };

    f.render_widget(ratatui::widgets::Clear, popup);

    let text_lines: Vec<Line> = lines.iter()
        .map(|l| Line::from(Span::styled(format!(" {l}"), Style::default().fg(color).add_modifier(Modifier::BOLD))))
        .collect();

    f.render_widget(
        Paragraph::new(text_lines)
            .block(Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(color))),
        popup,
    );
}

fn draw_footer(f: &mut Frame, app: &App, area: Rect) {
    let ver_picker_hints: Vec<(&str, &str)>;
    let hints: &[(&str, &str)] = match app.screen {
        Screen::Dashboard => if app.quit_pending.map(|t| t.elapsed().as_secs() < 2).unwrap_or(false) {
            &[("q", "confirm quit")]
        } else {
            &[("p", "patcher"), ("d", "downloads"), ("u", "update"), ("s", "settings"), ("q", "quit")]
        },
        Screen::Library          => &[("↑↓", "navigate"), ("Enter", "patch"), ("a", "push"), ("i", "install"), ("x", "delete"), ("d", "download"), ("q", "back")],
        Screen::PatchConfig      => &[("↑↓", "navigate"), ("Space", "toggle"), ("Enter", "patch"), ("q", "back")],
        Screen::Patching         => &[("↑↓", "scroll"), ("q", "back when done")],
        Screen::AppList          => &[("↑↓", "navigate"), ("Enter", "select"), ("/", "filter"), ("q", "back")],
        Screen::ApkVersionPicker => {
            let no_results = !app.dl_search_query.is_empty() && app.filtered_versions().is_empty();
            ver_picker_hints = if no_results {
                vec![("↵", "search APKMirror"), ("/", "filter"), ("Esc", "back")]
            } else {
                vec![("↑↓", "navigate"), ("↵", "download"), ("/", "filter"), ("Esc", "back")]
            };
            &ver_picker_hints
        }
        Screen::Downloading      => &[],
        Screen::Update           => &[("↑↓", "scroll"), ("f", "force rebuild"), ("q", "back when done")],
        Screen::Settings         => &[("↑↓", "navigate"), ("Enter", "select / edit"), ("x/Del", "clear field"), ("q", "save & back")],
    };

    let mut spans: Vec<Span> = vec![];
    for (i, (key, label)) in hints.iter().enumerate() {
        if i > 0 { spans.push(Span::raw("  ")); }
        spans.push(kbd(key));
        spans.push(Span::styled(format!(" {label}"), Style::default().fg(DIM)));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

// ============================================================================
// Helpers
// ============================================================================

fn strip_v(s: &str) -> &str { s.trim_start_matches('v') }

fn sel_style(selected: bool) -> Style {
    if selected {
        Style::default().fg(SEL_FG).bg(ACCENT).add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    }
}

fn kbd(key: &str) -> Span<'static> {
    Span::styled(
        format!(" {key} "),
        Style::default().fg(Color::Black).bg(DIM).add_modifier(Modifier::BOLD),
    )
}
