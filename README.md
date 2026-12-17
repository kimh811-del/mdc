# MDC (Music Download Center)

> **참고:** 이 프로젝트는 **AI를 활용하여 개발**되었습니다.

Windows 시스템 트레이에 상주하며 최소한의 메모리(유휴 시 약 13~16MB)로 동작하는 Rust 기반 인터넷 영상·오디오 및 재생목록 자동 미러링 다운로더입니다.

## 처음 실행 시 안내 (초기 준비 시간)
- `MDC.exe`는 약 5MB의 초경량 단일 파일로 배포되며, **첫 실행 시 필요한 서비스(`yt-dlp.exe`, `ffmpeg.exe`, `ffprobe.exe`, `deno.exe`)를 공식 릴리즈에서 자동으로 다운로드·설치**합니다.
- 이 과정 때문에 **최초 실행 시에는 1~2분 정도 초기 준비 시간이 소요**되며, 웹 대시보드 상단에서 실시간 설치 진행률을 확인할 수 있습니다.
- 설치가 한 번 완료되면 이후 실행부터는 대기 시간 없이 즉시 동작합니다.

## 주요 기능
- **초경량 단일 바이너리**: `axum` + `rust-embed` + `rusqlite(bundled)` + 순수 `windows-sys` 트레이 루프
- **의존성 자동 관리**: `yt-dlp`, `ffmpeg/ffprobe`, `deno` 자동 설치·업데이트·삭제 및 재설치 지원
- **재생목록 자동 미러링**: 주기적 동기화, 신규 영상 자동 다운로드, 원격 목록에서 제거된 영상의 유예 횟수 기반 휴지통 이동/영구 삭제
- **단발성 다운로드 & 내장 웹 GUI**: 외부 CDN 의존성 없는 순수 CSS 다크 모드 대시보드 + SSE 실시간 진행률/로그 스트리밍
- **안전한 파일 처리**: 로컬 임시 폴더에서 변환 후 최종 완성 파일만 저장 경로로 이동하며, 유니코드 완성형(NFC) 정규화로 NAS/Syncthing 충돌을 방지합니다.
- **다국어 & 자가 업데이트**: Windows OS 언어 감지(한국어/영어 자동 전환) 및 GitHub Releases 기반 앱 자체 업데이트/제거 지원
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
