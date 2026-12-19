use crate::bootstrap::BootstrapManager;
use crate::config::AppPaths;
use crate::db::Db;
use crate::models::{JobRecord, SseEvent};
use crate::updater::CREATE_NO_WINDOW;
use anyhow::Result;
use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{broadcast, Notify, Semaphore};
use tokio_util::sync::CancellationToken;
use unicode_normalization::UnicodeNormalization;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_ALL_ACCESS};

/// Windows Job Object 래퍼: 드롭 시 할당된 프로세스 및 하위 자식(ffmpeg 등)까지 일괄 종료
struct JobObjectGuard(HANDLE);

unsafe impl Send for JobObjectGuard {}
unsafe impl Sync for JobObjectGuard {}

impl JobObjectGuard {
    fn new() -> Option<Self> {
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                CloseHandle(handle);
                return None;
            }
            Some(Self(handle))
        }
    }

    fn assign_pid(&self, pid: u32) {
        unsafe {
            let proc_handle = OpenProcess(PROCESS_ALL_ACCESS, 0, pid);
            if !proc_handle.is_null() {
                AssignProcessToJobObject(self.0, proc_handle);
                CloseHandle(proc_handle);
            }
        }
    }
}

impl Drop for JobObjectGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() {
                CloseHandle(self.0);
            }
        }
    }
}

#[derive(Clone)]
pub struct DownloadManager {
    paths: AppPaths,
    db: Db,
    bootstrap: BootstrapManager,
    tx: broadcast::Sender<SseEvent>,
    notify: Arc<Notify>,
    active_cancellers: Arc<Mutex<HashMap<i64, CancellationToken>>>,
}

impl DownloadManager {
    pub fn new(
        paths: AppPaths,
        db: Db,
        bootstrap: BootstrapManager,
        tx: broadcast::Sender<SseEvent>,
    ) -> Self {
        Self {
            paths,
            db,
            bootstrap,
            tx,
            notify: Arc::new(Notify::new()),
            active_cancellers: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn wake(&self) {
        self.notify.notify_one();
    }

    pub fn cancel_job(&self, job_id: i64) -> Result<()> {
        if let Some(tok) = self.active_cancellers.lock().unwrap().get(&job_id) {
            tok.cancel();
        } else {
            self.db
                .finish_job(job_id, "cancelled", None, Some("사용자에 의해 취소됨"))?;
            let _ = self.tx.send(SseEvent::JobUpdate {
                job_id,
                status: "cancelled".to_string(),
            });
        }
        Ok(())
    }

    pub async fn run_worker_loop(self, shutdown: CancellationToken) {
        let mut current_limit = self
            .db
            .get_settings()
            .map(|s| s.max_concurrency)
            .unwrap_or(2);
        let mut semaphore = Arc::new(Semaphore::new(current_limit));

        loop {
            if shutdown.is_cancelled() {
                break;
            }

            let settings = match self.db.get_settings() {
                Ok(s) => s,
                Err(_) => {
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    continue;
                }
            };

            if settings.max_concurrency != current_limit {
                current_limit = settings.max_concurrency;
                semaphore = Arc::new(Semaphore::new(current_limit));
            }

            if settings.paused
                || self.bootstrap.is_busy()
                || !self.paths.ytdlp_path().exists()
            {
                tokio::select! {
                    _ = shutdown.cancelled() => break,
                    _ = self.notify.notified() => {},
                    _ = tokio::time::sleep(std::time::Duration::from_secs(3)) => {},
                }
                continue;
            }

            let permit = tokio::select! {
                _ = shutdown.cancelled() => break,
                p = semaphore.clone().acquire_owned() => match p {
                    Ok(p) => p,
                    Err(_) => break,
                }
            };

            match self.db.pop_next_queued_job() {
                Ok(Some(job)) => {
                    let mgr = self.clone();
                    let job_shutdown = shutdown.child_token();
                    tokio::spawn(async move {
                        let _permit = permit;
                        mgr.execute_job(job, job_shutdown).await;
                    });
                }
                _ => {
                    drop(permit);
                    tokio::select! {
                        _ = shutdown.cancelled() => break,
                        _ = self.notify.notified() => {},
                        _ = tokio::time::sleep(std::time::Duration::from_secs(2)) => {},
                    }
                }
            }
        }
    }

    async fn execute_job(&self, job: JobRecord, shutdown: CancellationToken) {
        let cancel_tok = shutdown.child_token();
        self.active_cancellers
            .lock()
            .unwrap()
            .insert(job.id, cancel_tok.clone());

        let _ = self.tx.send(SseEvent::JobUpdate {
            job_id: job.id,
            status: "downloading".to_string(),
        });

        let result = self.run_ytdlp_download(&job, cancel_tok.clone()).await;

        self.active_cancellers.lock().unwrap().remove(&job.id);

        match result {
            Ok(filepath) => {
                let _ = self
                    .db
                    .finish_job(job.id, "completed", Some(&filepath), None);
                if let (Some(pid), Some(vid)) = (job.playlist_id, job.video_id.as_deref()) {
                    let _ = self.db.mark_video_completed(pid, vid, &filepath);
                }
                let _ = self.tx.send(SseEvent::JobUpdate {
                    job_id: job.id,
                    status: "completed".to_string(),
                });
                let _ = self.tx.send(SseEvent::Log {
                    level: "info".to_string(),
                    message: format!("다운로드 완료: {}", filepath),
                });
            }
            Err(e) => {
                let msg = e.to_string();
                let status = if cancel_tok.is_cancelled() {
                    "cancelled"
                } else {
                    "failed"
                };
                let _ = self.db.finish_job(job.id, status, None, Some(&msg));
                if let (Some(pid), Some(vid)) = (job.playlist_id, job.video_id.as_deref()) {
                    if status == "failed" {
                        let _ = self.db.mark_video_failed(pid, vid, &msg);
                    }
                }
                let _ = self.tx.send(SseEvent::JobUpdate {
                    job_id: job.id,
                    status: status.to_string(),
                });
                let _ = self.tx.send(SseEvent::Log {
                    level: "error".to_string(),
                    message: format!("다운로드 실패 ({}): {}", job.url, msg),
                });
            }
        }
    }

    async fn run_ytdlp_download(&self, job: &JobRecord, cancel: CancellationToken) -> Result<String> {
        std::fs::create_dir_all(&job.save_dir)?;

        // 저장 폴더에 동일한 제목의 정상 파일이 이미 존재하면 다운로드 건너뛰기
        if let Some(existing_path) =
            find_existing_media_file(Path::new(&job.save_dir), &job.title, &job.format_preset)
        {
            let path_str = normalize_file_path_nfc(&existing_path.to_string_lossy());
            let _ = self.tx.send(SseEvent::Log {
                level: "info".to_string(),
                message: format!("기존 파일 확인됨(건너뜀): {}", path_str),
            });
            return Ok(path_str);
        }

        let job_temp_dir = self.paths.temp_dir.join(format!("job_{}", job.id));
        let _ = std::fs::remove_dir_all(&job_temp_dir);
        std::fs::create_dir_all(&job_temp_dir)?;
        let settings = self.db.get_settings()?;

        let meta_file = job_temp_dir.join("filepath.txt");

        let mut cmd = Command::new(self.paths.ytdlp_path());
        cmd.creation_flags(CREATE_NO_WINDOW)
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        cmd.arg("--ffmpeg-location").arg(&self.paths.bin_dir);
        if self.paths.deno_path().exists() {
            cmd.arg("--js-runtimes")
                .arg(format!("deno:{}", self.paths.deno_path().display()));
        }
        cmd.arg("--newline");
        cmd.arg("--no-playlist");
        cmd.arg("--no-simulate");
        cmd.arg("--force-ipv4");
        cmd.arg("--sleep-requests").arg("1");
        cmd.arg("--sleep-interval").arg("2");
        cmd.arg("--max-sleep-interval").arg("5");
        cmd.arg("--retries").arg("5");
        cmd.arg("--fragment-retries").arg("5");
        cmd.arg("--retry-sleep").arg("3");
        cmd.arg("--progress-template").arg(
            "download:MDC_PROG|%(progress._percent_str)s|%(progress._speed_str)s|%(progress._eta_str)s",
        );
        cmd.arg("--print-to-file")
            .arg("after_move:%(filepath)s")
            .arg(&meta_file);
        cmd.arg("-P").arg(format!("temp:{}", job_temp_dir.display()));
        cmd.arg("-P").arg(format!("home:{}", job.save_dir));
        cmd.arg("-o").arg("%(title)s.%(ext)s");

        if !settings.cookies_path.trim().is_empty() && Path::new(&settings.cookies_path).exists() {
            cmd.arg("--cookies").arg(settings.cookies_path.trim());
        }

        // 재생목록 SponsorBlock 옵션 확인
        if let Some(pid) = job.playlist_id {
            if let Ok(Some(pl)) = self.db.get_playlist(pid) {
                if pl.sponsorblock {
                    cmd.arg("--sponsorblock-remove").arg("sponsor,intro,outro");
                }
            }
        }

        match job.format_preset.as_str() {
            "best_mp4" => {
                cmd.args([
                    "-f",
                    "bv*[ext=mp4]+ba[ext=m4a]/b[ext=mp4]/bv*+ba/b",
                    "--merge-output-format",
                    "mp4",
                ]);
            }
            "1080p_mp4" => {
                cmd.args([
                    "-f",
                    "bv*[height<=1080][ext=mp4]+ba[ext=m4a]/b[height<=1080][ext=mp4]/bv*[height<=1080]+ba/b",
                    "--merge-output-format",
                    "mp4",
                ]);
            }
            "m4a" => {
                cmd.args([
                    "-x",
                    "--audio-format",
                    "m4a",
                    "--embed-thumbnail",
                    "--add-metadata",
                ]);
            }
            _ => {
                // mp3 기본값
                cmd.args([
                    "-x",
                    "--audio-format",
                    "mp3",
                    "--audio-quality",
                    "0",
                    "--embed-thumbnail",
                    "--add-metadata",
                ]);
            }
        }

        cmd.arg(&job.url);

        let mut child = cmd.spawn()?;
        let job_guard = JobObjectGuard::new();
        if let (Some(ref guard), Some(pid)) = (&job_guard, child.id()) {
            guard.assign_pid(pid);
        }

        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();

        let tx_out = self.tx.clone();
        let job_id = job.id;
        let title = if job.title.is_empty() {
            job.url.clone()
        } else {
            job.title.clone()
        };

        let out_task = tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            let mut buf = Vec::new();
            let mut final_path = None;
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let line = decode_console_line(&buf);
                        let trimmed = line.trim();
                        if let Some(rest) = trimmed.strip_prefix("MDC_PROG|") {
                            let parts: Vec<&str> = rest.split('|').collect();
                            if parts.len() >= 3 {
                                let pct = parts[0]
                                    .trim()
                                    .trim_end_matches('%')
                                    .parse::<f32>()
                                    .unwrap_or(0.0);
                                let _ = tx_out.send(SseEvent::Progress {
                                    job_id,
                                    title: title.clone(),
                                    percent: pct,
                                    speed: parts[1].trim().to_string(),
                                    eta: parts[2].trim().to_string(),
                                });
                            }
                        } else if let Some(path_str) = trimmed.strip_prefix("MDC_FILE|") {
                            let p = path_str.trim();
                            if !p.is_empty() && p != "NA" {
                                final_path = Some(p.to_string());
                            }
                        } else if !trimmed.is_empty() && Path::new(trimmed).is_absolute() {
                            final_path = Some(trimmed.to_string());
                        }
                    }
                }
            }
            final_path
        });

        let tx_err = self.tx.clone();
        let err_task = tokio::spawn(async move {
            let mut reader = BufReader::new(stderr);
            let mut buf = Vec::new();
            let mut last_err = String::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let line = decode_console_line(&buf);
                        let t = line.trim();
                        if !t.is_empty() {
                            last_err = t.to_string();
                            let _ = tx_err.send(SseEvent::Log {
                                level: "warn".to_string(),
                                message: format!("[yt-dlp] {t}"),
                            });
                        }
                    }
                }
            }
            last_err
        });

        let status = tokio::select! {
            _ = cancel.cancelled() => {
                let _ = child.kill().await;
                let _ = std::fs::remove_dir_all(&job_temp_dir);
                anyhow::bail!("사용자에 의해 취소됨");
            }
            res = child.wait() => res?
        };

        let stdout_path = out_task.await.unwrap_or(None);
        let last_err = err_task.await.unwrap_or_default();

        let file_path_from_meta = std::fs::read_to_string(&meta_file)
            .ok()
            .and_then(|content| {
                content
                    .lines()
                    .rev()
                    .map(|l| l.trim().trim_start_matches('\u{feff}').to_string())
                    .find(|l| !l.is_empty() && l != "NA")
            });
        let _ = std::fs::remove_dir_all(&job_temp_dir);
        let final_path = file_path_from_meta
            .or(stdout_path)
            .map(|p| normalize_file_path_nfc(&p));

        if !status.success() {
            anyhow::bail!(
                "{}",
                if last_err.is_empty() {
                    format!("종료 코드 {:?}", status.code())
                } else {
                    last_err
                }
            );
        }

        final_path.ok_or_else(|| anyhow::anyhow!("저장된 파일 경로를 확인할 수 없습니다"))
    }
}

/// Windows 콘솔 출력(UTF-8 또는 한국어 CP949/EUC-KR)을 깨짐 없이 문자열로 디코딩
fn decode_console_line(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => {
            let (cow, _, _) = encoding_rs::EUC_KR.decode(bytes);
            cow.into_owned()
        }
    }
}

/// 저장된 파일의 파일명을 UTF-8 NFC(완성형)로 정규화하여 NAS/Syncthing 인코딩 충돌 방지
fn normalize_file_path_nfc(path_str: &str) -> String {
    let orig = Path::new(path_str);
    let Some(parent) = orig.parent() else {
        return path_str.to_string();
    };
    let Some(fname) = orig.file_name().and_then(|f| f.to_str()) else {
        return path_str.to_string();
    };
    let nfc_name: String = fname.nfc().collect();
    if nfc_name == fname {
        return path_str.to_string();
    }
    let target = parent.join(&nfc_name);
    if target.exists() {
        // 이미 NFC 동일 파일이 존재하면 기존 파일 교체
        let _ = std::fs::remove_file(&target);
    }
    if std::fs::rename(orig, &target).is_ok() {
        target.to_string_lossy().to_string()
    } else {
        path_str.to_string()
    }
}

pub fn expected_extension(format_preset: &str) -> &'static str {
    match format_preset {
        "mp3" => "mp3",
        "m4a" => "m4a",
        _ => "mp4",
    }
}

/// yt-dlp의 Windows 파일명 치환 규칙 및 NFC를 반영한 비교용 키 생성
pub fn normalize_title_key(s: &str) -> String {
    let nfc: String = s.trim().nfc().collect();
    nfc.chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            '⧸' | '＼' | '：' | '＊' | '？' | '＂' | '＜' | '＞' | '｜' => ' ',
            _ => c,
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub fn scan_existing_media_map(dir: &Path, format_preset: &str) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let target_ext = expected_extension(format_preset);
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.len() == 0 {
                continue;
            }
            let ext_ok = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case(target_ext))
                .unwrap_or(false);
            if !ext_ok {
                continue;
            }
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                let key = normalize_title_key(stem);
                if !key.is_empty() {
                    map.entry(key)
                        .or_insert_with(|| path.to_string_lossy().to_string());
                }
            }
        }
    }
    map
}

fn find_existing_media_file(dir: &Path, title: &str, format_preset: &str) -> Option<std::path::PathBuf> {
    let key = normalize_title_key(title);
    if key.is_empty() || title.starts_with("http://") || title.starts_with("https://") {
        return None;
    }
    let map = scan_existing_media_map(dir, format_preset);
    map.get(&key).map(std::path::PathBuf::from)
}
