use crate::bootstrap::BootstrapManager;
use crate::config::AppPaths;
use crate::db::Db;
use crate::downloader::DownloadManager;
use crate::models::{Playlist, SseEvent};
use crate::updater::{update_ytdlp, CREATE_NO_WINDOW};
use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use tokio::process::Command;
use tokio::sync::{broadcast, Mutex, Notify};
use tokio_util::sync::CancellationToken;
use unicode_normalization::UnicodeNormalization;

#[derive(Clone)]
pub struct SyncScheduler {
    paths: AppPaths,
    db: Db,
    bootstrap: BootstrapManager,
    downloader: DownloadManager,
    tx: broadcast::Sender<SseEvent>,
    wake_notify: Arc<Notify>,
    sync_lock: Arc<Mutex<()>>,
}

struct RemoteEntry {
    video_id: String,
    title: String,
    index: i64,
}

impl SyncScheduler {
    pub fn new(
        paths: AppPaths,
        db: Db,
        bootstrap: BootstrapManager,
        downloader: DownloadManager,
        tx: broadcast::Sender<SseEvent>,
    ) -> Self {
        Self {
            paths,
            db,
            bootstrap,
            downloader,
            tx,
            wake_notify: Arc::new(Notify::new()),
            sync_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn trigger_all(&self) {
        let sched = self.clone();
        tokio::spawn(async move {
            let _ = sched.sync_all_enabled().await;
        });
    }

    pub fn trigger_one(&self, playlist_id: i64) {
        let sched = self.clone();
        tokio::spawn(async move {
            if let Ok(Some(pl)) = sched.db.get_playlist(playlist_id) {
                let _ = sched.sync_playlist(&pl).await;
            }
        });
    }

    /// 원격 재생목록의 실제 제목을 조회하고 불필요한 접미사/ID를 정리해서 반환
    pub async fn fetch_playlist_title(&self, url: &str) -> Option<String> {
        if !self.paths.ytdlp_path().exists() {
            return None;
        }
        let settings = self.db.get_settings().ok()?;
        let mut cmd = Command::new(self.paths.ytdlp_path());
        cmd.creation_flags(CREATE_NO_WINDOW)
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8");
        cmd.args(["--flat-playlist", "--playlist-items", "1", "-J", "--no-warnings"]);
        if self.paths.deno_path().exists() {
            cmd.arg("--js-runtimes")
                .arg(format!("deno:{}", self.paths.deno_path().display()));
        }
        if !settings.cookies_path.trim().is_empty() && Path::new(&settings.cookies_path).exists() {
            cmd.arg("--cookies").arg(settings.cookies_path.trim());
        }
        cmd.arg(url.trim());

        let output = cmd.output().await.ok()?;
        if !output.status.success() {
            return None;
        }
        let json: Value = serde_json::from_slice(&output.stdout).ok()?;
        let raw = json
            .get("title")
            .or_else(|| json.get("playlist_title"))
            .and_then(|v| v.as_str())?;

        let cleaned = clean_playlist_title(raw);
        if cleaned.is_empty() {
            None
        } else {
            Some(cleaned)
        }
    }

    pub async fn run_loop(self, shutdown: CancellationToken) {
        // 시작 5초 후 1회 yt-dlp 자동 업데이트 체크
        let paths_up = self.paths.clone();
        let db_up = self.db.clone();
        let boot_up = self.bootstrap.clone();
        let dl_up = self.downloader.clone();
        let tx_up = self.tx.clone();
        let shutdown_up = shutdown.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = shutdown_up.cancelled() => return,
                _ = tokio::time::sleep(std::time::Duration::from_secs(5)) => {}
            }
            loop {
                let hours = db_up
                    .get_settings()
                    .map(|s| s.ytdlp_update_hours)
                    .unwrap_or(24);
                if hours > 0 && !boot_up.is_busy() && paths_up.ytdlp_path().exists() {
                    let _ = update_ytdlp(&paths_up, &boot_up, &tx_up).await;
                    dl_up.wake();
                }
                let wait_secs = if hours <= 0 { 3600 } else { (hours as u64) * 3600 };
                tokio::select! {
                    _ = shutdown_up.cancelled() => break,
                    _ = tokio::time::sleep(std::time::Duration::from_secs(wait_secs)) => {}
                }
            }
        });

        loop {
            if shutdown.is_cancelled() {
                break;
            }

            let paused = self.db.get_settings().map(|s| s.paused).unwrap_or(false);
            if !paused && !self.bootstrap.is_busy() && self.paths.ytdlp_path().exists() {
                if let Ok(due) = self.db.list_due_playlists() {
                    for pl in due {
                        if shutdown.is_cancelled() {
                            break;
                        }
                        let _ = self.sync_playlist(&pl).await;
                    }
                }
            }

            tokio::select! {
                _ = shutdown.cancelled() => break,
                _ = self.wake_notify.notified() => {},
                _ = tokio::time::sleep(std::time::Duration::from_secs(30)) => {},
            }
        }
    }

    pub async fn sync_all_enabled(&self) -> Result<()> {
        let list = self.db.list_playlists()?;
        for pl in list.into_iter().filter(|p| p.enabled) {
            let _ = self.sync_playlist(&pl).await;
        }
        Ok(())
    }

    pub async fn sync_playlist(&self, pl: &Playlist) -> Result<()> {
        let _guard = self.sync_lock.lock().await;
        if !self.paths.ytdlp_path().exists() {
            anyhow::bail!("yt-dlp.exe가 아직 준비되지 않았습니다.");
        }

        self.emit_log("info", format!("[{}] 동기화 시작...", pl.alias));

        // 절전 복구 직후 네트워크 미연결 오작동 방지: 연결 확인 + 지수 백오프 재시도
        if let Err(e) = self.wait_for_network().await {
            let msg = format!("네트워크 연결 확인 실패(삭제 보류): {e}");
            let _ = self
                .db
                .update_playlist_sync_times(pl.id, pl.interval_minutes, Some(&msg));
            let _ = self.tx.send(SseEvent::PlaylistUpdate { playlist_id: pl.id });
            self.emit_log("warn", format!("[{}] {}", pl.alias, msg));
            return Err(e);
        }

        let entries = match self.fetch_remote_playlist(pl).await {
            Ok(v) => v,
            Err(e) => {
                let msg = format!("원격 목록 조회 실패(삭제 보류): {e}");
                let _ = self
                    .db
                    .update_playlist_sync_times(pl.id, pl.interval_minutes, Some(&msg));
                let _ = self.tx.send(SseEvent::PlaylistUpdate { playlist_id: pl.id });
                self.emit_log("error", format!("[{}] {}", pl.alias, msg));
                return Err(e);
            }
        };

        let settings = self.db.get_settings()?;
        let existing = self.db.get_playlist_videos(pl.id)?;

        // 대량 삭제 보호: 기존 완료 영상이 10개 이상인데 원격 목록이 0개면 이상 응답으로 간주
        let completed_count = existing.iter().filter(|v| v.status == "completed").count();
        if completed_count >= 10 && entries.is_empty() {
            let msg = "원격 목록이 비어 있어 안전을 위해 미러링 삭제를 보류했습니다.";
            let _ = self
                .db
                .update_playlist_sync_times(pl.id, pl.interval_minutes, Some(msg));
            let _ = self.tx.send(SseEvent::PlaylistUpdate { playlist_id: pl.id });
            self.emit_log("warn", format!("[{}] {}", pl.alias, msg));
            return Ok(());
        }

        let mut remote_ids = HashSet::new();
        for entry in &entries {
            remote_ids.insert(entry.video_id.clone());
        }

        // 1. 신규 또는 로컬 파일 유실 영상 큐 등록 (단, 저장 폴더에 이미 같은 제목 파일이 있으면 즉시 완료 인식)
        let existing_map: std::collections::HashMap<String, _> = existing
            .iter()
            .map(|v| (v.video_id.clone(), v))
            .collect();
        let disk_files = crate::downloader::scan_existing_media_map(
            Path::new(&pl.save_dir),
            &pl.format_preset,
        );

        let mut enqueued = 0usize;
        let mut matched_existing = 0usize;
        for entry in &entries {
            if pl.keep_limit > 0 && entry.index > pl.keep_limit {
                continue;
            }
            let check_existing_on_disk = match existing_map.get(&entry.video_id) {
                None => true,
                Some(rec) => rec.status != "completed" && rec.status != "unavailable",
            };
            if check_existing_on_disk {
                let key = crate::downloader::normalize_title_key(&entry.title);
                if let Some(existing_path) = disk_files.get(&key) {
                    self.db.upsert_video_completed(
                        pl.id,
                        &entry.video_id,
                        &entry.title,
                        entry.index,
                        existing_path,
                    )?;
                    matched_existing += 1;
                    continue;
                }
            }

            let need_download = match existing_map.get(&entry.video_id) {
                None => true,
                Some(rec) => {
                    if rec.status == "completed" {
                        let file_exists = rec
                            .local_path
                            .as_deref()
                            .map(|p| Path::new(p).exists())
                            .unwrap_or(false);
                        if !file_exists {
                            true
                        } else {
                            let _ = self.db.reset_video_missed_count(
                                pl.id,
                                &entry.video_id,
                                entry.index,
                            );
                            false
                        }
                    } else {
                        rec.status == "failed" || rec.status == "deleted"
                    }
                }
            };

            if need_download {
                self.db.upsert_video_queued(
                    pl.id,
                    &entry.video_id,
                    &entry.title,
                    entry.index,
                )?;
                let video_url = format!("https://www.youtube.com/watch?v={}", entry.video_id);
                self.db.enqueue_job(
                    "playlist_video",
                    Some(pl.id),
                    Some(&entry.video_id),
                    &video_url,
                    &entry.title,
                    &pl.format_preset,
                    &pl.save_dir,
                )?;
                enqueued += 1;
            }
        }

        if matched_existing > 0 {
            let _ = self.tx.send(SseEvent::PlaylistUpdate { playlist_id: pl.id });
            self.emit_log(
                "info",
                format!(
                    "[{}] 기존 저장 파일 {}개를 DB 완료 상태로 자동 연결했습니다.",
                    pl.alias, matched_existing
                ),
            );
        }

        if enqueued > 0 {
            self.downloader.wake();
        }

        // 2. 미러링 삭제 & 보관 개수 제한 정리
        let mut deleted_count = 0usize;
        if pl.mirror_delete_mode != "none" {
            for rec in &existing {
                if rec.status != "completed" {
                    continue;
                }
                let missing_remote = !remote_ids.contains(&rec.video_id);
                let over_keep_limit = pl.keep_limit > 0
                    && entries
                        .iter()
                        .find(|e| e.video_id == rec.video_id)
                        .map(|e| e.index > pl.keep_limit)
                        .unwrap_or(false);

                if missing_remote || over_keep_limit {
                    let count = self.db.increment_video_missed(rec.id)?;
                    if count >= settings.missed_grace_count {
                        if let Some(ref path_str) = rec.local_path {
                            let p = Path::new(path_str);
                            if p.exists() {
                                let del_res = if pl.mirror_delete_mode == "permanent" {
                                    std::fs::remove_file(p).map_err(anyhow::Error::from)
                                } else {
                                    trash::delete(p).map_err(anyhow::Error::from)
                                };
                                if let Err(err) = del_res {
                                    self.emit_log(
                                        "warn",
                                        format!("[{}] 로컬 파일 삭제 실패 ({}): {}", pl.alias, path_str, err),
                                    );
                                    continue;
                                }
                            }
                        }
                        self.db.delete_video_record(rec.id)?;
                        deleted_count += 1;
                        self.emit_log(
                            "info",
                            format!("[{}] 미러링 삭제됨: {}", pl.alias, rec.title),
                        );
                    }
                }
            }
        }

        self.db
            .update_playlist_sync_times(pl.id, pl.interval_minutes, None)?;
        let _ = self.tx.send(SseEvent::PlaylistUpdate { playlist_id: pl.id });
        self.emit_log(
            "info",
            format!(
                "[{}] 동기화 완료 (원격 {}개, 신규 큐 {}개, 미러링 삭제 {}개)",
                pl.alias,
                entries.len(),
                enqueued,
                deleted_count
            ),
        );
        Ok(())
    }

    async fn wait_for_network(&self) -> Result<()> {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(5))
            .build()?;

        let mut last_err = None;
        for attempt in 0..3 {
            match client.head("https://www.youtube.com").send().await {
                Ok(_) => return Ok(()),
                Err(e) => {
                    last_err = Some(e);
                    let wait = 2u64.pow(attempt as u32);
                    tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
                }
            }
        }
        Err(anyhow::anyhow!(
            "네트워크 응답 없음: {:?}",
            last_err.map(|e| e.to_string())
        ))
    }

    async fn fetch_remote_playlist(&self, pl: &Playlist) -> Result<Vec<RemoteEntry>> {
        let settings = self.db.get_settings()?;
        let mut cmd = Command::new(self.paths.ytdlp_path());
        cmd.creation_flags(CREATE_NO_WINDOW)
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8");
        cmd.args(["--flat-playlist", "-J", "--no-warnings"]);
        if self.paths.deno_path().exists() {
            cmd.arg("--js-runtimes")
                .arg(format!("deno:{}", self.paths.deno_path().display()));
        }

        if !settings.cookies_path.trim().is_empty() && Path::new(&settings.cookies_path).exists() {
            cmd.arg("--cookies").arg(settings.cookies_path.trim());
        }

        cmd.arg(&pl.url);
        let output = cmd.output().await.context("yt-dlp 실행 실패")?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            anyhow::bail!("{}", err);
        }

        let json: Value =
            serde_json::from_slice(&output.stdout).context("재생목록 JSON 파싱 실패")?;
        let arr = json
            .get("entries")
            .and_then(|v| v.as_array())
            .context("entries 배열이 없습니다")?;

        let mut list = Vec::new();
        for (idx, item) in arr.iter().enumerate() {
            let Some(vid) = item.get("id").and_then(|v| v.as_str()) else {
                continue;
            };
            let title = item
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();

            let is_unavail = title == "[Deleted video]"
                || title == "[Private video]"
                || item.get("availability").and_then(|v| v.as_str()) == Some("private");

            if is_unavail && pl.delete_unavailable {
                continue;
            }

            list.push(RemoteEntry {
                video_id: vid.to_string(),
                title,
                index: (idx + 1) as i64,
            });
        }
        Ok(list)
    }

    fn emit_log(&self, level: &str, message: String) {
        tracing::info!("{}", message);
        let _ = self.tx.send(SseEvent::Log {
            level: level.to_string(),
            message,
        });
    }
}

fn clean_playlist_title(raw: &str) -> String {
    let mut s: String = raw.trim().nfc().collect();
    for suffix in [" - YouTube Music", " - YouTube", " (Playlist)"] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            s = stripped.trim().to_string();
        }
    }
    // 끝에 붙은 [ID] 등 대괄호 접미사 제거
    while let Some(open_idx) = s.rfind('[') {
        if s.ends_with(']') && open_idx > 0 {
            s = s[..open_idx].trim().to_string();
        } else {
            break;
        }
    }
    // 파일/폴더명 금지 문자 정리
    let sanitized: String = s
        .chars()
        .filter(|c| !"\\/:*?\"<>|".contains(*c))
        .collect();
    sanitized.trim().to_string()
}
