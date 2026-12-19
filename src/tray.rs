use crate::config::{is_autostart_enabled, set_autostart, APP_DISPLAY_NAME};
use crate::db::Db;
use crate::downloader::DownloadManager;
use crate::i18n::{resolve_lang, text};
use crate::models::SseEvent;
use crate::scheduler::SyncScheduler;
use anyhow::Result;
use std::os::windows::process::CommandExt;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, KillTimer, PostQuitMessage, SetTimer, TranslateMessage, MSG,
};

pub fn show_toast(title: &str, body: &str) {
    let t = title.replace('\'', "''");
    let b = body.replace('\'', "''");
    let script = format!(
        "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null; \
         $xml = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02); \
         $text = $xml.GetElementsByTagName('text'); \
         $text[0].AppendChild($xml.CreateTextNode('{t}')) > $null; \
         $text[1].AppendChild($xml.CreateTextNode('{b}')) > $null; \
         $toast = [Windows.UI.Notifications.ToastNotification]::new($xml); \
         [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('{{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}}\\WindowsPowerShell\\v1.0\\powershell.exe').Show($toast)"
    );
    let _ = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(0x08000000)
        .spawn();
}

fn generate_tray_icon() -> Result<Icon> {
    let size = 32u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            let dx = x as f32 - 15.5;
            let dy = y as f32 - 15.5;
            let dist = (dx * dx + dy * dy).sqrt();

            if dist <= 14.5 {
                let t = (x + y) as f32 / 64.0;
                let r = (59.0 * (1.0 - t) + 16.0 * t) as u8;
                let g = (130.0 * (1.0 - t) + 185.0 * t) as u8;
                let b = (246.0 * (1.0 - t) + 129.0 * t) as u8;
                rgba[idx] = r;
                rgba[idx + 1] = g;
                rgba[idx + 2] = b;
                rgba[idx + 3] = 255;

                let in_stem = (14..=17).contains(&x) && (8..=19).contains(&y);
                let in_head = y >= 16 && y <= 22 && (x as i32 - 15).abs() <= (22 - y as i32);
                let in_bar = (10..=21).contains(&x) && (23..=25).contains(&y);
                if in_stem || in_head || in_bar {
                    rgba[idx] = 255;
                    rgba[idx + 1] = 255;
                    rgba[idx + 2] = 255;
                    rgba[idx + 3] = 255;
                }
            }
        }
    }
    Ok(Icon::from_rgba(rgba, size, size)?)
}

pub fn run_tray_loop(
    port: u16,
    db: Db,
    downloader: DownloadManager,
    scheduler: SyncScheduler,
    tx: broadcast::Sender<SseEvent>,
    shutdown: CancellationToken,
) -> Result<()> {
    let settings = db.get_settings().ok();
    let lang = resolve_lang(
        settings
            .as_ref()
            .map(|s| s.language.as_str())
            .unwrap_or("auto"),
    );

    let icon = generate_tray_icon()?;
    let menu = Menu::new();
    let item_open = MenuItem::new(
        text(lang, "웹 대시보드 열기", "Open Web Dashboard"),
        true,
        None,
    );
    let item_sync = MenuItem::new(
        text(lang, "지금 전체 동기화", "Sync All Now"),
        true,
        None,
    );
    let paused_now = settings.map(|s| s.paused).unwrap_or(false);
    let item_pause = MenuItem::new(
        if paused_now {
            text(lang, "동기화 재개", "Resume Sync")
        } else {
            text(lang, "동기화 일시정지", "Pause Sync")
        },
        true,
        None,
    );
    let item_autostart = CheckMenuItem::new(
        text(lang, "Windows 시작 시 자동 실행", "Start with Windows"),
        true,
        is_autostart_enabled(),
        None,
    );
    let item_quit = MenuItem::new(text(lang, "종료", "Exit"), true, None);

    menu.append(&item_open)?;
    menu.append(&item_sync)?;
    menu.append(&item_pause)?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&item_autostart)?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&item_quit)?;

    let mut tray_icon = Some(
        TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip(APP_DISPLAY_NAME)
            .with_icon(icon)
            .build()?,
    );

    let id_open: MenuId = item_open.id().clone();
    let id_sync: MenuId = item_sync.id().clone();
    let id_pause: MenuId = item_pause.id().clone();
    let id_autostart: MenuId = item_autostart.id().clone();
    let id_quit: MenuId = item_quit.id().clone();

    let url = format!("http://127.0.0.1:{port}");
    let tray_rx = TrayIconEvent::receiver();
    let menu_rx = MenuEvent::receiver();

    unsafe {
        let timer_id = SetTimer(std::ptr::null_mut(), 0, 100, None);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);

            if shutdown.is_cancelled() {
                if timer_id != 0 {
                    KillTimer(std::ptr::null_mut(), timer_id);
                }
                PostQuitMessage(0);
                continue;
            }

            while let Ok(ev) = tray_rx.try_recv() {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
                | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } = ev
                {
                    let _ = open::that(&url);
                }
            }

            while let Ok(ev) = menu_rx.try_recv() {
                if ev.id == id_open {
                    let _ = open::that(&url);
                } else if ev.id == id_sync {
                    scheduler.trigger_all();
                    show_toast(
                        APP_DISPLAY_NAME,
                        text(
                            lang,
                            "전체 재생목록 동기화를 시작했습니다.",
                            "Started syncing all playlists.",
                        ),
                    );
                } else if ev.id == id_pause {
                    let cur = db.get_settings().map(|s| s.paused).unwrap_or(false);
                    let next = !cur;
                    let _ = db.set_paused(next);
                    if !next {
                        downloader.wake();
                    }
                    let _ = tx.send(SseEvent::PauseState { paused: next });
                    item_pause.set_text(if next {
                        text(lang, "동기화 재개", "Resume Sync")
                    } else {
                        text(lang, "동기화 일시정지", "Pause Sync")
                    });
                } else if ev.id == id_autostart {
                    let next = item_autostart.is_checked();
                    let _ = set_autostart(next);
                } else if ev.id == id_quit {
                    tray_icon.take();
                    shutdown.cancel();
                    if timer_id != 0 {
                        KillTimer(std::ptr::null_mut(), timer_id);
                    }
                    PostQuitMessage(0);
                }
            }
        }
    }

    Ok(())
}
