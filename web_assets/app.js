const state = {
  playlists: [],
  jobs: [],
  progress: {},
  paused: false,
  settings: null,
  bootstrap: null,
  appUpdate: null,
};

function showToast(msg) {
  const el = document.createElement("div");
  el.className = "toast";
  el.textContent = msg;
  const container = document.getElementById("toast-container");
  container.appendChild(el);
  setTimeout(() => el.remove(), 4500);
}

async function api(path, options = {}) {
  const res = await fetch(path, {
    headers: { "Content-Type": "application/json", ...(options.headers || {}) },
    ...options,
  });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `HTTP ${res.status}`);
  }
  const ct = res.headers.get("content-type") || "";
  return ct.includes("application/json") ? res.json() : res.text();
}

function handleNotice(notice) {
  if (notice === "busy") {
    showToast(t("notice_busy"));
    return true;
  }
  if (notice === "installing") {
    showToast(t("notice_installing"));
    return true;
  }
  return false;
}

// 탭 전환
document.querySelectorAll(".tab-btn").forEach((btn) => {
  btn.addEventListener("click", () => {
    document.querySelectorAll(".tab-btn").forEach((b) => b.classList.remove("active"));
    document.querySelectorAll(".tab-panel").forEach((p) => p.classList.remove("active"));
    btn.classList.add("active");
    document.getElementById(`tab-${btn.dataset.tab}`).classList.add("active");
  });
});

// 단발성 다운로드
document.getElementById("quick-download-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const url = document.getElementById("quick-url").value.trim();
  const format_preset = document.getElementById("quick-format").value;
  if (!url) return;
  try {
    const res = await api("/api/download", {
      method: "POST",
      body: JSON.stringify({ url, format_preset }),
    });
    document.getElementById("quick-url").value = "";
    if (!handleNotice(res.notice)) {
      showToast(t("toast_queued"));
    }
    loadJobs();
  } catch (err) {
    showToast(err.message);
  }
});

// 전체 동기화 / 일시정지
document.getElementById("btn-sync-all").addEventListener("click", async () => {
  try {
    const res = await api("/api/playlists/sync-all", { method: "POST" });
    if (!handleNotice(res.notice)) {
      showToast(t("toast_sync_all"));
    }
  } catch (err) {
    showToast(err.message);
  }
});

document.getElementById("btn-toggle-pause").addEventListener("click", async () => {
  try {
    const endpoint = state.paused ? "/api/jobs/resume" : "/api/jobs/pause";
    const res = await api(endpoint, { method: "POST" });
    updatePauseUI(res.paused);
    showToast(res.paused ? t("toast_paused") : t("toast_resumed"));
  } catch (err) {
    showToast(err.message);
  }
});

function updatePauseUI(paused) {
  state.paused = paused;
  const badge = document.getElementById("pause-badge");
  const btn = document.getElementById("btn-toggle-pause");
  if (paused) {
    badge.textContent = t("status_paused");
    badge.className = "badge badge-warn";
    btn.textContent = t("btn_resume");
  } else {
    badge.textContent = t("status_running");
    badge.className = "badge badge-ok";
    btn.textContent = t("btn_pause");
  }
}

// 필수 모듈 설치/업데이트 배너 렌더링
function renderBootstrapBanner(snap) {
  state.bootstrap = snap;
  const banner = document.getElementById("bootstrap-banner");
  if (!snap || !snap.active) {
    banner.classList.add("hidden");
    return;
  }
  banner.classList.remove("hidden");
  const titleEl = document.getElementById("bootstrap-title");
  if (snap.reason === "initial") {
    titleEl.textContent = t("banner_bootstrap_initial");
  } else if (snap.reason === "update") {
    titleEl.textContent = t("banner_bootstrap_update");
  } else {
    titleEl.textContent = t("banner_bootstrap_install");
  }

  const list = document.getElementById("bootstrap-modules-list");
  list.innerHTML = (snap.modules || [])
    .map(
      (m) => `
      <div class="progress-item">
        <div class="progress-head">
          <strong>${escapeHtml(m.name)}</strong>
          <span>${m.state === "installed" ? "100%" : `${Math.round(m.percent || 0)}%`}</span>
        </div>
        <div class="progress-bar-bg">
          <div class="progress-bar-fill" style="width:${Math.min(100, Math.max(0, m.percent || 0))}%"></div>
        </div>
        <div class="progress-sub">
          <span>${escapeHtml(m.state)}</span>
          <span>${escapeHtml(m.detail || "")}</span>
        </div>
      </div>`
    )
    .join("");
}

function renderAppUpdate(info) {
  state.appUpdate = info;
  const banner = document.getElementById("app-update-banner");
  const applyBtn = document.getElementById("btn-apply-app-update");
  if (info && info.update_available && info.latest_version) {
    document.getElementById("app-update-text").textContent = t("banner_app_update", {
      ver: info.latest_version,
    });
    banner.classList.remove("hidden");
    applyBtn.classList.remove("hidden");
  } else {
    banner.classList.add("hidden");
    applyBtn.classList.add("hidden");
  }
}

// 재생목록 로드 & 렌더링
async function loadPlaylists() {
  state.playlists = await api("/api/playlists");
  renderPlaylists();
}

function renderPlaylists() {
  const container = document.getElementById("playlists-container");
  if (state.playlists.length === 0) {
    container.innerHTML = `<div class="card" style="grid-column:1/-1;text-align:center;color:var(--text-muted)">${escapeHtml(t("empty_playlists"))}</div>`;
    return;
  }
  container.innerHTML = state.playlists
    .map((p) => {
      const mirrorLabel =
        p.mirror_delete_mode === "trash"
          ? t("mirror_trash")
          : p.mirror_delete_mode === "permanent"
          ? t("mirror_permanent")
          : t("mirror_none");
      const statusBadge = p.enabled
        ? `<span class="badge badge-ok">${escapeHtml(t("active"))}</span>`
        : `<span class="badge badge-muted">${escapeHtml(t("inactive"))}</span>`;
      const errHtml = p.last_error
        ? `<div class="badge badge-err" style="border-radius:6px;padding:6px 8px;">${escapeHtml(p.last_error)}</div>`
        : "";
      const isKo = currentLang === "ko";
      return `
        <div class="playlist-card">
          <div class="playlist-top">
            <div class="playlist-head-left">
              ${statusBadge}
              <div class="playlist-title" title="${escapeHtml(p.alias)}">${escapeHtml(p.alias)}</div>
            </div>
            <div class="playlist-actions">
              <button class="btn btn-primary btn-sm" onclick="syncPlaylist(${p.id})">${escapeHtml(t("btn_sync_now"))}</button>
              <button class="btn btn-secondary btn-sm" onclick="editPlaylist(${p.id})">${escapeHtml(t("btn_edit"))}</button>
              <button class="btn btn-danger btn-sm" onclick="deletePlaylist(${p.id})">${escapeHtml(t("btn_delete"))}</button>
            </div>
          </div>
          <div class="playlist-path">📁 ${escapeHtml(p.save_dir)}</div>
          <div class="playlist-url" title="${escapeHtml(p.url)}">${escapeHtml(p.url)}</div>
          <div class="playlist-meta">
            <div>${escapeHtml(t("th_format"))}: <strong>${escapeHtml(p.format_preset)}</strong></div>
            <div>${isKo ? "완료" : "Count"}: <strong>${p.downloaded_count}${isKo ? "개" : ""}</strong></div>
            <div>${isKo ? "미러링" : "Mirror"}: <strong>${escapeHtml(mirrorLabel)}</strong></div>
            <div>${isKo ? "주기" : "Interval"}: <strong>${p.interval_minutes}${isKo ? "분" : "m"}</strong></div>
            <div>${isKo ? "최근" : "Last"}: <strong>${p.last_sync_at ? formatTime(p.last_sync_at) : "-"}</strong></div>
            <div>${isKo ? "다음" : "Next"}: <strong>${p.next_sync_at ? formatTime(p.next_sync_at) : "-"}</strong></div>
          </div>
          ${errHtml}
        </div>`;
    })
    .join("");
}

window.syncPlaylist = async (id) => {
  try {
    const res = await api(`/api/playlists/${id}/sync`, { method: "POST" });
    if (!handleNotice(res.notice)) {
      showToast(t("toast_sync_one"));
    }
  } catch (err) {
    showToast(err.message);
  }
};

window.deletePlaylist = async (id) => {
  if (!confirm(t("confirm_del_playlist"))) return;
  try {
    await api(`/api/playlists/${id}`, { method: "DELETE" });
    showToast(t("toast_deleted"));
    loadPlaylists();
  } catch (err) {
    showToast(err.message);
  }
};

// 모달 제어
const modal = document.getElementById("playlist-modal");

function updatePlaylistPathPreview() {
  const preview = document.getElementById("pl-path-preview");
  if (!preview) return;
  const base =
    document.getElementById("pl-save-dir").value.trim() ||
    (state.settings ? state.settings.default_save_dir : "");
  const alias = document.getElementById("pl-alias").value.trim() || t("lbl_pl_auto_alias");
  const useSub = document.getElementById("pl-use-subfolder").checked;
  const sep = base.endsWith("\\") || base.endsWith("/") ? "" : "\\";
  const finalPath = useSub ? `${base}${sep}${alias}` : base;
  preview.textContent = `${t("lbl_pl_path_preview")} ${finalPath}`;
}

["pl-save-dir", "pl-alias", "pl-use-subfolder"].forEach((id) => {
  const el = document.getElementById(id);
  if (el) {
    el.addEventListener("input", updatePlaylistPathPreview);
    el.addEventListener("change", updatePlaylistPathPreview);
  }
});

document.getElementById("btn-open-playlist-modal").addEventListener("click", () => {
  document.getElementById("modal-title").textContent = t("modal_add_playlist");
  document.getElementById("playlist-form").reset();
  document.getElementById("pl-id").value = "";
  document.getElementById("pl-save-dir").value = state.settings
    ? state.settings.default_save_dir
    : "";
  document.getElementById("pl-use-subfolder").checked = true;
  document.getElementById("pl-enabled").checked = true;
  document.getElementById("pl-delete-unavail").checked = true;
  updatePlaylistPathPreview();
  modal.classList.remove("hidden");
});

document.getElementById("btn-close-modal").addEventListener("click", () => modal.classList.add("hidden"));

window.editPlaylist = (id) => {
  const p = state.playlists.find((x) => x.id === id);
  if (!p) return;
  document.getElementById("modal-title").textContent = t("modal_edit_playlist");
  document.getElementById("pl-id").value = p.id;
  document.getElementById("pl-url").value = p.url;
  document.getElementById("pl-alias").value = p.alias;
  document.getElementById("pl-save-dir").value = p.save_dir;
  document.getElementById("pl-use-subfolder").checked = false;
  document.getElementById("pl-interval").value = p.interval_minutes;
  document.getElementById("pl-format").value = p.format_preset;
  document.getElementById("pl-mirror-mode").value = p.mirror_delete_mode;
  document.getElementById("pl-keep-limit").value = p.keep_limit;
  document.getElementById("pl-enabled").checked = p.enabled;
  document.getElementById("pl-sponsorblock").checked = p.sponsorblock;
  document.getElementById("pl-delete-unavail").checked = p.delete_unavailable;
  updatePlaylistPathPreview();
  modal.classList.remove("hidden");
};

document.getElementById("playlist-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const id = document.getElementById("pl-id").value;
  const payload = {
    url: document.getElementById("pl-url").value.trim(),
    alias: document.getElementById("pl-alias").value.trim(),
    save_dir: document.getElementById("pl-save-dir").value.trim(),
    use_subfolder: document.getElementById("pl-use-subfolder").checked,
    interval_minutes: Number(document.getElementById("pl-interval").value),
    format_preset: document.getElementById("pl-format").value,
    mirror_delete_mode: document.getElementById("pl-mirror-mode").value,
    keep_limit: Number(document.getElementById("pl-keep-limit").value),
    enabled: document.getElementById("pl-enabled").checked,
    sponsorblock: document.getElementById("pl-sponsorblock").checked,
    delete_unavailable: document.getElementById("pl-delete-unavail").checked,
  };
  try {
    if (id) {
      await api(`/api/playlists/${id}`, { method: "PUT", body: JSON.stringify(payload) });
      showToast(t("toast_saved"));
    } else {
      const res = await api("/api/playlists", { method: "POST", body: JSON.stringify(payload) });
      if (!handleNotice(res.notice)) {
        showToast(t("toast_saved"));
      }
    }
    modal.classList.add("hidden");
    loadPlaylists();
  } catch (err) {
    showToast(err.message);
  }
});

// 작업 큐
async function loadJobs() {
  const [jobs, counts] = await Promise.all([api("/api/jobs"), api("/api/jobs/counts")]);
  state.jobs = jobs;
  const summary = document.getElementById("jobs-summary");
  if (summary && counts) {
    const isKo = currentLang === "ko";
    summary.innerHTML = `
      <span class="badge badge-warn">${isKo ? "진행 중" : "Downloading"}: ${counts.downloading}</span>
      <span class="badge badge-muted">${isKo ? "대기" : "Queued"}: ${counts.queued}</span>
      <span class="badge badge-ok">${isKo ? "완료" : "Completed"}: ${counts.completed}</span>
      <span class="badge badge-err">${isKo ? "실패" : "Failed"}: ${counts.failed}</span>
    `;
  }
  renderJobs();
}

function renderJobs() {
  const tbody = document.getElementById("jobs-tbody");
  tbody.innerHTML = state.jobs
    .map((j) => {
      const badgeClass =
        j.status === "completed"
          ? "badge-ok"
          : j.status === "failed"
          ? "badge-err"
          : j.status === "downloading"
          ? "badge-warn"
          : "badge-muted";
      const canCancel = j.status === "queued" || j.status === "downloading";
      const canRetry = j.status === "failed" || j.status === "cancelled";
      const canDelete = j.status === "completed" || j.status === "failed" || j.status === "cancelled";
      const actions = [];
      if (canCancel) {
        actions.push(`<button class="btn btn-danger btn-sm" onclick="cancelJob(${j.id})">${escapeHtml(t("btn_cancel"))}</button>`);
      }
      if (canRetry) {
        actions.push(`<button class="btn btn-primary btn-sm" onclick="retryJob(${j.id})">${escapeHtml(t("btn_retry"))}</button>`);
      }
      if (canDelete) {
        actions.push(`<button class="btn btn-secondary btn-sm" onclick="deleteJob(${j.id})">${escapeHtml(t("btn_delete"))}</button>`);
      }
      return `
        <tr>
          <td><span class="badge ${badgeClass}">${escapeHtml(j.status)}</span></td>
          <td>${escapeHtml(j.title || j.url)}${j.error_message ? `<div style="color:#f87171;font-size:11px;">${escapeHtml(j.error_message)}</div>` : ""}</td>
          <td>${escapeHtml(j.format_preset)}</td>
          <td>${formatTime(j.created_at)}</td>
          <td><div style="display:flex;gap:6px;flex-wrap:wrap;">${actions.join("") || "-"}</div></td>
        </tr>`;
    })
    .join("");
}

function renderProgress() {
  const container = document.getElementById("active-progress-list");
  const items = Object.values(state.progress);
  if (items.length === 0) {
    container.innerHTML = "";
    return;
  }
  container.innerHTML = items
    .map(
      (p) => `
      <div class="progress-item">
        <div class="progress-head">
          <strong>${escapeHtml(p.title || "...")}</strong>
          <span>${p.percent.toFixed(1)}%</span>
        </div>
        <div class="progress-bar-bg">
          <div class="progress-bar-fill" style="width:${Math.min(100, Math.max(0, p.percent))}%"></div>
        </div>
        <div class="progress-sub">
          <span>${escapeHtml(t("speed"))}: ${escapeHtml(p.speed || "-")}</span>
          <span>${escapeHtml(t("eta"))}: ${escapeHtml(p.eta || "-")}</span>
        </div>
      </div>`
    )
    .join("");
}

window.cancelJob = async (id) => {
  try {
    await api(`/api/jobs/${id}/cancel`, { method: "POST" });
    showToast(t("toast_cancelled"));
    loadJobs();
  } catch (err) {
    showToast(err.message);
  }
};

window.retryJob = async (id) => {
  try {
    await api(`/api/jobs/${id}/retry`, { method: "POST" });
    showToast(t("toast_retried"));
    loadJobs();
  } catch (err) {
    showToast(err.message);
  }
};

window.deleteJob = async (id) => {
  try {
    await api(`/api/jobs/${id}`, { method: "DELETE" });
    loadJobs();
  } catch (err) {
    showToast(err.message);
  }
};

document.getElementById("btn-retry-failed").addEventListener("click", async () => {
  try {
    const res = await api("/api/jobs/retry-failed", { method: "POST" });
    showToast(t("toast_retried_all", { n: res.retried || 0 }));
    loadJobs();
  } catch (err) {
    showToast(err.message);
  }
});

document.getElementById("btn-clear-completed").addEventListener("click", async () => {
  try {
    const res = await api("/api/jobs/completed", { method: "DELETE" });
    showToast(t("toast_cleared", { n: res.removed || 0 }));
    loadJobs();
  } catch (err) {
    showToast(err.message);
  }
});

document.getElementById("btn-refresh-jobs").addEventListener("click", loadJobs);
document.getElementById("btn-clear-logs").addEventListener("click", () => {
  document.getElementById("log-stream").innerHTML = "";
});

// 설정 & 엔진 상태
async function loadSettings() {
  const s = await api("/api/settings");
  state.settings = s;
  applyI18n(s.resolved_language || "en");

  document.getElementById("set-default-dir").value = s.default_save_dir;
  document.getElementById("set-concurrency").value = s.max_concurrency;
  document.getElementById("set-port").value = s.port;
  document.getElementById("set-grace-count").value = s.missed_grace_count;
  document.getElementById("set-update-hours").value = s.ytdlp_update_hours;
  document.getElementById("set-language").value = s.language || "auto";
  document.getElementById("set-lan-access").checked = s.allow_lan;
  document.getElementById("set-autostart").checked = s.autostart;
  document.getElementById("set-cookies-path").value = s.cookies_path || "";
  updatePauseUI(s.paused);
  renderPlaylists();
  renderJobs();
}

async function loadEngineStatus() {
  const e = await api("/api/engine/status");
  document.getElementById("info-app-ver").textContent = `v${e.app_version}`;
  document.getElementById("info-ytdlp-ver").textContent = e.ytdlp_version || t("not_installed");
  document.getElementById("info-ffmpeg-ok").textContent = e.ffmpeg_available ? t("installed") : t("not_installed");
  document.getElementById("info-deno-ok").textContent = e.deno_available ? t("installed") : t("not_installed");
  document.getElementById("info-data-dir").textContent = e.data_dir;

  const badge = document.getElementById("engine-badge");
  if (e.is_busy) {
    badge.textContent = t("engine_preparing");
    badge.className = "badge badge-warn";
  } else if (e.ytdlp_available && e.ffmpeg_available && e.deno_available) {
    badge.textContent = `yt-dlp ${e.ytdlp_version || ""}`;
    badge.className = "badge badge-ok";
  } else {
    badge.textContent = t("engine_missing");
    badge.className = "badge badge-err";
  }
}

async function loadBootstrapStatus() {
  const snap = await api("/api/bootstrap/status");
  renderBootstrapBanner(snap);
}

async function pickFolderInto(inputId) {
  const input = document.getElementById(inputId);
  try {
    const res = await api("/api/system/pick-folder", {
      method: "POST",
      body: JSON.stringify({ initial_dir: input.value.trim() || null }),
    });
    if (res.path) {
      input.value = res.path;
    }
  } catch (err) {
    showToast(err.message);
  }
}

document.getElementById("btn-pick-default-dir").addEventListener("click", async () => {
  const before = document.getElementById("set-default-dir").value.trim();
  await pickFolderInto("set-default-dir");
  const after = document.getElementById("set-default-dir").value.trim();
  if (after && after !== before) {
    document.getElementById("settings-form").requestSubmit();
  }
});
document.getElementById("btn-pick-pl-dir").addEventListener("click", async () => {
  await pickFolderInto("pl-save-dir");
  updatePlaylistPathPreview();
});

document.getElementById("settings-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const payload = {
    default_save_dir: document.getElementById("set-default-dir").value.trim(),
    max_concurrency: Number(document.getElementById("set-concurrency").value),
    port: Number(document.getElementById("set-port").value),
    missed_grace_count: Number(document.getElementById("set-grace-count").value),
    ytdlp_update_hours: Number(document.getElementById("set-update-hours").value),
    language: document.getElementById("set-language").value,
    allow_lan: document.getElementById("set-lan-access").checked,
    autostart: document.getElementById("set-autostart").checked,
    cookies_path: document.getElementById("set-cookies-path").value.trim(),
  };
  try {
    await api("/api/settings", { method: "PUT", body: JSON.stringify(payload) });
    await loadSettings();
    await loadEngineStatus();
    showToast(t("toast_saved"));
  } catch (err) {
    showToast(err.message);
  }
});

// 모듈 삭제 / 설치 / 업데이트
window.deleteModule = async (name) => {
  if (!confirm(t("confirm_del_module"))) return;
  try {
    await api(`/api/engine/modules/${name}`, { method: "DELETE" });
    showToast(t("toast_module_deleted"));
    loadEngineStatus();
  } catch (err) {
    showToast(err.message);
  }
};

document.getElementById("btn-delete-all-modules").addEventListener("click", () => deleteModule("all"));

document.getElementById("btn-install-modules").addEventListener("click", async () => {
  try {
    await api("/api/engine/install", { method: "POST" });
    showToast(t("toast_module_installing"));
  } catch (err) {
    showToast(err.message);
  }
});

document.getElementById("btn-update-ytdlp").addEventListener("click", async () => {
  try {
    const res = await api("/api/engine/update", { method: "POST" });
    showToast(res.message || t("toast_saved"));
    loadEngineStatus();
  } catch (err) {
    showToast(err.message);
  }
});

// GitHub 앱 자체 업데이트
document.getElementById("btn-check-app-update").addEventListener("click", async () => {
  try {
    const info = await api("/api/app/update-check");
    renderAppUpdate(info);
    if (!info.update_available) {
      showToast(t("toast_latest", { ver: `v${info.current_version}` }));
    }
  } catch (err) {
    showToast(err.message);
  }
});

async function applyAppUpdateNow() {
  try {
    showToast(t("toast_updating_app"));
    await api("/api/app/update", { method: "POST" });
  } catch (err) {
    showToast(err.message);
  }
}

document.getElementById("btn-apply-app-update").addEventListener("click", applyAppUpdateNow);
document.getElementById("btn-banner-update").addEventListener("click", applyAppUpdateNow);

// 쿠키 업로드
document.getElementById("btn-upload-cookies").addEventListener("click", async () => {
  const input = document.getElementById("cookies-file-input");
  if (!input.files.length) return;
  const fd = new FormData();
  fd.append("file", input.files[0]);
  try {
    const res = await fetch("/api/settings/cookies", { method: "POST", body: fd });
    if (!res.ok) throw new Error(await res.text());
    const data = await res.json();
    document.getElementById("set-cookies-path").value = data.cookies_path;
    showToast(t("toast_saved"));
  } catch (err) {
    showToast(err.message);
  }
});

// 앱 삭제 모달
const uninstallModal = document.getElementById("uninstall-modal");
document.getElementById("btn-open-uninstall").addEventListener("click", () => {
  document.getElementById("chk-uninstall-modules").checked = true;
  document.getElementById("chk-uninstall-downloads").checked = false;
  uninstallModal.classList.remove("hidden");
});
document.getElementById("btn-close-uninstall").addEventListener("click", () => uninstallModal.classList.add("hidden"));
document.getElementById("btn-cancel-uninstall").addEventListener("click", () => uninstallModal.classList.add("hidden"));
document.getElementById("btn-confirm-uninstall").addEventListener("click", async () => {
  const remove_modules = document.getElementById("chk-uninstall-modules").checked;
  const remove_downloads = document.getElementById("chk-uninstall-downloads").checked;
  try {
    showToast(t("toast_uninstalling"));
    await api("/api/app/uninstall", {
      method: "POST",
      body: JSON.stringify({ remove_modules, remove_downloads }),
    });
    uninstallModal.classList.add("hidden");
  } catch (err) {
    showToast(err.message);
  }
});

// SSE 실시간 이벤트 연결
function connectSSE() {
  const es = new EventSource("/api/events");
  es.onmessage = (ev) => {
    try {
      const msg = JSON.parse(ev.data);
      if (msg.type === "progress") {
        state.progress[msg.job_id] = msg;
        renderProgress();
      } else if (msg.type === "job_update") {
        if (msg.status !== "downloading") {
          delete state.progress[msg.job_id];
          renderProgress();
        }
        loadJobs();
        loadPlaylists();
      } else if (msg.type === "playlist_update") {
        loadPlaylists();
      } else if (msg.type === "pause_state") {
        updatePauseUI(msg.paused);
      } else if (msg.type === "bootstrap_status") {
        renderBootstrapBanner(msg);
        loadEngineStatus();
      } else if (msg.type === "app_update") {
        renderAppUpdate(msg);
      } else if (msg.type === "log") {
        appendLog(msg.level, msg.message);
      }
    } catch (_) {}
  };
  es.onerror = () => {
    es.close();
    setTimeout(connectSSE, 3000);
  };
}

function appendLog(level, message) {
  const box = document.getElementById("log-stream");
  const line = document.createElement("div");
  line.className = `log-line-${level || "info"}`;
  line.textContent = message;
  box.appendChild(line);
  while (box.children.length > 300) {
    box.removeChild(box.firstChild);
  }
  box.scrollTop = box.scrollHeight;
}

function escapeHtml(str) {
  return String(str || "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function formatTime(iso) {
  if (!iso) return "-";
  const d = new Date(iso.endsWith("Z") ? iso : iso + "Z");
  if (isNaN(d.getTime())) return iso;
  return d.toLocaleString(currentLang === "ko" ? "ko-KR" : "en-US", { hour12: false });
}

// 초기 로드
loadSettings()
  .then(() => Promise.all([loadPlaylists(), loadJobs(), loadEngineStatus(), loadBootstrapStatus()]))
  .catch(console.error);
connectSSE();
