use crate::config::{pick_folder_dialog, set_autostart};
use crate::models::{
    QuickDownloadReq, SseEvent, UninstallReq, UpdateSettingsReq, UpsertPlaylistReq,
};
use crate::updater::{
    apply_app_update, check_app_update, get_engine_status, schedule_app_uninstall, update_ytdlp,
    GITHUB_REPO,
};
use crate::web::AppState;
use axum::extract::{Multipart, Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};

type ApiResult<T> = Result<Json<T>, (StatusCode, String)>;

fn err_500(e: impl std::fmt::Display) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

fn ensure_modules_or_notice(state: &AppState) -> Option<&'static str> {
    if state.bootstrap.is_busy() {
        return Some("busy");
    }
    if state.bootstrap.has_missing_modules() {
        let boot = state.bootstrap.clone();
        let dl = state.downloader.clone();
        tokio::spawn(async move {
            let _ = boot.ensure_dependencies("install").await;
            dl.wake();
        });
        return Some("installing");
    }
    None
}

pub async fn quick_download(
    State(state): State<AppState>,
    Json(req): Json<QuickDownloadReq>,
) -> ApiResult<Value> {
    let notice = ensure_modules_or_notice(&state);
    let settings = state.db.get_settings().map_err(err_500)?;
    let job_id = state
        .db
        .enqueue_job(
            "single",
            None,
            None,
            req.url.trim(),
            req.url.trim(),
            &req.format_preset,
            &settings.default_save_dir,
        )
        .map_err(err_500)?;

    let _ = state.tx.send(SseEvent::JobUpdate {
        job_id,
        status: "queued".to_string(),
    });
    state.downloader.wake();
    Ok(Json(json!({ "job_id": job_id, "notice": notice })))
}

pub async fn list_playlists(State(state): State<AppState>) -> ApiResult<Value> {
    let list = state.db.list_playlists().map_err(err_500)?;
    Ok(Json(json!(list)))
}

pub async fn create_playlist(
    State(state): State<AppState>,
    Json(mut req): Json<UpsertPlaylistReq>,
) -> ApiResult<Value> {
    let notice = ensure_modules_or_notice(&state);
    if req.alias.trim().is_empty() {
        req.alias = state
            .scheduler
            .fetch_playlist_title(&req.url)
            .await
            .unwrap_or_else(|| "My Playlist".to_string());
    }
    let settings = state.db.get_settings().map_err(err_500)?;
    let id = state
        .db
        .create_playlist(&req, &settings.default_save_dir)
        .map_err(err_500)?;
    if req.enabled && notice.is_none() {
        state.scheduler.trigger_one(id);
    }
    Ok(Json(json!({ "id": id, "alias": req.alias, "notice": notice })))
}

pub async fn update_playlist(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(mut req): Json<UpsertPlaylistReq>,
) -> ApiResult<Value> {
    if req.alias.trim().is_empty() {
        req.alias = state
            .scheduler
            .fetch_playlist_title(&req.url)
            .await
            .unwrap_or_else(|| "내 재생목록".to_string());
    }
    let settings = state.db.get_settings().map_err(err_500)?;
    state
        .db
        .update_playlist(id, &req, &settings.default_save_dir)
        .map_err(err_500)?;
    Ok(Json(json!({ "ok": true, "alias": req.alias })))
}

pub async fn delete_playlist(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Value> {
    state.db.delete_playlist(id).map_err(err_500)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn sync_playlist(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Value> {
    let notice = ensure_modules_or_notice(&state);
    if notice.is_none() {
        state.scheduler.trigger_one(id);
    }
    Ok(Json(json!({ "ok": true, "notice": notice })))
}

pub async fn sync_all(State(state): State<AppState>) -> ApiResult<Value> {
    let notice = ensure_modules_or_notice(&state);
    if notice.is_none() {
        state.scheduler.trigger_all();
    }
    Ok(Json(json!({ "ok": true, "notice": notice })))
}

pub async fn list_jobs(State(state): State<AppState>) -> ApiResult<Value> {
    let jobs = state.db.list_jobs(150).map_err(err_500)?;
    Ok(Json(json!(jobs)))
}

pub async fn job_counts(State(state): State<AppState>) -> ApiResult<Value> {
    let (downloading, queued, completed, failed) = state.db.get_job_counts().map_err(err_500)?;
    Ok(Json(json!({
        "downloading": downloading,
        "queued": queued,
        "completed": completed,
        "failed": failed
    })))
}

pub async fn cancel_job(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Value> {
    state.downloader.cancel_job(id).map_err(err_500)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete_job(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Value> {
    state.db.delete_job(id).map_err(err_500)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn clear_completed_jobs(State(state): State<AppState>) -> ApiResult<Value> {
    let removed = state.db.clear_completed_jobs().map_err(err_500)?;
    Ok(Json(json!({ "removed": removed })))
}

pub async fn retry_job(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Value> {
    let retried = state.db.retry_job(id).map_err(err_500)?;
    if retried {
        let _ = state.tx.send(SseEvent::JobUpdate {
            job_id: id,
            status: "queued".to_string(),
        });
        state.downloader.wake();
    }
    Ok(Json(json!({ "retried": retried })))
}

pub async fn retry_failed_jobs(State(state): State<AppState>) -> ApiResult<Value> {
    let count = state.db.retry_all_failed_jobs().map_err(err_500)?;
    if count > 0 {
        state.downloader.wake();
    }
    Ok(Json(json!({ "retried": count })))
}

pub async fn pause_jobs(State(state): State<AppState>) -> ApiResult<Value> {
    state.db.set_paused(true).map_err(err_500)?;
    let _ = state.tx.send(SseEvent::PauseState { paused: true });
    Ok(Json(json!({ "paused": true })))
}

pub async fn resume_jobs(State(state): State<AppState>) -> ApiResult<Value> {
    state.db.set_paused(false).map_err(err_500)?;
    state.downloader.wake();
    let _ = state.tx.send(SseEvent::PauseState { paused: false });
    Ok(Json(json!({ "paused": false })))
}

pub async fn get_settings(State(state): State<AppState>) -> ApiResult<Value> {
    let s = state.db.get_settings().map_err(err_500)?;
    Ok(Json(json!(s)))
}

pub async fn update_settings(
    State(state): State<AppState>,
    Json(req): Json<UpdateSettingsReq>,
) -> ApiResult<Value> {
    let old_default_dir = state
        .db
        .get_settings()
        .map(|s| s.default_save_dir)
        .unwrap_or_default();
    let new_default_dir = req.default_save_dir.trim();

    state
        .db
        .set_setting("default_save_dir", new_default_dir)
        .map_err(err_500)?;
    if !old_default_dir.is_empty() && !old_default_dir.eq_ignore_ascii_case(new_default_dir) {
        let _ = state
            .db
            .migrate_default_save_dir(&old_default_dir, new_default_dir);
    }
    state
        .db
        .set_setting("max_concurrency", &req.max_concurrency.clamp(1, 8).to_string())
        .map_err(err_500)?;
    state
        .db
        .set_setting("port", &req.port.to_string())
        .map_err(err_500)?;
    state
        .db
        .set_setting("allow_lan", if req.allow_lan { "true" } else { "false" })
        .map_err(err_500)?;
    state
        .db
        .set_setting("missed_grace_count", &req.missed_grace_count.max(1).to_string())
        .map_err(err_500)?;
    state
        .db
        .set_setting("ytdlp_update_hours", &req.ytdlp_update_hours.max(0).to_string())
        .map_err(err_500)?;
    state
        .db
        .set_setting("cookies_path", req.cookies_path.trim())
        .map_err(err_500)?;
    state
        .db
        .set_setting("language", req.language.trim())
        .map_err(err_500)?;

    set_autostart(req.autostart).map_err(err_500)?;
    state.downloader.wake();
    Ok(Json(json!({ "ok": true })))
}

pub async fn upload_cookies(
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> ApiResult<Value> {
    while let Some(field) = multipart.next_field().await.map_err(err_500)? {
        if field.name() == Some("file") {
            let data = field.bytes().await.map_err(err_500)?;
            let dest = &state.paths.cookies_default_path;
            std::fs::write(dest, &data).map_err(err_500)?;
            let dest_str = dest.to_string_lossy().to_string();
            state
                .db
                .set_setting("cookies_path", &dest_str)
                .map_err(err_500)?;
            return Ok(Json(json!({ "cookies_path": dest_str })));
        }
    }
    Err((StatusCode::BAD_REQUEST, "파일 필드가 없습니다".to_string()))
}

pub async fn engine_status(State(state): State<AppState>) -> ApiResult<Value> {
    let status = get_engine_status(&state.paths, &state.bootstrap).await;
    Ok(Json(json!(status)))
}

pub async fn engine_update(State(state): State<AppState>) -> ApiResult<Value> {
    let msg = update_ytdlp(&state.paths, &state.bootstrap, &state.tx)
        .await
        .map_err(err_500)?;
    state.downloader.wake();
    Ok(Json(json!({ "message": msg })))
}

pub async fn engine_install(State(state): State<AppState>) -> ApiResult<Value> {
    let boot = state.bootstrap.clone();
    let dl = state.downloader.clone();
    tokio::spawn(async move {
        let _ = boot.ensure_dependencies("install").await;
        dl.wake();
    });
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete_module(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> ApiResult<Value> {
    state.bootstrap.delete_module(&name).await.map_err(err_500)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn bootstrap_status(State(state): State<AppState>) -> ApiResult<Value> {
    Ok(Json(json!(state.bootstrap.snapshot())))
}

pub async fn app_update_check() -> ApiResult<Value> {
    let info = check_app_update(GITHUB_REPO)
        .await
        .map_err(err_500)?;
    Ok(Json(json!(info)))
}

pub async fn app_update_apply(State(state): State<AppState>) -> ApiResult<Value> {
    let info = check_app_update(GITHUB_REPO)
        .await
        .map_err(err_500)?;
    if !info.update_available {
        return Ok(Json(json!({ "updated": false })));
    }
    apply_app_update(&info).await.map_err(err_500)?;
    let shutdown = state.shutdown.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        shutdown.cancel();
    });
    Ok(Json(json!({ "updated": true })))
}

pub async fn app_uninstall(
    State(state): State<AppState>,
    Json(req): Json<UninstallReq>,
) -> ApiResult<Value> {
    let settings = state.db.get_settings().map_err(err_500)?;
    schedule_app_uninstall(&state.paths, &settings.default_save_dir, &req).map_err(err_500)?;
    let shutdown = state.shutdown.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        shutdown.cancel();
    });
    Ok(Json(json!({ "ok": true })))
}

#[derive(serde::Deserialize)]
pub struct PickFolderReq {
    pub initial_dir: Option<String>,
}

pub async fn pick_folder(Json(req): Json<PickFolderReq>) -> ApiResult<Value> {
    let selected = tokio::task::spawn_blocking(move || pick_folder_dialog(req.initial_dir))
        .await
        .map_err(err_500)?;
    Ok(Json(json!({ "path": selected })))
}
