#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use anyhow::Result;
use std::process::Command;
use std::sync::{Arc, RwLock};
use wowforge_core::WoWForgeEngine;

#[derive(Debug, Clone, Default)]
pub(crate) struct TraySnapshot {
    pub total_addons: usize,
    pub pending_updates: usize,
    pub direct_updates: usize,
    pub checking: bool,
    pub auto_update_enabled: bool,
    pub status_line: String,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum TrayCmd {
    CheckNow,
    UpdateAll,
    ToggleAutoUpdate,
    Quit,
}

pub(crate) fn launch_ui() {
    let ui_bin = if cfg!(target_os = "windows") {
        "wowforge-ui.exe"
    } else {
        "wowforge-ui"
    };
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(ui_bin)))
        .filter(|p| p.is_file())
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| ui_bin.to_string());
    let _ = Command::new(exe).spawn();
}

pub(crate) fn send_notification(title: &str, body: &str) {
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("notify-send")
            .args(["-a", "WoWForge", "-i", "applications-games", title, body])
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let safe_title = title.replace('"', "\\\"");
        let safe_body = body.replace('"', "\\\"");
        let script = format!("display notification \"{safe_body}\" with title \"{safe_title}\"");
        let _ = Command::new("osascript").args(["-e", &script]).spawn();
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let safe_title = title.replace('\'', "''");
        let safe_body = body.replace('\'', "''");
        let script = format!(
            "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null; \
             $t = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02); \
             $n = $t.GetElementsByTagName('text'); $n.Item(0).AppendChild($t.CreateTextNode('{safe_title}')) > $null; \
             $n.Item(1).AppendChild($t.CreateTextNode('{safe_body}')) > $null; \
             [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('WoWForge').Show([Windows.UI.Notifications.ToastNotification]::new($t));"
        );
        let _ = Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

/// Render a crisp 32x32 RGBA rounded badge with a stylized "W" shield and optional amber update dot.
pub(crate) fn render_tray_rgba(has_updates: bool) -> Vec<u8> {
    const W: usize = 32;
    const H: usize = 32;
    let mut data = vec![0u8; W * H * 4];

    for y in 0..H {
        for x in 0..W {
            let idx = (y * W + x) * 4;
            let fx = x as f32 - 15.5;
            let fy = y as f32 - 15.5;
            let qx = fx.abs() - 7.5;
            let qy = fy.abs() - 7.5;
            let dist = (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - 5.5;

            if dist <= 0.5 {
                let alpha = ((0.5 - dist).clamp(0.0, 1.0) * 255.0) as u8;
                let (r, g, b) = if dist > -1.8 {
                    (96u8, 181u8, 255u8)
                } else {
                    (20u8, 28u8, 42u8)
                };
                data[idx] = r;
                data[idx + 1] = g;
                data[idx + 2] = b;
                data[idx + 3] = alpha;
            }
        }
    }

    let draw_seg = |buf: &mut [u8], x0: f32, y0: f32, x1: f32, y1: f32, color: (u8, u8, u8)| {
        let steps = 40;
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            let px = x0 + (x1 - x0) * t;
            let py = y0 + (y1 - y0) * t;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let ix = px.round() as i32 + dx;
                    let iy = py.round() as i32 + dy;
                    if ix >= 0 && ix < W as i32 && iy >= 0 && iy < H as i32 {
                        let d = (ix as f32 - px).hypot(iy as f32 - py);
                        if d <= 1.35 {
                            let idx = (iy as usize * W + ix as usize) * 4;
                            buf[idx] = color.0;
                            buf[idx + 1] = color.1;
                            buf[idx + 2] = color.2;
                            buf[idx + 3] = 255;
                        }
                    }
                }
            }
        }
    };

    let fg = (232, 244, 255);
    draw_seg(&mut data, 8.0, 10.0, 11.5, 22.0, fg);
    draw_seg(&mut data, 11.5, 22.0, 16.0, 14.0, fg);
    draw_seg(&mut data, 16.0, 14.0, 20.5, 22.0, fg);
    draw_seg(&mut data, 20.5, 22.0, 24.0, 10.0, fg);

    if has_updates {
        for y in 0..H {
            for x in 0..W {
                let d = (x as f32 - 25.0).hypot(y as f32 - 7.0);
                if d <= 4.8 {
                    let idx = (y * W + x) * 4;
                    data[idx] = 251;
                    data[idx + 1] = 191;
                    data[idx + 2] = 36;
                    data[idx + 3] = 255;
                }
            }
        }
    }

    data
}

pub(crate) fn seed_snapshot(snap: &Arc<RwLock<TraySnapshot>>) {
    if let Ok(engine) = WoWForgeEngine::load() {
        let mut s = snap.write().unwrap();
        s.auto_update_enabled = engine.config.auto_update_enabled;
        for list in engine.state.flavors.values() {
            s.total_addons += list.len();
            for a in list {
                if a.has_update() {
                    s.pending_updates += 1;
                    if a.latest_update
                        .as_ref()
                        .and_then(|u| u.download_url.as_ref())
                        .is_some()
                    {
                        s.direct_updates += 1;
                    }
                }
            }
        }
    }
}

pub(crate) fn toggle_auto_update(snap: &Arc<RwLock<TraySnapshot>>) -> bool {
    let next = if let Ok(mut engine) = WoWForgeEngine::load() {
        engine.config.auto_update_enabled = !engine.config.auto_update_enabled;
        let _ = engine.config.save();
        engine.config.auto_update_enabled
    } else {
        let s = snap.read().unwrap();
        !s.auto_update_enabled
    };
    let mut s = snap.write().unwrap();
    s.auto_update_enabled = next;
    next
}

pub(crate) async fn run_check(snap: &Arc<RwLock<TraySnapshot>>, notify: bool) {
    {
        let mut s = snap.write().unwrap();
        s.checking = true;
    }
    let res = async {
        let mut engine = WoWForgeEngine::load()?;
        let auto_on = engine.config.auto_update_enabled;
        let flavors = engine.detected_flavors();
        let mut total_addons = 0usize;
        let mut pending = 0usize;
        let mut direct = 0usize;
        let mut auto_updated: Vec<String> = Vec::new();
        for d in flavors {
            let _ = engine.check_updates(d.flavor).await;
            if auto_on {
                if let Ok(names) = engine.auto_update_eligible(d.flavor).await {
                    auto_updated.extend(names);
                }
            }
            if let Some(list) = engine.state.flavors.get(&d.flavor) {
                total_addons += list.len();
                for a in list {
                    if a.has_update() {
                        pending += 1;
                        if a.latest_update
                            .as_ref()
                            .and_then(|u| u.download_url.as_ref())
                            .is_some()
                        {
                            direct += 1;
                        }
                    }
                }
            }
        }
        Ok::<(usize, usize, usize, bool, bool, Vec<String>), anyhow::Error>((
            total_addons,
            pending,
            direct,
            engine.config.tray_notifications,
            auto_on,
            auto_updated,
        ))
    }
    .await;

    let mut s = snap.write().unwrap();
    s.checking = false;
    match res {
        Ok((total, pending, direct, allow_notify, auto_on, auto_updated)) => {
            let prev = s.pending_updates;
            s.total_addons = total;
            s.pending_updates = pending;
            s.direct_updates = direct;
            s.auto_update_enabled = auto_on;
            s.status_line = if !auto_updated.is_empty() && pending > 0 {
                format!(
                    "Auto-updated {} · {} manual/opt-out left",
                    auto_updated.len(),
                    pending
                )
            } else if !auto_updated.is_empty() {
                format!("Auto-updated {} addon(s)", auto_updated.len())
            } else if pending > 0 {
                format!("{pending} updates available ({direct} direct) across {total} addons")
            } else {
                format!("All {total} addons up to date")
            };
            if notify && allow_notify {
                if !auto_updated.is_empty() {
                    let preview: String = auto_updated
                        .iter()
                        .take(4)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ");
                    let extra = if auto_updated.len() > 4 {
                        format!(" (+{} more)", auto_updated.len() - 4)
                    } else {
                        String::new()
                    };
                    send_notification(
                        "WoWForge Auto-Updated Addons",
                        &format!("Updated {}{extra}", preview),
                    );
                } else if pending > 0 && pending != prev {
                    send_notification(
                        "WoW Addon Updates Available",
                        &format!("{pending} addon update(s) ready in WoWForge."),
                    );
                }
            }
        }
        Err(e) => {
            s.status_line = format!("Update check error: {e}");
        }
    }
}

pub(crate) async fn run_update_all(snap: &Arc<RwLock<TraySnapshot>>) {
    {
        let mut s = snap.write().unwrap();
        s.checking = true;
        s.status_line = "Updating addons…".into();
    }
    let mut updated = 0usize;
    if let Ok(mut engine) = WoWForgeEngine::load() {
        for d in engine.detected_flavors() {
            let ids: Vec<String> = engine
                .state
                .flavors
                .get(&d.flavor)
                .map(|list| {
                    list.iter()
                        .filter(|a| {
                            a.has_update()
                                && a.latest_update
                                    .as_ref()
                                    .and_then(|u| u.download_url.as_ref())
                                    .is_some()
                        })
                        .map(|a| a.id.clone())
                        .collect()
                })
                .unwrap_or_default();
            for id in ids {
                if engine.update_addon(d.flavor, &id).await.is_ok() {
                    updated += 1;
                }
            }
        }
    }
    if updated > 0 {
        send_notification(
            "WoWForge Updates Installed",
            &format!("Updated {updated} WoW addon(s)."),
        );
    }
    run_check(snap, false).await;
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use ksni::menu::*;
    use ksni::TrayMethods;
    use tokio::sync::mpsc;

    struct UnixTray {
        snap: Arc<RwLock<TraySnapshot>>,
        tx: mpsc::UnboundedSender<TrayCmd>,
    }

    impl ksni::Tray for UnixTray {
        fn id(&self) -> String {
            "wowforge-tray".into()
        }

        fn title(&self) -> String {
            let s = self.snap.read().unwrap();
            if s.pending_updates > 0 {
                format!("WoWForge ({} updates)", s.pending_updates)
            } else {
                "WoWForge".into()
            }
        }

        fn tool_tip(&self) -> ksni::ToolTip {
            let s = self.snap.read().unwrap();
            ksni::ToolTip {
                title: "WoWForge — WoW Addon Manager".into(),
                description: if s.checking {
                    "Checking for addon updates…".into()
                } else if !s.status_line.is_empty() {
                    s.status_line.clone()
                } else {
                    format!(
                        "{} addons tracked · {} updates available",
                        s.total_addons, s.pending_updates
                    )
                },
                ..Default::default()
            }
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            let has_updates = self.snap.read().unwrap().pending_updates > 0;
            let rgba = render_tray_rgba(has_updates);
            let mut argb = Vec::with_capacity(rgba.len());
            for px in rgba.chunks_exact(4) {
                argb.push(px[3]);
                argb.push(px[0]);
                argb.push(px[1]);
                argb.push(px[2]);
            }
            vec![ksni::Icon {
                width: 32,
                height: 32,
                data: argb,
            }]
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            launch_ui();
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            let s = self.snap.read().unwrap().clone();
            let header = if s.checking {
                "Checking for updates…".to_string()
            } else if s.pending_updates > 0 {
                format!(
                    "{} updates available ({} direct)",
                    s.pending_updates, s.direct_updates
                )
            } else {
                format!("All {} addons up to date", s.total_addons)
            };

            vec![
                StandardItem {
                    label: header,
                    enabled: false,
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: "Open WoWForge".into(),
                    activate: Box::new(|_: &mut Self| launch_ui()),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "Check for Updates Now".into(),
                    enabled: !s.checking,
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.tx.send(TrayCmd::CheckNow);
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: if s.direct_updates > 0 {
                        format!("Update All ({})", s.direct_updates)
                    } else {
                        "Update All".into()
                    },
                    enabled: !s.checking && s.direct_updates > 0,
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.tx.send(TrayCmd::UpdateAll);
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: if s.auto_update_enabled {
                        "Auto-Update: ON".into()
                    } else {
                        "Auto-Update: OFF".into()
                    },
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.tx.send(TrayCmd::ToggleAutoUpdate);
                    }),
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: "Quit Tray".into(),
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.tx.send(TrayCmd::Quit);
                    }),
                    ..Default::default()
                }
                .into(),
            ]
        }
    }

    pub fn run() -> Result<()> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        rt.block_on(async {
            let snap = Arc::new(RwLock::new(TraySnapshot::default()));
            seed_snapshot(&snap);
            let (tx, mut rx) = mpsc::unbounded_channel();

            let tray = UnixTray {
                snap: snap.clone(),
                tx: tx.clone(),
            };
            let handle = tray.spawn().await?;

            let interval_mins = WoWForgeEngine::load()
                .map(|e| e.config.tray_check_interval_mins.max(5))
                .unwrap_or(60);
            let mut ticker =
                tokio::time::interval(std::time::Duration::from_secs(interval_mins * 60));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            loop {
                tokio::select! {
                    _ = ticker.tick() => {
                        run_check(&snap, true).await;
                        handle.update(|_| {}).await;
                    }
                    Some(cmd) = rx.recv() => {
                        match cmd {
                            TrayCmd::CheckNow => {
                                run_check(&snap, true).await;
                                handle.update(|_| {}).await;
                            }
                            TrayCmd::UpdateAll => {
                                run_update_all(&snap).await;
                                handle.update(|_| {}).await;
                            }
                            TrayCmd::ToggleAutoUpdate => {
                                let enabled = toggle_auto_update(&snap);
                                if enabled {
                                    run_check(&snap, true).await;
                                }
                                handle.update(|_| {}).await;
                            }
                            TrayCmd::Quit => {
                                handle.shutdown().await;
                                break;
                            }
                        }
                    }
                }
            }
            Ok(())
        })
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::sync::mpsc;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    };

    pub fn run() -> Result<()> {
        let snap = Arc::new(RwLock::new(TraySnapshot::default()));
        seed_snapshot(&snap);

        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;

        let (tx, mut rx) = mpsc::unbounded_channel::<TrayCmd>();
        let dirty = Arc::new(AtomicBool::new(true));
        let quit_flag = Arc::new(AtomicBool::new(false));

        // Background async checker + command worker
        {
            let snap_bg = snap.clone();
            let dirty_bg = dirty.clone();
            let quit_bg = quit_flag.clone();
            rt.spawn(async move {
                let interval_mins = WoWForgeEngine::load()
                    .map(|e| e.config.tray_check_interval_mins.max(5))
                    .unwrap_or(60);
                let mut ticker =
                    tokio::time::interval(std::time::Duration::from_secs(interval_mins * 60));
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

                loop {
                    tokio::select! {
                        _ = ticker.tick() => {
                            run_check(&snap_bg, true).await;
                            dirty_bg.store(true, Ordering::Relaxed);
                        }
                        Some(cmd) = rx.recv() => {
                            match cmd {
                                TrayCmd::CheckNow => {
                                    run_check(&snap_bg, true).await;
                                    dirty_bg.store(true, Ordering::Relaxed);
                                }
                                TrayCmd::UpdateAll => {
                                    run_update_all(&snap_bg).await;
                                    dirty_bg.store(true, Ordering::Relaxed);
                                }
                                TrayCmd::ToggleAutoUpdate => {
                                    let enabled = toggle_auto_update(&snap_bg);
                                    if enabled {
                                        run_check(&snap_bg, true).await;
                                    }
                                    dirty_bg.store(true, Ordering::Relaxed);
                                }
                                TrayCmd::Quit => {
                                    quit_bg.store(true, Ordering::Relaxed);
                                    break;
                                }
                            }
                        }
                    }
                }
            });
        }

        // Native Win32 tray menu + icon
        let status_item = MenuItem::new("WoWForge", false, None);
        let open_item = MenuItem::new("Open WoWForge", true, None);
        let check_item = MenuItem::new("Check for Updates Now", true, None);
        let update_item = MenuItem::new("Update All", false, None);
        let auto_item = MenuItem::new("Auto-Update: OFF", true, None);
        let quit_item = MenuItem::new("Quit Tray", true, None);

        let menu = Menu::new();
        let _ = menu.append(&status_item);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&open_item);
        let _ = menu.append(&check_item);
        let _ = menu.append(&update_item);
        let _ = menu.append(&auto_item);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&quit_item);

        let initial_icon = Icon::from_rgba(render_tray_rgba(false), 32, 32)?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("WoWForge — WoW Addon Manager")
            .with_icon(initial_icon)
            .build()?;

        let menu_rx = MenuEvent::receiver();
        let tray_rx = TrayIconEvent::receiver();

        let mut msg: MSG = unsafe { std::mem::zeroed() };
        while !quit_flag.load(Ordering::Relaxed) {
            unsafe {
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }

            while let Ok(ev) = menu_rx.try_recv() {
                if ev.id == open_item.id() {
                    launch_ui();
                } else if ev.id == check_item.id() {
                    let _ = tx.send(TrayCmd::CheckNow);
                } else if ev.id == update_item.id() {
                    let _ = tx.send(TrayCmd::UpdateAll);
                } else if ev.id == auto_item.id() {
                    let _ = tx.send(TrayCmd::ToggleAutoUpdate);
                } else if ev.id == quit_item.id() {
                    let _ = tx.send(TrayCmd::Quit);
                    quit_flag.store(true, Ordering::Relaxed);
                }
            }

            while let Ok(ev) = tray_rx.try_recv() {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = ev
                {
                    launch_ui();
                }
            }

            if dirty.swap(false, Ordering::Relaxed) {
                let s = snap.read().unwrap().clone();
                let header = if s.checking {
                    "Checking for updates…".to_string()
                } else if s.pending_updates > 0 {
                    format!(
                        "{} updates available ({} direct)",
                        s.pending_updates, s.direct_updates
                    )
                } else {
                    format!("All {} addons up to date", s.total_addons)
                };
                status_item.set_text(&header);
                update_item.set_enabled(!s.checking && s.direct_updates > 0);
                update_item.set_text(if s.direct_updates > 0 {
                    format!("Update All ({})", s.direct_updates)
                } else {
                    "Update All".into()
                });
                auto_item.set_text(if s.auto_update_enabled {
                    "Auto-Update: ON"
                } else {
                    "Auto-Update: OFF"
                });
                let tip = if s.pending_updates > 0 {
                    format!("WoWForge — {} update(s) available", s.pending_updates)
                } else {
                    format!("WoWForge — {} addons up to date", s.total_addons)
                };
                let _ = tray.set_tooltip(Some(tip));
                if let Ok(icon) = Icon::from_rgba(render_tray_rgba(s.pending_updates > 0), 32, 32) {
                    let _ = tray.set_icon(Some(icon));
                }
            }

            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        drop(tray);
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;

    pub fn run() -> Result<()> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        let snap = Arc::new(RwLock::new(TraySnapshot {
            status_line: "Ready".into(),
            ..Default::default()
        }));
        seed_snapshot(&snap);

        rt.block_on(async {
            // Initial check shortly after startup
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            run_check(&snap, true).await;

            loop {
                let mins = WoWForgeEngine::load()
                    .map(|e| e.config.tray_check_interval_mins)
                    .unwrap_or(60)
                    .max(5);
                tokio::time::sleep(std::time::Duration::from_secs(mins * 60)).await;
                run_check(&snap, true).await;
            }
        });
        Ok(())
    }
}

fn main() -> Result<()> {
    wowforge_core::self_update::cleanup_old_binaries();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    platform::run()
}
