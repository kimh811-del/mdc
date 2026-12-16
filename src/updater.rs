use crate::bootstrap::BootstrapManager;
use crate::config::{set_autostart, AppPaths};
use crate::models::{AppUpdateInfo, EngineStatus, SseEvent, UninstallReq};
use anyhow::{Context, Result};
use futures_util::StreamExt;
use serde_json::Value;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use tokio::process::Command;
use tokio::sync::broadcast;

pub const CREATE_NO_WINDOW: u32 = 0x08000000;
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GITHUB_REPO: &str = "kimh811-del/mdc";

pub fn is_installed_mode() -> bool {
    find_uninstaller().is_some()
}

pub fn find_uninstaller() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let unins = dir.join("unins000.exe");
    if unins.exists() {
        Some(unins)
    } else {
        None
    }
}

pub fn cleanup_old_exe() {
    if let Ok(exe) = std::env::current_exe() {
        let old = exe.with_extension("exe.old");
        if old.exists() {
            let _ = std::fs::remove_file(old);
        }
    }
}

pub async fn get_ytdlp_version(paths: &AppPaths) -> Option<String> {
    let ytdlp = paths.ytdlp_path();
    if !ytdlp.exists() {
        return None;
    }
    let output = Command::new(ytdlp)
        .arg("--version")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .await
        .ok()?;
    if output.status.success() {
        let ver = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !ver.is_empty() {
            return Some(ver);
        }
    }
    None
}

pub async fn get_engine_status(paths: &AppPaths, bootstrap: &BootstrapManager) -> EngineStatus {
    let ytdlp_available = paths.ytdlp_path().exists();
    let ffmpeg_available = paths.ffmpeg_path().exists() && paths.ffprobe_path().exists();
    let deno_available = paths.deno_path().exists();
    let ytdlp_version = if ytdlp_available {
        get_ytdlp_version(paths).await
    } else {
        None
    };

    let snap = bootstrap.snapshot();
    EngineStatus {
        app_version: APP_VERSION.to_string(),
        ytdlp_available,
        ytdlp_version,
        ffmpeg_available,
        deno_available,
        is_busy: snap.active,
        busy_reason: if snap.active { Some(snap.reason) } else { None },
        data_dir: paths.data_dir.to_string_lossy().to_string(),
        is_installed_mode: is_installed_mode(),
    }
}

pub async fn update_ytdlp(
    paths: &AppPaths,
    bootstrap: &BootstrapManager,
    tx: &broadcast::Sender<SseEvent>,
) -> Result<String> {
    let ytdlp = paths.ytdlp_path();
    if !ytdlp.exists() {
        anyhow::bail!("yt-dlp.exe is not installed.");
    }

    bootstrap.set_busy_for_update(true);
    let _ = tx.send(SseEvent::Log {
        level: "info".to_string(),
        message: "Checking yt-dlp update...".to_string(),
    });

    let output = Command::new(ytdlp)
        .arg("-U")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .await;

    bootstrap.set_busy_for_update(false);
    let output = output?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let combined = if stderr.is_empty() {
        stdout
    } else {
        format!("{stdout}\n{stderr}")
    };

    let _ = tx.send(SseEvent::Log {
        level: if output.status.success() {
            "info".to_string()
        } else {
            "warn".to_string()
        },
        message: format!("[yt-dlp -U] {}", combined.trim()),
    });

    if output.status.success() {
        Ok(combined)
    } else {
        anyhow::bail!("yt-dlp update failed: {combined}")
    }
}

fn normalize_github_repo(raw: &str) -> Option<String> {
    let s = raw.trim().trim_end_matches('/').trim_end_matches(".git");
    if s.is_empty() {
        return None;
    }
    let stripped = s
        .strip_prefix("https://github.com/")
        .or_else(|| s.strip_prefix("http://github.com/"))
        .or_else(|| s.strip_prefix("github.com/"))
        .unwrap_or(s);
    let parts: Vec<&str> = stripped.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() >= 2 {
        Some(format!("{}/{}", parts[0], parts[1]))
    } else {
        None
    }
}

fn parse_semver(v: &str) -> (u32, u32, u32) {
    let clean = v.trim().trim_start_matches('v').trim_start_matches('V');
    let mut parts = clean.split('.').map(|p| {
        p.chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse::<u32>()
            .unwrap_or(0)
    });
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

pub async fn check_app_update(github_repo: &str) -> Result<AppUpdateInfo> {
    let Some(repo) = normalize_github_repo(github_repo) else {
        return Ok(AppUpdateInfo {
            current_version: APP_VERSION.to_string(),
            latest_version: None,
            update_available: false,
            release_notes: None,
            release_url: None,
            download_url: None,
            is_installer_asset: false,
        });
    };

    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let client = reqwest::Client::builder()
        .user_agent(format!("MDC/{APP_VERSION}"))
        .build()?;
    let resp = client
        .get(&url)
        .send()
        .await?
        .error_for_status()
        .with_context(|| format!("GitHub release lookup failed: {repo}"))?;

    let json: Value = resp.json().await?;
    let tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let release_notes = json
        .get("body")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let release_url = json
        .get("html_url")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let installed_mode = is_installed_mode();
    let mut setup_url = None;
    let mut exe_url = None;

    if let Some(assets) = json.get("assets").and_then(|v| v.as_array()) {
        for a in assets {
            let name = a
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase();
            let dl = a
                .get("browser_download_url")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            if name.ends_with(".exe") {
                if name.contains("setup") || name.contains("installer") {
                    setup_url = dl;
                } else if name.contains("mdc") {
                    exe_url = dl;
                }
            }
        }
    }

    let (download_url, is_installer_asset) = if installed_mode && setup_url.is_some() {
        (setup_url, true)
    } else if exe_url.is_some() {
        (exe_url, false)
    } else {
        (setup_url, true)
    };

    let update_available = !tag.is_empty() && parse_semver(&tag) > parse_semver(APP_VERSION);

    Ok(AppUpdateInfo {
        current_version: APP_VERSION.to_string(),
        latest_version: if tag.is_empty() { None } else { Some(tag) },
        update_available,
        release_notes,
        release_url,
        download_url,
        is_installer_asset,
    })
}

pub async fn apply_app_update(info: &AppUpdateInfo) -> Result<()> {
    let dl_url = info
        .download_url
        .as_deref()
        .context("No downloadable Windows .exe asset found in the latest GitHub release.")?;

    let client = reqwest::Client::builder()
        .user_agent(format!("MDC/{APP_VERSION}"))
        .build()?;
    let resp = client.get(dl_url).send().await?.error_for_status()?;

    if info.is_installer_asset {
        let setup_path = std::env::temp_dir().join("MDC_Update_Setup.exe");
        let mut file = std::fs::File::create(&setup_path)?;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            file.write_all(&chunk?)?;
        }
        file.flush()?;
        drop(file);

        std::process::Command::new(&setup_path)
            .args(["/SILENT", "/CLOSEAPPLICATIONS", "/RESTARTAPPLICATIONS"])
            .spawn()?;
    } else {
        let current_exe = std::env::current_exe()?;
        let new_exe = current_exe.with_extension("exe.new");
        let old_exe = current_exe.with_extension("exe.old");

        let mut file = std::fs::File::create(&new_exe)?;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            file.write_all(&chunk?)?;
        }
        file.flush()?;
        drop(file);

        if old_exe.exists() {
            let _ = std::fs::remove_file(&old_exe);
        }
        std::fs::rename(&current_exe, &old_exe)?;
        if let Err(e) = std::fs::rename(&new_exe, &current_exe) {
            let _ = std::fs::rename(&old_exe, &current_exe);
            return Err(e.into());
        }
        std::process::Command::new(&current_exe).spawn()?;
    }

    Ok(())
}

/// 현재 앱 및 선택된 모듈/다운로드 폴더 삭제(제거)
pub fn schedule_app_uninstall(
    paths: &AppPaths,
    default_save_dir: &str,
    req: &UninstallReq,
) -> Result<()> {
    let _ = set_autostart(false);

    if req.remove_modules {
        for p in [
            paths.ytdlp_path(),
            paths.ffmpeg_path(),
            paths.ffprobe_path(),
            paths.deno_path(),
        ] {
            if p.exists() {
                let _ = std::fs::remove_file(p);
            }
        }
    }

    let mut script_lines = vec!["Start-Sleep -Seconds 2".to_string()];

    if req.remove_modules {
        let bin_str = escape_ps(&paths.bin_dir);
        let db_str = escape_ps(&paths.db_path);
        let db_wal = escape_ps(&PathBuf::from(format!("{}-wal", paths.db_path.display())));
        let db_shm = escape_ps(&PathBuf::from(format!("{}-shm", paths.db_path.display())));
        let cookies_str = escape_ps(&paths.cookies_default_path);
        script_lines.push(format!("Remove-Item -LiteralPath '{bin_str}' -Recurse -Force -ErrorAction SilentlyContinue"));
        script_lines.push(format!("Remove-Item -LiteralPath '{db_str}' -Force -ErrorAction SilentlyContinue"));
        script_lines.push(format!("Remove-Item -LiteralPath '{db_wal}' -Force -ErrorAction SilentlyContinue"));
        script_lines.push(format!("Remove-Item -LiteralPath '{db_shm}' -Force -ErrorAction SilentlyContinue"));
        script_lines.push(format!("Remove-Item -LiteralPath '{cookies_str}' -Force -ErrorAction SilentlyContinue"));
    }

    if req.remove_downloads && !default_save_dir.trim().is_empty() {
        let dl_str = escape_ps(Path::new(default_save_dir.trim()));
        script_lines.push(format!("Remove-Item -LiteralPath '{dl_str}' -Recurse -Force -ErrorAction SilentlyContinue"));
    }

    if let Some(uninstaller) = find_uninstaller() {
        // 설치형: Inno Setup 언인스톨러 실행
        let unins_str = escape_ps(&uninstaller);
        script_lines.push(format!("Start-Process -FilePath '{unins_str}'"));
    } else if let Ok(current_exe) = std::env::current_exe() {
        // 포터블형: 실행 파일 본인 삭제
        let exe_str = escape_ps(&current_exe);
        script_lines.push(format!("Remove-Item -LiteralPath '{exe_str}' -Force -ErrorAction SilentlyContinue"));
    }

    let script = script_lines.join("; ");
    std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;

    Ok(())
}

fn escape_ps(path: &Path) -> String {
    path.to_string_lossy().replace('\'', "''")
}
