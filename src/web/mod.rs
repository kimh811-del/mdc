pub mod api;
pub mod sse;

use crate::bootstrap::BootstrapManager;
use crate::config::AppPaths;
use crate::db::Db;
use crate::downloader::DownloadManager;
use crate::models::SseEvent;
use crate::scheduler::SyncScheduler;
use axum::http::{header, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::Router;
use rust_embed::RustEmbed;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

#[derive(RustEmbed)]
#[folder = "web_assets/"]
struct WebAssets;

#[derive(Clone)]
pub struct AppState {
    pub paths: AppPaths,
    pub db: Db,
    pub bootstrap: BootstrapManager,
    pub downloader: DownloadManager,
    pub scheduler: SyncScheduler,
    pub tx: broadcast::Sender<SseEvent>,
    pub shutdown: CancellationToken,
}

pub async fn run_server(
    state: AppState,
    host: &str,
    port: u16,
    open_browser_on_bind: bool,
    shutdown: CancellationToken,
) {
    let app = Router::new()
        .route("/api/download", post(api::quick_download))
        .route("/api/playlists", get(api::list_playlists).post(api::create_playlist))
        .route(
            "/api/playlists/{id}",
            put(api::update_playlist).delete(api::delete_playlist),
        )
        .route("/api/playlists/{id}/sync", post(api::sync_playlist))
        .route("/api/playlists/sync-all", post(api::sync_all))
        .route("/api/jobs", get(api::list_jobs))
        .route("/api/jobs/counts", get(api::job_counts))
        .route("/api/jobs/completed", axum::routing::delete(api::clear_completed_jobs))
        .route("/api/jobs/retry-failed", post(api::retry_failed_jobs))
        .route("/api/jobs/{id}", axum::routing::delete(api::delete_job))
        .route("/api/jobs/{id}/cancel", post(api::cancel_job))
        .route("/api/jobs/{id}/retry", post(api::retry_job))
        .route("/api/jobs/pause", post(api::pause_jobs))
        .route("/api/jobs/resume", post(api::resume_jobs))
        .route("/api/settings", get(api::get_settings).put(api::update_settings))
        .route("/api/settings/cookies", post(api::upload_cookies))
        .route("/api/engine/status", get(api::engine_status))
        .route("/api/engine/update", post(api::engine_update))
        .route("/api/engine/install", post(api::engine_install))
        .route("/api/engine/modules/{name}", axum::routing::delete(api::delete_module))
        .route("/api/bootstrap/status", get(api::bootstrap_status))
        .route("/api/app/update-check", get(api::app_update_check))
        .route("/api/app/update", post(api::app_update_apply))
        .route("/api/app/uninstall", post(api::app_uninstall))
        .route("/api/system/pick-folder", post(api::pick_folder))
        .route("/api/events", get(sse::sse_handler))
        .route("/", get(index_handler))
        .route("/assets/{*file}", get(static_handler))
        .with_state(state);

    let addr = format!("{host}:{port}");
    match tokio::net::TcpListener::bind(&addr).await {
        Ok(listener) => {
            tracing::info!("웹 대시보드 서버 시작: http://{}", addr);
            if open_browser_on_bind {
                let url = format!("http://127.0.0.1:{port}");
                let _ = open::that(url);
            }
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    shutdown.cancelled().await;
                })
                .await;
        }
        Err(e) => {
            tracing::error!("웹 서버 바인딩 실패 ({}): {}", addr, e);
        }
    }
}

async fn index_handler() -> impl IntoResponse {
    serve_asset("index.html")
}

async fn static_handler(Uri { .. }: Uri, axum::extract::Path(file): axum::extract::Path<String>) -> impl IntoResponse {
    serve_asset(&file)
}

fn serve_asset(path: &str) -> Response {
    match WebAssets::get(path) {
        Some(content) => {
            let mime = mime_guess::from_path(path).first_or_octet_stream();
            ([(header::CONTENT_TYPE, mime.as_ref())], content.data).into_response()
        }
        None => (StatusCode::NOT_FOUND, "Not Found").into_response(),
    }
}
