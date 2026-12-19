use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use winreg::enums::*;
use winreg::RegKey;

pub const APP_NAME: &str = "MDC";
pub const APP_DISPLAY_NAME: &str = "Music Download Center";
const RUN_REG_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

#[derive(Clone, Debug)]
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub bin_dir: PathBuf,
    pub temp_dir: PathBuf,
    pub db_path: PathBuf,
    pub default_downloads_dir: PathBuf,
    pub cookies_default_path: PathBuf,
}

impl AppPaths {
    /// 실행 파일 옆에 `data/` 폴더 또는 `portable.txt`가 있으면 포터블 모드로 동작하고,
    /// 그렇지 않으면 `%LOCALAPPDATA%\MDC`를 사용한다.
    pub fn resolve() -> Result<Self> {
        let exe_path = std::env::current_exe().context("실행 파일 경로를 찾을 수 없습니다")?;
        let exe_dir = exe_path.parent().unwrap_or_else(|| Path::new("."));

        let portable_data = exe_dir.join("data");
        let portable_marker = exe_dir.join("portable.txt");

        let portable_mode = portable_data.exists() || portable_marker.exists();
        let data_dir = if portable_mode {
            portable_data
        } else {
            let local_app_data = std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|| exe_dir.to_path_buf());
            local_app_data.join(APP_NAME)
        };

        let bin_dir = data_dir.join("bin");
        let temp_dir = data_dir.join("temp");
        let default_downloads_dir = if portable_mode {
            data_dir.join("downloads")
        } else {
            resolve_documents_dir()
                .unwrap_or_else(|| exe_dir.to_path_buf())
                .join(APP_NAME)
        };
        std::fs::create_dir_all(&data_dir)?;
        std::fs::create_dir_all(&bin_dir)?;
        std::fs::create_dir_all(&temp_dir)?;
        std::fs::create_dir_all(&default_downloads_dir)?;

        Ok(Self {
            db_path: data_dir.join("mdc.db"),
            cookies_default_path: data_dir.join("cookies.txt"),
            bin_dir,
            temp_dir,
            default_downloads_dir,
            data_dir,
        })
    }

    pub fn ytdlp_path(&self) -> PathBuf {
        self.bin_dir.join("yt-dlp.exe")
    }

    pub fn ffmpeg_path(&self) -> PathBuf {
        self.bin_dir.join("ffmpeg.exe")
    }

    pub fn ffprobe_path(&self) -> PathBuf {
        self.bin_dir.join("ffprobe.exe")
    }

    pub fn deno_path(&self) -> PathBuf {
        self.bin_dir.join("deno.exe")
    }
}

/// Windows 공식 API로 현재 사용자의 내 문서(Documents) 폴더 경로 조회
fn resolve_documents_dir() -> Option<PathBuf> {
    unsafe {
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath, KF_FLAG_DEFAULT};

        if let Ok(pwstr) = SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None) {
            let path = pwstr.to_string().ok().map(PathBuf::from);
            CoTaskMemFree(Some(pwstr.0 as *const _));
            if let Some(p) = path {
                if !p.as_os_str().is_empty() {
                    return Some(p);
                }
            }
        }
    }
    std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Documents"))
}

/// Windows 네이티브 탐색기 폴더 선택 대화상자 (전용 STA 스레드에서 실행)
pub fn pick_folder_dialog(initial_dir: Option<String>) -> Option<String> {
    std::thread::spawn(move || unsafe {
        use windows::core::{HSTRING, PCWSTR};
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
            CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
        };
        use windows::Win32::UI::Shell::{
            FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName,
            FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
        };

        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let result = (|| -> windows::core::Result<Option<String>> {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)?;
            let opts = dialog.GetOptions()?;
            dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
            dialog.SetTitle(&HSTRING::from("저장 폴더 선택"))?;

            if let Some(dir) = initial_dir.as_deref().filter(|d| !d.trim().is_empty()) {
                if Path::new(dir).exists() {
                    let wide = HSTRING::from(dir);
                    if let Ok(item) =
                        SHCreateItemFromParsingName::<PCWSTR, _, IShellItem>(PCWSTR(wide.as_ptr()), None)
                    {
                        let _ = dialog.SetFolder(&item);
                    }
                }
            }

            if dialog.Show(None).is_err() {
                return Ok(None);
            }
            let item = dialog.GetResult()?;
            let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0 as *const _));
            Ok(path)
        })();
        CoUninitialize();
        result.ok().flatten()
    })
    .join()
    .ok()
    .flatten()
}

/// Windows 시작 시 자동 실행 레지스트리 조회
pub fn is_autostart_enabled() -> bool {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(key) = hkcu.open_subkey_with_flags(RUN_REG_PATH, KEY_READ) {
        let val: Result<String, _> = key.get_value(APP_NAME);
        return val.is_ok();
    }
    false
}

/// Windows 시작 시 자동 실행 레지스트리 등록/해제 (--autostart 플래그로 조용히 트레이 시작)
pub fn set_autostart(enabled: bool) -> Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu.create_subkey(RUN_REG_PATH)?;
    if enabled {
        let exe_path = std::env::current_exe()?;
        let cmd = format!("\"{}\" --autostart", exe_path.display());
        key.set_value(APP_NAME, &cmd)?;
    } else {
        let _ = key.delete_value(APP_NAME);
    }
    Ok(())
}
