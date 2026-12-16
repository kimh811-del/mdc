# MDC (Music Download Center)

Windows 시스템 트레이에 상주하며 최소한의 메모리로 동작하는 Rust 기반 인터넷 영상·오디오 및 재생목록 자동 미러링 다운로더입니다.

## 주요 기능
- **초경량 단일 바이너리**: `axum` + `rust-embed` + `rusqlite(bundled)` + 순수 `windows-sys` 트레이 루프
- **의존성 자동 부트스트랩**: 실행 시 `yt-dlp.exe`, `ffmpeg.exe`, `ffprobe.exe`가 없으면 공식 릴리즈에서 자동 다운로드 및 배치
- **재생목록 자동 미러링**: 주기적 동기화, 신규 영상 자동 다운로드, 원격 목록에서 제거된 영상의 유예 횟수 기반 휴지통 이동/영구 삭제
- **단발성 다운로드 & 내장 웹 GUI**: 외부 CDN 의존성 없는 순수 CSS 다크 모드 대시보드 + SSE 실시간 진행률/로그 스트리밍
- **포터블 모드 지원**: `MDC.exe` 옆에 `data/` 폴더(또는 `portable.txt`)가 있으면 해당 폴더에 DB·바이너리·다운로드 저장 (미존재 시 `%LOCALAPPDATA%\MDC` 사용)

## 빌드 방법
Windows (`x86_64-pc-windows-msvc`) 환경에서 Rust와 MSVC C++ 빌드 도구가 설치되어 있어야 합니다.

```powershell
cargo build --release
```

빌드 결과물:
- `target\release\MDC.exe`

## Inno Setup 설치 파일 패키징
1. [Inno Setup 6](https://jrsoftware.org/isinfo.php) 설치
2. `cargo build --release`로 `target\release\MDC.exe` 생성
3. `installer\mdc.iss`를 Inno Setup Compiler로 열어 컴파일 (`dist\MDC_Setup_0.1.0.exe` 생성)
