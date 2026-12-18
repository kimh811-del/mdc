# MDC (Music Download Center)

[한국어](#한국어) | [English](#english)

---

## 한국어

> **참고:** 이 프로젝트는 **AI를 활용하여 개발**되었습니다.

Windows 시스템 트레이에 상주하며 최소한의 메모리(유휴 시 약 13~16MB)로 동작하는 Rust 기반 인터넷 영상·오디오 및 재생목록 자동 미러링 다운로더입니다.

### 처음 실행 시 안내 (초기 준비 시간)
- `MDC.exe`는 약 5~6MB의 초경량 단일 파일로 배포되며, **첫 실행 시 필요한 서비스(`yt-dlp.exe`, `ffmpeg.exe`, `ffprobe.exe`, `deno.exe`)를 공식 릴리즈에서 자동으로 다운로드·설치**합니다.
- 이 과정 때문에 **최초 실행 시에는 1~2분 정도 초기 준비 시간이 소요**되며, 웹 대시보드 상단에서 실시간 설치 진행률을 확인할 수 있습니다.
- 설치가 한 번 완료되면 이후 실행부터는 대기 시간 없이 즉시 동작합니다.

### 폴더 및 파일 구조 안내

#### 1. 일반 실행 / 설치 모드 (기본값)
다운로드된 음악·영상 파일과 프로그램 내부 파일이 분리되어 저장됩니다.

| 경로 | 용도 | 포함되는 파일 |
| :--- | :--- | :--- |
| **`내 문서\MDC\`**<br>*(`%USERPROFILE%\Documents\MDC`)* | **기본 다운로드 저장 폴더** | 다운로드된 오디오/영상 파일 및 재생목록별 하위 폴더 *(웹 UI 설정에서 변경 가능)* |
| **`%LOCALAPPDATA%\MDC\bin\`** | **실행 엔진 모듈** | `yt-dlp.exe`, `ffmpeg.exe`, `ffprobe.exe`, `deno.exe` |
| **`%LOCALAPPDATA%\MDC\temp\`** | **임시 작업 폴더** | 다운로드·변환 도중 생성되는 임시 파일 *(완료/취소 시 자동 삭제)* |
| **`%LOCALAPPDATA%\MDC\mdc.db`** | **데이터베이스** | 앱 설정, 구독 재생목록, 다운로드 이력 및 미러링 추적 정보 (SQLite) |
| **`%LOCALAPPDATA%\MDC\cookies.txt`** | **쿠키 파일** *(선택)* | 웹 UI에서 업로드한 인증 쿠키 파일 |

#### 2. 포터블(무설치) 모드
`MDC.exe`와 같은 폴더에 `data` 폴더 또는 `portable.txt` 파일을 만들어 두면, 시스템 폴더 대신 실행 파일 옆 `.\data\` 아래에 `downloads\`, `bin\`, `temp\`, `mdc.db`가 모두 저장됩니다.

### 주요 기능
- **초경량 단일 바이너리**: `axum` + `rust-embed` + `rusqlite(bundled)` + 순수 `windows-sys` 트레이 루프
- **의존성 자동 관리**: `yt-dlp`, `ffmpeg/ffprobe`, `deno` 자동 설치·업데이트·삭제 및 재설치 지원
- **재생목록 자동 미러링**: 주기적 동기화, 신규 영상 자동 다운로드, 원격 목록에서 제거된 영상의 유예 횟수 기반 휴지통 이동/영구 삭제
- **단발성 다운로드 & 내장 웹 GUI**: 외부 CDN 의존성 없는 순수 CSS 다크 모드 대시보드 + SSE 실시간 진행률/로그 스트리밍
- **안전한 파일 처리**: 로컬 임시 폴더에서 변환 후 최종 완성 파일만 저장 경로로 이동하며, 유니코드 완성형(NFC) 정규화로 NAS/Syncthing 충돌을 방지합니다.
- **다국어 & 자가 업데이트**: Windows OS 언어 감지(한국어/영어 자동 전환) 및 GitHub Releases 기반 앱 자체 업데이트/제거 지원

### 빌드 방법
Windows (`x86_64-pc-windows-msvc`) 환경에서 Rust와 MSVC C++ 빌드 도구가 설치되어 있어야 합니다.

```powershell
cargo build --release
```

빌드 결과물:
- `target\release\MDC.exe`

### Inno Setup 설치 파일 패키징
1. [Inno Setup 6](https://jrsoftware.org/isinfo.php) 설치
2. `cargo build --release`로 `target\release\MDC.exe` 생성
3. `installer\mdc.iss`를 Inno Setup Compiler로 열어 컴파일 (`dist\MDC_Setup_0.1.0.exe` 생성)

---

## English

> **Note:** This project was **developed with AI assistance**.

A lightweight Rust-based Windows system tray application (~13–16 MB idle memory) with an embedded Web GUI for downloading online videos/audio and automatically mirroring playlists.

### First-Run Notice (Initial Setup Time)
- `MDC.exe` is distributed as a compact single executable (~5–6 MB). On **first launch, it automatically downloads and installs the required helper services (`yt-dlp.exe`, `ffmpeg.exe`, `ffprobe.exe`, `deno.exe`)** from their official releases.
- Because of this one-time setup, **the very first launch takes around 1–2 minutes**. You can monitor the live installation progress directly on the web dashboard.
- Once installed, subsequent launches start immediately with no waiting time.

### Folder & File Structure

#### 1. Standard / Installed Mode (Default)
Downloaded media files are kept separate from internal application files.

| Path | Purpose | Contents |
| :--- | :--- | :--- |
| **`Documents\MDC\`**<br>*(`%USERPROFILE%\Documents\MDC`)* | **Default Download Folder** | Downloaded audio/video files and per-playlist subfolders *(configurable in Web UI Settings)* |
| **`%LOCALAPPDATA%\MDC\bin\`** | **Engine Modules** | `yt-dlp.exe`, `ffmpeg.exe`, `ffprobe.exe`, `deno.exe` |
| **`%LOCALAPPDATA%\MDC\temp\`** | **Temporary Workspace** | Intermediate download/conversion files *(auto-cleaned upon completion/cancellation)* |
| **`%LOCALAPPDATA%\MDC\mdc.db`** | **Database** | App settings, subscribed playlists, job history, and mirroring state (SQLite) |
| **`%LOCALAPPDATA%\MDC\cookies.txt`** | **Cookies File** *(optional)* | Authentication cookies uploaded via Web UI |

#### 2. Portable Mode
If a `data` folder or `portable.txt` marker file exists next to `MDC.exe`, all data (`downloads\`, `bin\`, `temp\`, `mdc.db`) will be stored in `.\data\` instead of system folders.

### Key Features
- **Ultra-Lightweight Single Binary**: `axum` + `rust-embed` + `rusqlite(bundled)` + pure `windows-sys` tray message loop
- **Automatic Module Management**: Auto-install, update, delete, and reinstall for `yt-dlp`, `ffmpeg/ffprobe`, and `deno`
- **Playlist Auto-Mirroring**: Periodic sync, automatic download of new items, and grace-count-based Recycle Bin / permanent deletion for removed items
- **Quick Download & Embedded Web GUI**: Zero-CDN pure CSS dark-mode dashboard with real-time SSE progress & log streaming
- **Safe File Handling**: Processes temporary files locally before moving the final output, and normalizes filenames to Unicode NFC to prevent NAS/Syncthing conflicts
- **Bilingual & Self-Updating**: Automatic OS language detection (Korean / English) and GitHub Releases-based self-update and clean uninstall

### Build Instructions
Requires Rust and MSVC C++ Build Tools on Windows (`x86_64-pc-windows-msvc`):

```powershell
cargo build --release
```

Output binary:
- `target\release\MDC.exe`

### Inno Setup Installer Packaging
1. Install [Inno Setup 6](https://jrsoftware.org/isinfo.php)
2. Build `target\release\MDC.exe` via `cargo build --release`
3. Open and compile `installer\mdc.iss` with Inno Setup Compiler (outputs `dist\MDC_Setup_0.1.0.exe`)
