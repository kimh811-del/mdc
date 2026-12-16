use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Ko,
    En,
}

/// Windows OS 표시 언어 감지: 한국어(PRIMARYLANGID == 0x12)면 Ko, 그 외 모두 En
pub fn detect_os_lang() -> Lang {
    let lang_id = unsafe { GetUserDefaultUILanguage() };
    let primary_lang = lang_id & 0x03FF;
    if primary_lang == 0x12 {
        Lang::Ko
    } else {
        Lang::En
    }
}

pub fn resolve_lang(setting: &str) -> Lang {
    match setting {
        "ko" => Lang::Ko,
        "en" => Lang::En,
        _ => detect_os_lang(),
    }
}

pub fn lang_code(lang: Lang) -> &'static str {
    match lang {
        Lang::Ko => "ko",
        Lang::En => "en",
    }
}

pub fn text(lang: Lang, ko: &'static str, en: &'static str) -> &'static str {
    match lang {
        Lang::Ko => ko,
        Lang::En => en,
    }
}
