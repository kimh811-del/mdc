use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub default_save_dir: String,
    pub max_concurrency: usize,
    pub port: u16,
    pub allow_lan: bool,
    pub missed_grace_count: i64,
    pub ytdlp_update_hours: i64,
    pub cookies_path: String,
    pub language: String,          // auto | ko | en
    pub resolved_language: String, // ko | en
    pub autostart: bool,
    pub paused: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateSettingsReq {
    pub default_save_dir: String,
    pub max_concurrency: usize,
    pub port: u16,
    pub allow_lan: bool,
    pub missed_grace_count: i64,
    pub ytdlp_update_hours: i64,
    pub cookies_path: String,
    pub language: String,
    pub autostart: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Playlist {
    pub id: i64,
    pub url: String,
    pub alias: String,
    pub save_dir: String,
    pub interval_minutes: i64,
    pub enabled: bool,
    pub format_preset: String,
    pub mirror_delete_mode: String, // none | trash | permanent
    pub delete_unavailable: bool,
    pub sponsorblock: bool,
    pub keep_limit: i64,
    pub last_sync_at: Option<String>,
    pub next_sync_at: Option<String>,
    pub last_error: Option<String>,
    pub downloaded_count: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpsertPlaylistReq {
    pub url: String,
    pub alias: String,
    pub save_dir: String,
    #[serde(default)]
    pub use_subfolder: bool,
    pub interval_minutes: i64,
    pub enabled: bool,
    pub format_preset: String,
    pub mirror_delete_mode: String,
    pub delete_unavailable: bool,
    pub sponsorblock: bool,
    pub keep_limit: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoRecord {
    pub id: i64,
    pub playlist_id: i64,
    pub video_id: String,
    pub title: String,
    pub local_path: Option<String>,
    pub playlist_index: i64,
    pub status: String,
    pub missed_count: i64,
    pub downloaded_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobRecord {
    pub id: i64,
    pub job_type: String,
    pub playlist_id: Option<i64>,
    pub video_id: Option<String>,
    pub url: String,
    pub title: String,
    pub format_preset: String,
    pub save_dir: String,
    pub local_path: Option<String>,
    pub status: String,
    pub error_message: Option<String>,
    pub created_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct QuickDownloadReq {
    pub url: String,
    pub format_preset: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct EngineStatus {
    pub app_version: String,
    pub ytdlp_available: bool,
    pub ytdlp_version: Option<String>,
    pub ffmpeg_available: bool,
    pub deno_available: bool,
    pub is_busy: bool,
    pub busy_reason: Option<String>,
    pub data_dir: String,
    pub is_installed_mode: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleProgress {
    pub name: String,
    pub state: String, // pending | downloading | extracting | installed | missing | error
    pub percent: f32,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootstrapSnapshot {
    pub active: bool,
    pub reason: String, // initial | install | update | idle
    pub modules: Vec<ModuleProgress>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppUpdateInfo {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub release_notes: Option<String>,
    pub release_url: Option<String>,
    pub download_url: Option<String>,
    pub is_installer_asset: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UninstallReq {
    pub remove_modules: bool,
    pub remove_downloads: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type")]
pub enum SseEvent {
    #[serde(rename = "progress")]
    Progress {
        job_id: i64,
        title: String,
        percent: f32,
        speed: String,
        eta: String,
    },
    #[serde(rename = "job_update")]
    JobUpdate { job_id: i64, status: String },
    #[serde(rename = "playlist_update")]
    PlaylistUpdate { playlist_id: i64 },
    #[serde(rename = "pause_state")]
    PauseState { paused: bool },
    #[serde(rename = "bootstrap_status")]
    BootstrapStatus(BootstrapSnapshot),
    #[serde(rename = "app_update")]
    AppUpdate(AppUpdateInfo),
    #[serde(rename = "log")]
    Log { level: String, message: String },
}
