#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bootstrap;
mod config;
mod db;
mod downloader;
mod i18n;
mod models;
mod scheduler;
mod tray;
mod updater;
mod web;

use crate::bootstrap::BootstrapManager;
use crate::config::{AppPaths, APP_DISPLAY_NAME};
use crate::db::Db;
use crate::downloader::DownloadManager;
use crate::i18n::{resolve_lang, text};
use crate::models::SseEvent;
use crate::scheduler::SyncScheduler;
use crate::web::AppState;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::CreateMutexW;

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "mdc=info".into()),
        )
        .init();

    updater::cleanup_old_exe();

    let is_autostart = std::env::args().any(|a| a == "--autostart");

    // 단일 인스턴스 보장 (중복 실행 시 기존 대시보드 열기; 종료 중인 직전 인스턴스면 잠시 대기)
    let mutex_name: Vec<u16> = "Global\\MDC_Music_Download_Center_Mutex\0"
        .encode_utf16()
        .collect();
    let mut mutex_handle = unsafe { CreateMutexW(std::ptr::null(), 1, mutex_name.as_ptr()) };
    let mut already_running = unsafe { GetLastError() == ERROR_ALREADY_EXISTS };

    let paths = AppPaths::resolve()?;
    let db = Db::open(&paths.db_path, &paths)?;
    let settings = db.get_settings()?;

    if already_running {
        // 직전 프로세스가 방금 '종료'되어 정리 중일 수 있으므로 최대 2초간 확인
        let addr = format!("127.0.0.1:{}", settings.port);
        let mut server_alive = false;
        for _ in 0..8 {
            if std::net::TcpStream::connect(&addr).is_ok() {
                server_alive = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }

        if server_alive {
            let url = format!("http://127.0.0.1:{}", settings.port);
            let _ = open::that(url);
            if !mutex_handle.is_null() {
                unsafe { CloseHandle(mutex_handle) };
            }
            return Ok(());
        } else {
            // 직전 프로세스가 막 종료되었으면 새로 시작
            if !mutex_handle.is_null() {
                unsafe { CloseHandle(mutex_handle) };
            }
            mutex_handle = unsafe { CreateMutexW(std::ptr::null(), 1, mutex_name.as_ptr()) };
            already_running = false;
        }
    }
    let _ = already_running;

    let (tx, _rx) = broadcast::channel::<SseEvent>(256);
    let shutdown = CancellationToken::new();

    let bootstrap = BootstrapManager::new(paths.clone(), tx.clone());
    let needs_initial_setup = bootstrap.has_missing_modules();
    let open_browser_on_bind = !is_autostart || needs_initial_setup;
    let downloader = DownloadManager::new(paths.clone(), db.clone(), bootstrap.clone(), tx.clone());
    let scheduler = SyncScheduler::new(
        paths.clone(),
        db.clone(),
        bootstrap.clone(),
        downloader.clone(),
        tx.clone(),
    );

    let rt_handle = {
        let paths = paths.clone();
        let db = db.clone();
        let bootstrap = bootstrap.clone();
        let downloader = downloader.clone();
        let scheduler = scheduler.clone();
        let tx = tx.clone();
        let shutdown = shutdown.clone();
        let host = if settings.allow_lan {
            "0.0.0.0".to_string()
        } else {
            "127.0.0.1".to_string()
        };
        let port = settings.port;

        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("Tokio runtime build failed");

            rt.block_on(async move {
                // 의존성 자동 부트스트랩 (백그라운드)
                let boot_clone = bootstrap.clone();
                let tx_boot = tx.clone();
                let dl_boot = downloader.clone();
                tokio::spawn(async move {
                    if let Err(e) = boot_clone.ensure_dependencies("initial").await {
                        tracing::error!("Bootstrap error: {}", e);
                        let _ = tx_boot.send(SseEvent::Log {
                            level: "error".to_string(),
                            message: format!("Module install error: {e}"),
                        });
                    } else {
                        dl_boot.wake();
                    }
                });

                // 앱 시작 8초 후 GitHub 앱 자체 업데이트 확인
                let tx_up = tx.clone();
                let shutdown_up = shutdown.clone();
                tokio::spawn(async move {
                    tokio::select! {
                        _ = shutdown_up.cancelled() => return,
                        _ = tokio::time::sleep(std::time::Duration::from_secs(8)) => {}
                    }
                    if let Ok(info) = updater::check_app_update(updater::GITHUB_REPO).await {
                        if info.update_available {
                            let _ = tx_up.send(SseEvent::AppUpdate(info));
                        }
                    }
                });

                let dl_task = tokio::spawn(downloader.clone().run_worker_loop(shutdown.clone()));
                let sched_task = tokio::spawn(scheduler.clone().run_loop(shutdown.clone()));

                let state = AppState {
                    paths,
                    db,
                    bootstrap,
                    downloader,
                    scheduler,
                    tx,
                    shutdown: shutdown.clone(),
                };
                web::run_server(state, &host, port, open_browser_on_bind, shutdown.clone()).await;

                let _ = tokio::join!(dl_task, sched_task);
            });
        })
    };

    let lang = resolve_lang(&settings.language);
    if needs_initial_setup {
        tray::show_toast(
            APP_DISPLAY_NAME,
            text(
                lang,
                "필수 모듈을 설치 중입니다. 대시보드에서 진행 상황을 확인하세요.",
                "Installing required modules. Check progress on the dashboard.",
            ),
        );
    } else {
        let msg = match lang {
            i18n::Lang::Ko => format!("백그라운드에서 실행 중입니다. (포트 {})", settings.port),
            i18n::Lang::En => format!("Running in background. (Port {})", settings.port),
        };
        tray::show_toast(APP_DISPLAY_NAME, &msg);
    }

    // 메인 스레드: Windows 시스템 트레이 메시지 루프
    tray::run_tray_loop(
        settings.port,
        db,
        downloader,
        scheduler,
        tx,
        shutdown.clone(),
    )?;

    shutdown.cancel();
    let _ = rt_handle.join();
    if !mutex_handle.is_null() {
        unsafe { CloseHandle(mutex_handle) };
    }

    Ok(())
}
