use crate::config::{is_autostart_enabled, AppPaths};
use crate::i18n::{lang_code, resolve_lang};
use crate::models::{AppSettings, JobRecord, Playlist, UpsertPlaylistReq, VideoRecord};
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

impl Db {
    pub fn open(path: &Path, paths: &AppPaths) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS settings (
                key   TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS playlists (
                id                 INTEGER PRIMARY KEY AUTOINCREMENT,
                url                TEXT NOT NULL UNIQUE,
                alias              TEXT NOT NULL,
                save_dir           TEXT NOT NULL,
                interval_minutes   INTEGER NOT NULL DEFAULT 60,
                enabled            INTEGER NOT NULL DEFAULT 1,
                format_preset      TEXT NOT NULL DEFAULT 'mp3',
                mirror_delete_mode TEXT NOT NULL DEFAULT 'trash',
                delete_unavailable INTEGER NOT NULL DEFAULT 1,
                sponsorblock       INTEGER NOT NULL DEFAULT 0,
                keep_limit         INTEGER NOT NULL DEFAULT 0,
                last_sync_at       TEXT,
                next_sync_at       TEXT,
                last_error         TEXT,
                created_at         TEXT NOT NULL DEFAULT (datetime('now'))
            );

            CREATE TABLE IF NOT EXISTS videos (
                id             INTEGER PRIMARY KEY AUTOINCREMENT,
                playlist_id    INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
                video_id       TEXT NOT NULL,
                title          TEXT NOT NULL DEFAULT '',
                local_path     TEXT,
                playlist_index INTEGER NOT NULL DEFAULT 0,
                status         TEXT NOT NULL DEFAULT 'queued',
                missed_count   INTEGER NOT NULL DEFAULT 0,
                error_message  TEXT,
                downloaded_at  TEXT,
                updated_at     TEXT NOT NULL DEFAULT (datetime('now')),
                UNIQUE(playlist_id, video_id)
            );

            CREATE TABLE IF NOT EXISTS jobs (
                id            INTEGER PRIMARY KEY AUTOINCREMENT,
                job_type      TEXT NOT NULL,
                playlist_id   INTEGER REFERENCES playlists(id) ON DELETE SET NULL,
                video_id      TEXT,
                url           TEXT NOT NULL,
                title         TEXT NOT NULL DEFAULT '',
                format_preset TEXT NOT NULL,
                save_dir      TEXT NOT NULL,
                local_path    TEXT,
                status        TEXT NOT NULL DEFAULT 'queued',
                error_message TEXT,
                created_at    TEXT NOT NULL DEFAULT (datetime('now')),
                finished_at   TEXT
            );
            ",
        )?;

        // 이전 비정상 종료로 남아 있던 downloading 상태를 queued로 복구
        conn.execute(
            "UPDATE jobs SET status = 'queued' WHERE status = 'downloading'",
            [],
        )?;

        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.seed_default_settings(paths)?;
        Ok(db)
    }

    fn seed_default_settings(&self, paths: &AppPaths) -> Result<()> {
        let defaults = [
            (
                "default_save_dir",
                paths.default_downloads_dir.to_string_lossy().to_string(),
            ),
            ("max_concurrency", "2".to_string()),
            ("port", "8765".to_string()),
            ("allow_lan", "false".to_string()),
            ("missed_grace_count", "2".to_string()),
            ("ytdlp_update_hours", "24".to_string()),
            ("cookies_path", "".to_string()),
            ("language", "auto".to_string()),
            ("paused", "false".to_string()),
        ];

        let conn = self.conn.lock().unwrap();
        for (k, v) in defaults {
            conn.execute(
                "INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)",
                params![k, v],
            )?;
        }
        Ok(())
    }

    fn get_setting(&self, conn: &Connection, key: &str, default: &str) -> String {
        conn.query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![key],
            |r| r.get::<_, String>(0),
        )
        .unwrap_or_else(|_| default.to_string())
    }

    pub fn get_settings(&self) -> Result<AppSettings> {
        let conn = self.conn.lock().unwrap();
        Ok(AppSettings {
            default_save_dir: self.get_setting(&conn, "default_save_dir", ""),
            max_concurrency: self
                .get_setting(&conn, "max_concurrency", "2")
                .parse()
                .unwrap_or(2)
                .clamp(1, 8),
            port: self
                .get_setting(&conn, "port", "8765")
                .parse()
                .unwrap_or(8765),
            allow_lan: self.get_setting(&conn, "allow_lan", "false") == "true",
            missed_grace_count: self
                .get_setting(&conn, "missed_grace_count", "2")
                .parse()
                .unwrap_or(2)
                .max(1),
            ytdlp_update_hours: self
                .get_setting(&conn, "ytdlp_update_hours", "24")
                .parse()
                .unwrap_or(24)
                .max(0),
            cookies_path: self.get_setting(&conn, "cookies_path", ""),
            language: {
                let raw = self.get_setting(&conn, "language", "auto");
                raw
            },
            resolved_language: {
                let raw = self.get_setting(&conn, "language", "auto");
                lang_code(resolve_lang(&raw)).to_string()
            },
            autostart: is_autostart_enabled(),
            paused: self.get_setting(&conn, "paused", "false") == "true",
        })
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn set_paused(&self, paused: bool) -> Result<()> {
        self.set_setting("paused", if paused { "true" } else { "false" })
    }

    pub fn list_playlists(&self) -> Result<Vec<Playlist>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT p.id, p.url, p.alias, p.save_dir, p.interval_minutes, p.enabled,
                    p.format_preset, p.mirror_delete_mode, p.delete_unavailable,
                    p.sponsorblock, p.keep_limit, p.last_sync_at, p.next_sync_at, p.last_error,
                    (SELECT COUNT(*) FROM videos v WHERE v.playlist_id = p.id AND v.status = 'completed')
             FROM playlists p
             ORDER BY p.id DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Playlist {
                id: r.get(0)?,
                url: r.get(1)?,
                alias: r.get(2)?,
                save_dir: r.get(3)?,
                interval_minutes: r.get(4)?,
                enabled: r.get::<_, i64>(5)? != 0,
                format_preset: r.get(6)?,
                mirror_delete_mode: r.get(7)?,
                delete_unavailable: r.get::<_, i64>(8)? != 0,
                sponsorblock: r.get::<_, i64>(9)? != 0,
                keep_limit: r.get(10)?,
                last_sync_at: r.get(11)?,
                next_sync_at: r.get(12)?,
                last_error: r.get(13)?,
                downloaded_count: r.get(14)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn get_playlist(&self, id: i64) -> Result<Option<Playlist>> {
        let list = self.list_playlists()?;
        Ok(list.into_iter().find(|p| p.id == id))
    }

    pub fn create_playlist(&self, req: &UpsertPlaylistReq, default_dir: &str) -> Result<i64> {
        let save_dir = resolve_playlist_save_dir(req, default_dir);

        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO playlists (
                url, alias, save_dir, interval_minutes, enabled, format_preset,
                mirror_delete_mode, delete_unavailable, sponsorblock, keep_limit,
                next_sync_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, datetime('now'))",
            params![
                req.url.trim(),
                req.alias.trim(),
                save_dir,
                req.interval_minutes.max(5),
                if req.enabled { 1 } else { 0 },
                req.format_preset,
                req.mirror_delete_mode,
                if req.delete_unavailable { 1 } else { 0 },
                if req.sponsorblock { 1 } else { 0 },
                req.keep_limit.max(0),
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn update_playlist(&self, id: i64, req: &UpsertPlaylistReq, default_dir: &str) -> Result<()> {
        let save_dir = resolve_playlist_save_dir(req, default_dir);

        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE playlists SET
                url = ?1, alias = ?2, save_dir = ?3, interval_minutes = ?4,
                enabled = ?5, format_preset = ?6, mirror_delete_mode = ?7,
                delete_unavailable = ?8, sponsorblock = ?9, keep_limit = ?10
             WHERE id = ?11",
            params![
                req.url.trim(),
                req.alias.trim(),
                save_dir,
                req.interval_minutes.max(5),
                if req.enabled { 1 } else { 0 },
                req.format_preset,
                req.mirror_delete_mode,
                if req.delete_unavailable { 1 } else { 0 },
                if req.sponsorblock { 1 } else { 0 },
                req.keep_limit.max(0),
                id
            ],
        )?;
        // 아직 대기 중인 작업의 저장 경로도 함께 갱신
        conn.execute(
            "UPDATE jobs SET save_dir = ?1 WHERE playlist_id = ?2 AND status = 'queued'",
            params![save_dir, id],
        )?;
        Ok(())
    }

    /// 기본 저장 폴더 변경 시, 기존 기본 폴더 하위를 사용하던 재생목록과 대기 중인 작업 경로를 일괄 변경
    pub fn migrate_default_save_dir(&self, old_dir: &str, new_dir: &str) -> Result<()> {
        let old_clean = old_dir.trim().trim_end_matches(['\\', '/']);
        let new_clean = new_dir.trim().trim_end_matches(['\\', '/']);
        if old_clean.is_empty() || new_clean.is_empty() || old_clean.eq_ignore_ascii_case(new_clean)
        {
            return Ok(());
        }

        let conn = self.conn.lock().unwrap();

        // 1. playlists.save_dir 업데이트
        let playlists: Vec<(i64, String)> = {
            let mut stmt = conn.prepare("SELECT id, save_dir FROM playlists")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for (id, dir) in playlists {
            if let Some(updated) = replace_path_prefix(&dir, old_clean, new_clean) {
                conn.execute(
                    "UPDATE playlists SET save_dir = ?1 WHERE id = ?2",
                    params![updated, id],
                )?;
            }
        }

        // 2. 아직 대기 중인 jobs.save_dir 업데이트
        let jobs: Vec<(i64, String)> = {
            let mut stmt =
                conn.prepare("SELECT id, save_dir FROM jobs WHERE status = 'queued'")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for (id, dir) in jobs {
            if let Some(updated) = replace_path_prefix(&dir, old_clean, new_clean) {
                conn.execute(
                    "UPDATE jobs SET save_dir = ?1 WHERE id = ?2",
                    params![updated, id],
                )?;
            }
        }

        Ok(())
    }

    pub fn delete_playlist(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM playlists WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn update_playlist_sync_times(
        &self,
        id: i64,
        interval_minutes: i64,
        last_error: Option<&str>,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let next_expr = format!("+{interval_minutes} minutes");
        conn.execute(
            "UPDATE playlists SET
                last_sync_at = datetime('now'),
                next_sync_at = datetime('now', ?1),
                last_error = ?2
             WHERE id = ?3",
            params![next_expr, last_error, id],
        )?;
        Ok(())
    }

    pub fn list_due_playlists(&self) -> Result<Vec<Playlist>> {
        let all = self.list_playlists()?;
        let conn = self.conn.lock().unwrap();
        let mut due_ids = Vec::new();
        let mut stmt = conn.prepare(
            "SELECT id FROM playlists
             WHERE enabled = 1 AND (next_sync_at IS NULL OR next_sync_at <= datetime('now'))",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
        for r in rows {
            due_ids.push(r?);
        }
        Ok(all
            .into_iter()
            .filter(|p| due_ids.contains(&p.id))
            .collect())
    }

    pub fn get_playlist_videos(&self, playlist_id: i64) -> Result<Vec<VideoRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, playlist_id, video_id, title, local_path, playlist_index,
                    status, missed_count, downloaded_at
             FROM videos
             WHERE playlist_id = ?1",
        )?;
        let rows = stmt.query_map(params![playlist_id], |r| {
            Ok(VideoRecord {
                id: r.get(0)?,
                playlist_id: r.get(1)?,
                video_id: r.get(2)?,
                title: r.get(3)?,
                local_path: r.get(4)?,
                playlist_index: r.get(5)?,
                status: r.get(6)?,
                missed_count: r.get(7)?,
                downloaded_at: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn upsert_video_queued(
        &self,
        playlist_id: i64,
        video_id: &str,
        title: &str,
        playlist_index: i64,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO videos (playlist_id, video_id, title, playlist_index, status, missed_count, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'queued', 0, datetime('now'))
             ON CONFLICT(playlist_id, video_id) DO UPDATE SET
                title = CASE WHEN excluded.title != '' THEN excluded.title ELSE videos.title END,
                playlist_index = excluded.playlist_index,
                missed_count = 0,
                status = CASE WHEN videos.status IN ('deleted', 'failed') THEN 'queued' ELSE videos.status END,
                updated_at = datetime('now')",
            params![playlist_id, video_id, title, playlist_index],
        )?;
        Ok(())
    }

    pub fn reset_video_missed_count(&self, playlist_id: i64, video_id: &str, index: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE videos SET missed_count = 0, playlist_index = ?1, updated_at = datetime('now')
             WHERE playlist_id = ?2 AND video_id = ?3",
            params![index, playlist_id, video_id],
        )?;
        Ok(())
    }

    pub fn increment_video_missed(&self, id: i64) -> Result<i64> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE videos SET missed_count = missed_count + 1, updated_at = datetime('now') WHERE id = ?1",
            params![id],
        )?;
        let count: i64 = conn.query_row(
            "SELECT missed_count FROM videos WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )?;
        Ok(count)
    }

    pub fn mark_video_completed(&self, playlist_id: i64, video_id: &str, local_path: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE videos SET status = 'completed', local_path = ?1, missed_count = 0,
                    downloaded_at = COALESCE(downloaded_at, datetime('now')), updated_at = datetime('now')
             WHERE playlist_id = ?2 AND video_id = ?3",
            params![local_path, playlist_id, video_id],
        )?;
        Ok(())
    }

    pub fn upsert_video_completed(
        &self,
        playlist_id: i64,
        video_id: &str,
        title: &str,
        playlist_index: i64,
        local_path: &str,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO videos (
                playlist_id, video_id, title, local_path, playlist_index,
                status, missed_count, downloaded_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, 'completed', 0, datetime('now'), datetime('now'))
             ON CONFLICT(playlist_id, video_id) DO UPDATE SET
                title = CASE WHEN excluded.title != '' THEN excluded.title ELSE videos.title END,
                local_path = excluded.local_path,
                playlist_index = excluded.playlist_index,
                status = 'completed',
                missed_count = 0,
                downloaded_at = COALESCE(videos.downloaded_at, datetime('now')),
                updated_at = datetime('now')",
            params![playlist_id, video_id, title, local_path, playlist_index],
        )?;
        // 동일 곡이 대기 중이었다면 완료 처리
        conn.execute(
            "UPDATE jobs SET status = 'completed', local_path = ?1, finished_at = datetime('now')
             WHERE playlist_id = ?2 AND video_id = ?3 AND status = 'queued'",
            params![local_path, playlist_id, video_id],
        )?;
        Ok(())
    }

    pub fn mark_video_failed(&self, playlist_id: i64, video_id: &str, err: &str) -> Result<()> {
        let lower = err.to_lowercase();
        let is_permanent = lower.contains("video unavailable")
            || lower.contains("blocked due to")
            || lower.contains("private video")
            || lower.contains("has been removed")
            || lower.contains("copyright")
            || lower.contains("account associated with this video has been terminated");
        let status = if is_permanent { "unavailable" } else { "failed" };

        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE videos SET status = ?1, error_message = ?2, updated_at = datetime('now')
             WHERE playlist_id = ?3 AND video_id = ?4",
            params![status, err, playlist_id, video_id],
        )?;
        Ok(())
    }

    pub fn delete_video_record(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM videos WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn enqueue_job(
        &self,
        job_type: &str,
        playlist_id: Option<i64>,
        video_id: Option<&str>,
        url: &str,
        title: &str,
        format_preset: &str,
        save_dir: &str,
    ) -> Result<i64> {
        let conn = self.conn.lock().unwrap();
        // 동일 재생목록/영상에 대해 이미 queued/downloading 상태가 있으면 중복 추가 방지
        if let (Some(pid), Some(vid)) = (playlist_id, video_id) {
            let existing: Option<i64> = conn
                .query_row(
                    "SELECT id FROM jobs WHERE playlist_id = ?1 AND video_id = ?2 AND status IN ('queued', 'downloading')",
                    params![pid, vid],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(eid) = existing {
                return Ok(eid);
            }
        }
        conn.execute(
            "INSERT INTO jobs (job_type, playlist_id, video_id, url, title, format_preset, save_dir, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'queued')",
            params![job_type, playlist_id, video_id, url, title, format_preset, save_dir],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn pop_next_queued_job(&self) -> Result<Option<JobRecord>> {
        let conn = self.conn.lock().unwrap();
        let job: Option<JobRecord> = conn
            .query_row(
                "SELECT id, job_type, playlist_id, video_id, url, title, format_preset,
                        save_dir, local_path, status, error_message, created_at, finished_at
                 FROM jobs
                 WHERE status = 'queued'
                 ORDER BY id ASC
                 LIMIT 1",
                [],
                |r| {
                    Ok(JobRecord {
                        id: r.get(0)?,
                        job_type: r.get(1)?,
                        playlist_id: r.get(2)?,
                        video_id: r.get(3)?,
                        url: r.get(4)?,
                        title: r.get(5)?,
                        format_preset: r.get(6)?,
                        save_dir: r.get(7)?,
                        local_path: r.get(8)?,
                        status: r.get(9)?,
                        error_message: r.get(10)?,
                        created_at: r.get(11)?,
                        finished_at: r.get(12)?,
                    })
                },
            )
            .optional()?;

        if let Some(ref j) = job {
            conn.execute(
                "UPDATE jobs SET status = 'downloading' WHERE id = ?1",
                params![j.id],
            )?;
        }
        Ok(job)
    }

    pub fn finish_job(
        &self,
        id: i64,
        status: &str,
        local_path: Option<&str>,
        error_message: Option<&str>,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE jobs SET status = ?1, local_path = COALESCE(?2, local_path),
                    error_message = ?3, finished_at = datetime('now')
             WHERE id = ?4",
            params![status, local_path, error_message, id],
        )?;
        Ok(())
    }

    pub fn list_jobs(&self, limit: i64) -> Result<Vec<JobRecord>> {
        let conn = self.conn.lock().unwrap();
        // 진행 중(1) -> 최근 완료/실패/취소(2, finished_at 최신순) -> 다음 대기열(3, id 오름차순)
        let mut stmt = conn.prepare(
            "SELECT id, job_type, playlist_id, video_id, url, title, format_preset,
                    save_dir, local_path, status, error_message, created_at, finished_at
             FROM jobs
             ORDER BY
                CASE status
                    WHEN 'downloading' THEN 0
                    WHEN 'failed' THEN 1
                    WHEN 'completed' THEN 1
                    WHEN 'cancelled' THEN 1
                    ELSE 2
                END ASC,
                CASE WHEN status IN ('completed', 'failed', 'cancelled') THEN finished_at END DESC,
                CASE WHEN status = 'queued' THEN id END ASC,
                id DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit], |r| {
            Ok(JobRecord {
                id: r.get(0)?,
                job_type: r.get(1)?,
                playlist_id: r.get(2)?,
                video_id: r.get(3)?,
                url: r.get(4)?,
                title: r.get(5)?,
                format_preset: r.get(6)?,
                save_dir: r.get(7)?,
                local_path: r.get(8)?,
                status: r.get(9)?,
                error_message: r.get(10)?,
                created_at: r.get(11)?,
                finished_at: r.get(12)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn get_job_counts(&self) -> Result<(i64, i64, i64, i64)> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT status, COUNT(*) FROM jobs GROUP BY status")?;
        let mut downloading = 0;
        let mut queued = 0;
        let mut completed = 0;
        let mut failed = 0;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            if let Ok((st, cnt)) = row {
                match st.as_str() {
                    "downloading" => downloading = cnt,
                    "queued" => queued = cnt,
                    "completed" => completed = cnt,
                    "failed" => failed = cnt,
                    _ => {}
                }
            }
        }
        Ok((downloading, queued, completed, failed))
    }

    pub fn delete_job(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM jobs WHERE id = ?1 AND status NOT IN ('queued', 'downloading')",
            params![id],
        )?;
        Ok(())
    }

    pub fn clear_completed_jobs(&self) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        let count = conn.execute("DELETE FROM jobs WHERE status = 'completed'", [])?;
        Ok(count)
    }

    pub fn retry_job(&self, id: i64) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let updated = conn.execute(
            "UPDATE jobs SET status = 'queued', error_message = NULL, finished_at = NULL
             WHERE id = ?1 AND status IN ('failed', 'cancelled')",
            params![id],
        )?;
        Ok(updated > 0)
    }

    pub fn retry_all_failed_jobs(&self) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        let updated = conn.execute(
            "UPDATE jobs SET status = 'queued', error_message = NULL, finished_at = NULL
             WHERE status = 'failed'",
            [],
        )?;
        Ok(updated)
    }
}

fn resolve_playlist_save_dir(req: &UpsertPlaylistReq, default_dir: &str) -> String {
    let base = if req.save_dir.trim().is_empty() {
        default_dir.trim()
    } else {
        req.save_dir.trim()
    };
    let should_append = req.use_subfolder || req.save_dir.trim().is_empty();
    if should_append && !req.alias.trim().is_empty() {
        let safe_alias: String = req
            .alias
            .trim()
            .chars()
            .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
            .collect();
        let base_path = Path::new(base);
        let already_ends = base_path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.eq_ignore_ascii_case(&safe_alias))
            .unwrap_or(false);
        if already_ends {
            base.to_string()
        } else {
            base_path.join(safe_alias).to_string_lossy().to_string()
        }
    } else {
        base.to_string()
    }
}

fn replace_path_prefix(path: &str, old_prefix: &str, new_prefix: &str) -> Option<String> {
    let p_trimmed = path.trim();
    if p_trimmed.len() < old_prefix.len() {
        return None;
    }
    let head = &p_trimmed[..old_prefix.len()];
    if !head.eq_ignore_ascii_case(old_prefix) {
        return None;
    }
    let rest = &p_trimmed[old_prefix.len()..];
    if rest.is_empty() || rest.starts_with('\\') || rest.starts_with('/') {
        Some(format!("{new_prefix}{rest}"))
    } else {
        None
    }
}
