use crate::config::AppPaths;
use crate::models::{BootstrapSnapshot, ModuleProgress, SseEvent};
use anyhow::{Context, Result};
use futures_util::StreamExt;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, RwLock};
use tokio::sync::{broadcast, Mutex};

const YTDLP_URL: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe";
const FFMPEG_ZIP_URL: &str =
    "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip";
const DENO_ZIP_URL: &str =
    "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-pc-windows-msvc.zip";

#[derive(Clone)]
pub struct BootstrapManager {
    paths: AppPaths,
    tx: broadcast::Sender<SseEvent>,
    state: Arc<RwLock<BootstrapSnapshot>>,
    lock: Arc<Mutex<()>>,
}

impl BootstrapManager {
    pub fn new(paths: AppPaths, tx: broadcast::Sender<SseEvent>) -> Self {
        let snap = build_idle_snapshot(&paths);
        Self {
            paths,
            tx,
            state: Arc::new(RwLock::new(snap)),
            lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn has_missing_modules(&self) -> bool {
        !self.paths.ytdlp_path().exists()
            || !self.paths.ffmpeg_path().exists()
            || !self.paths.ffprobe_path().exists()
            || !self.paths.deno_path().exists()
    }

    pub fn snapshot(&self) -> BootstrapSnapshot {
        self.state.read().unwrap().clone()
    }

    pub fn is_busy(&self) -> bool {
        self.state.read().unwrap().active
    }

    pub fn set_busy_for_update(&self, active: bool) {
        {
            let mut s = self.state.write().unwrap();
            s.active = active;
            s.reason = if active {
                "update".to_string()
            } else {
                "idle".to_string()
            };
            s.error = None;
            refresh_module_presence(&self.paths, &mut s.modules);
        }
        self.broadcast();
    }

    fn broadcast(&self) {
        let snap = self.snapshot();
        let _ = self.tx.send(SseEvent::BootstrapStatus(snap));
    }

    fn emit_log(&self, level: &str, msg: impl Into<String>) {
        let message = msg.into();
        tracing::info!("[bootstrap] {}", message);
        let _ = self.tx.send(SseEvent::Log {
            level: level.to_string(),
            message,
        });
    }

    fn update_module(&self, name: &str, state: &str, percent: f32, detail: &str) {
        {
            let mut snap = self.state.write().unwrap();
            if let Some(m) = snap.modules.iter_mut().find(|m| m.name == name) {
                m.state = state.to_string();
                m.percent = percent;
                m.detail = detail.to_string();
            }
        }
        self.broadcast();
    }

    pub async fn ensure_dependencies(&self, reason: &str) -> Result<()> {
        let _guard = self.lock.lock().await;

        if !self.has_missing_modules() {
            {
                let mut snap = self.state.write().unwrap();
                *snap = build_idle_snapshot(&self.paths);
            }
            self.broadcast();
            return Ok(());
        }

        {
            let mut snap = self.state.write().unwrap();
            snap.active = true;
            snap.reason = reason.to_string();
            snap.error = None;
            refresh_module_presence(&self.paths, &mut snap.modules);
        }
        self.broadcast();

        let result = self.run_install_sequence().await;

        {
            let mut snap = self.state.write().unwrap();
            snap.active = false;
            snap.reason = "idle".to_string();
            refresh_module_presence(&self.paths, &mut snap.modules);
            if let Err(ref e) = result {
                snap.error = Some(e.to_string());
            }
        }
        self.broadcast();
        result
    }

    async fn run_install_sequence(&self) -> Result<()> {
        let client = reqwest::Client::builder().user_agent("MDC/0.1").build()?;

        let ytdlp = self.paths.ytdlp_path();
        if !ytdlp.exists() {
            self.emit_log("info", "Downloading yt-dlp.exe...");
            self.update_module("ytdlp", "downloading", 0.0, "Downloading...");
            self.download_with_progress(&client, YTDLP_URL, &ytdlp, "ytdlp")
                .await?;
            self.update_module("ytdlp", "installed", 100.0, "Installed");
            self.emit_log("info", "yt-dlp.exe installed.");
        }

        let ffmpeg = self.paths.ffmpeg_path();
        let ffprobe = self.paths.ffprobe_path();
        if !ffmpeg.exists() || !ffprobe.exists() {
            self.emit_log("info", "Downloading ffmpeg / ffprobe...");
            self.update_module("ffmpeg", "downloading", 0.0, "Downloading...");
            let temp_zip = self.paths.bin_dir.join("ffmpeg_temp.zip");
            self.download_with_progress(&client, FFMPEG_ZIP_URL, &temp_zip, "ffmpeg")
                .await?;

            self.update_module("ffmpeg", "extracting", 95.0, "Extracting...");
            let bin_dir = self.paths.bin_dir.clone();
            let temp_zip_clone = temp_zip.clone();
            tokio::task::spawn_blocking(move || extract_ffmpeg_binaries(&temp_zip_clone, &bin_dir))
                .await??;

            let _ = std::fs::remove_file(&temp_zip);
            self.update_module("ffmpeg", "installed", 100.0, "Installed");
            self.emit_log("info", "ffmpeg.exe / ffprobe.exe installed.");
        }

        let deno = self.paths.deno_path();
        if !deno.exists() {
            self.emit_log("info", "Downloading deno.exe (JS runtime)...");
            self.update_module("deno", "downloading", 0.0, "Downloading...");
            let temp_zip = self.paths.bin_dir.join("deno_temp.zip");
            self.download_with_progress(&client, DENO_ZIP_URL, &temp_zip, "deno")
                .await?;

            self.update_module("deno", "extracting", 95.0, "Extracting...");
            let bin_dir = self.paths.bin_dir.clone();
            let temp_zip_clone = temp_zip.clone();
            tokio::task::spawn_blocking(move || extract_deno_binary(&temp_zip_clone, &bin_dir))
                .await??;

            let _ = std::fs::remove_file(&temp_zip);
            self.update_module("deno", "installed", 100.0, "Installed");
            self.emit_log("info", "deno.exe installed.");
        }

        Ok(())
    }

    async fn download_with_progress(
        &self,
        client: &reqwest::Client,
        url: &str,
        dest: &Path,
        module_name: &str,
    ) -> Result<()> {
        let resp = client
            .get(url)
            .send()
            .await?
            .error_for_status()
            .with_context(|| format!("Download failed: {url}"))?;

        let total = resp.content_length().unwrap_or(0);
        let tmp_path = dest.with_extension("part");
        let mut file = std::fs::File::create(&tmp_path)?;
        let mut stream = resp.bytes_stream();
        let mut downloaded: u64 = 0;
        let mut last_pct: i32 = -1;

        while let Some(chunk) = stream.next().await {
            let data = chunk?;
            file.write_all(&data)?;
            downloaded += data.len() as u64;
            if total > 0 {
                let pct = ((downloaded as f64 / total as f64) * 90.0) as i32;
                if pct != last_pct {
                    last_pct = pct;
                    let mb_done = downloaded as f64 / (1024.0 * 1024.0);
                    let mb_total = total as f64 / (1024.0 * 1024.0);
                    self.update_module(
                        module_name,
                        "downloading",
                        pct as f32,
                        &format!("{mb_done:.1} / {mb_total:.1} MB"),
                    );
                }
            }
        }
        file.flush()?;
        drop(file);

        if dest.exists() {
            let _ = std::fs::remove_file(dest);
        }
        std::fs::rename(&tmp_path, dest)?;
        Ok(())
    }

    pub async fn delete_module(&self, name: &str) -> Result<()> {
        let _guard = self.lock.lock().await;
        match name {
            "ytdlp" => {
                let p = self.paths.ytdlp_path();
                if p.exists() {
                    std::fs::remove_file(p)?;
                }
            }
            "ffmpeg" => {
                let p1 = self.paths.ffmpeg_path();
                let p2 = self.paths.ffprobe_path();
                if p1.exists() {
                    std::fs::remove_file(p1)?;
                }
                if p2.exists() {
                    std::fs::remove_file(p2)?;
                }
            }
            "deno" => {
                let p = self.paths.deno_path();
                if p.exists() {
                    std::fs::remove_file(p)?;
                }
            }
            "all" => {
                for p in [
                    self.paths.ytdlp_path(),
                    self.paths.ffmpeg_path(),
                    self.paths.ffprobe_path(),
                    self.paths.deno_path(),
                ] {
                    if p.exists() {
                        let _ = std::fs::remove_file(p);
                    }
                }
            }
            _ => anyhow::bail!("Unknown module: {name}"),
        }

        {
            let mut snap = self.state.write().unwrap();
            refresh_module_presence(&self.paths, &mut snap.modules);
        }
        self.broadcast();
        Ok(())
    }
}

fn build_idle_snapshot(paths: &AppPaths) -> BootstrapSnapshot {
    let mut modules = vec![
        ModuleProgress {
            name: "ytdlp".to_string(),
            state: "missing".to_string(),
            percent: 0.0,
            detail: String::new(),
        },
        ModuleProgress {
            name: "ffmpeg".to_string(),
            state: "missing".to_string(),
            percent: 0.0,
            detail: String::new(),
        },
        ModuleProgress {
            name: "deno".to_string(),
            state: "missing".to_string(),
            percent: 0.0,
            detail: String::new(),
        },
    ];
    refresh_module_presence(paths, &mut modules);
    BootstrapSnapshot {
        active: false,
        reason: "idle".to_string(),
        modules,
        error: None,
    }
}

fn refresh_module_presence(paths: &AppPaths, modules: &mut [ModuleProgress]) {
    for m in modules.iter_mut() {
        let installed = match m.name.as_str() {
            "ytdlp" => paths.ytdlp_path().exists(),
            "ffmpeg" => paths.ffmpeg_path().exists() && paths.ffprobe_path().exists(),
            "deno" => paths.deno_path().exists(),
            _ => false,
        };
        if installed {
            m.state = "installed".to_string();
            m.percent = 100.0;
            m.detail = "Installed".to_string();
        } else if m.state != "downloading" && m.state != "extracting" {
            m.state = "missing".to_string();
            m.percent = 0.0;
            m.detail = "Not installed".to_string();
        }
    }
}

fn extract_ffmpeg_binaries(zip_path: &Path, bin_dir: &Path) -> Result<()> {
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().replace('\\', "/");
        if name.ends_with("/bin/ffmpeg.exe") || name.ends_with("/bin/ffprobe.exe") {
            let file_name = Path::new(&name).file_name().context("Invalid entry name")?;
            let out_path = bin_dir.join(file_name);
            let mut out = std::fs::File::create(&out_path)?;
            std::io::copy(&mut entry, &mut out)?;
        }
    }
    Ok(())
}

fn extract_deno_binary(zip_path: &Path, bin_dir: &Path) -> Result<()> {
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().replace('\\', "/");
        if name == "deno.exe" || name.ends_with("/deno.exe") {
            let out_path = bin_dir.join("deno.exe");
            let mut out = std::fs::File::create(&out_path)?;
            std::io::copy(&mut entry, &mut out)?;
            break;
        }
    }
    Ok(())
}
