use anyhow::Result;
use ksni::menu::*;
use ksni::TrayMethods;
use std::process::Command;
use std::sync::{Arc, RwLock};
use tokio::sync::mpsc;
use wowforge_core::WoWForgeEngine;

#[derive(Debug, Clone, Default)]
struct TraySnapshot {
    total_addons: usize,
    pending_updates: usize,
    direct_updates: usize,
    checking: bool,
    status_line: String,
}

enum TrayCmd {
    CheckNow,
    UpdateAll,
    Quit,
}

struct WoWForgeTray {
    snap: Arc<RwLock<TraySnapshot>>,
    tx: mpsc::UnboundedSender<TrayCmd>,
}

impl ksni::Tray for WoWForgeTray {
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
        vec![render_tray_icon(has_updates)]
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

fn launch_ui() {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("wowforge-ui")))
        .filter(|p| p.is_file())
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "wowforge-ui".to_string());
    let _ = Command::new(exe).spawn();
}

fn send_notification(title: &str, body: &str) {
    let _ = Command::new("notify-send")
        .args(["-a", "WoWForge", "-i", "applications-games", title, body])
        .spawn();
}

/// Render a crisp 32x32 ARGB rounded badge with a stylized "W" shield and optional amber update dot.
fn render_tray_icon(has_updates: bool) -> ksni::Icon {
    const W: usize = 32;
    const H: usize = 32;
    let mut data = vec![0u8; W * H * 4];

    for y in 0..H {
        for x in 0..W {
            let idx = (y * W + x) * 4;
            let fx = x as f32 - 15.5;
            let fy = y as f32 - 15.5;
            // Rounded square SDF (half-size 13, radius 6)
            let qx = fx.abs() - 7.5;
            let qy = fy.abs() - 7.5;
            let dist = (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - 5.5;

            if dist <= 0.5 {
                let alpha = ((0.5 - dist).clamp(0.0, 1.0) * 255.0) as u8;
                // Dark slate background with baby-blue border ring
                let (r, g, b) = if dist > -1.8 {
                    (96u8, 181u8, 255u8)
                } else {
                    (20u8, 28u8, 42u8)
                };
                data[idx] = alpha;
                data[idx + 1] = r;
                data[idx + 2] = g;
                data[idx + 3] = b;
            }
        }
    }

    // Paint clean geometric "W" strokes inside the badge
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
                            buf[idx] = 255;
                            buf[idx + 1] = color.0;
                            buf[idx + 2] = color.1;
                            buf[idx + 3] = color.2;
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

    // Amber notification dot in top-right corner when updates are waiting
    if has_updates {
        for y in 0..H {
            for x in 0..W {
                let d = (x as f32 - 25.0).hypot(y as f32 - 7.0);
                if d <= 4.8 {
                    let idx = (y * W + x) * 4;
                    data[idx] = 255;
                    data[idx + 1] = 251;
                    data[idx + 2] = 191;
                    data[idx + 3] = 36;
                }
            }
        }
    }

    ksni::Icon {
        width: W as i32,
        height: H as i32,
        data,
    }
}

async fn run_check(snap: &Arc<RwLock<TraySnapshot>>, notify: bool) {
    {
        let mut s = snap.write().unwrap();
        s.checking = true;
    }
    let res = async {
        let mut engine = WoWForgeEngine::load()?;
        let flavors = engine.detected_flavors();
        let mut total_addons = 0usize;
        let mut pending = 0usize;
        let mut direct = 0usize;
        for d in flavors {
            let _ = engine.check_updates(d.flavor).await;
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
        Ok::<(usize, usize, usize, bool), anyhow::Error>((
            total_addons,
            pending,
            direct,
            engine.config.tray_notifications,
        ))
    }
    .await;

    let mut s = snap.write().unwrap();
    s.checking = false;
    match res {
        Ok((total, pending, direct, allow_notify)) => {
            let prev = s.pending_updates;
            s.total_addons = total;
            s.pending_updates = pending;
            s.direct_updates = direct;
            s.status_line = if pending > 0 {
                format!("{pending} updates available ({direct} direct) across {total} addons")
            } else {
                format!("All {total} addons up to date")
            };
            if notify && allow_notify && pending > 0 && pending != prev {
                send_notification(
                    "WoW Addon Updates Available",
                    &format!("{pending} addon update(s) ready in WoWForge."),
                );
            }
        }
        Err(e) => {
            s.status_line = format!("Update check error: {e}");
        }
    }
}

async fn run_update_all(snap: &Arc<RwLock<TraySnapshot>>) {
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

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let snap = Arc::new(RwLock::new(TraySnapshot::default()));
    let (tx, mut rx) = mpsc::unbounded_channel();

    // Seed initial counts from saved state quickly
    if let Ok(engine) = WoWForgeEngine::load() {
        let mut s = snap.write().unwrap();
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

    let tray = WoWForgeTray {
        snap: snap.clone(),
        tx: tx.clone(),
    };
    let handle = tray.spawn().await?;

    // Background periodic check loop
    let interval_mins = WoWForgeEngine::load()
        .map(|e| e.config.tray_check_interval_mins.max(5))
        .unwrap_or(60);

    let mut ticker = tokio::time::interval(std::time::Duration::from_secs(interval_mins * 60));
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
                    TrayCmd::Quit => {
                        handle.shutdown().await;
                        break;
                    }
                }
            }
        }
    }

    Ok(())
}
