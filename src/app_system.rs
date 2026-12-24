//! Einstellungen, Autostart und Updates.

use super::*;

pub(super) fn autostart_enabled() -> bool {
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_VALUE,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        ) == ERROR_SUCCESS
    }
}

/// Der eingetragene Befehl des Autostarts, falls vorhanden.
pub(super) fn autostart_command() -> Option<String> {
    let mut buffer = [0u16; 1024];
    let mut size = (buffer.len() * 2) as u32;
    unsafe {
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_VALUE,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr() as *mut _),
            Some(&mut size),
        );
        if status != ERROR_SUCCESS {
            return None;
        }
    }
    let len = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..len]))
}

pub(super) fn set_autostart(enable: bool) {
    unsafe {
        if !enable {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE);
            return;
        }
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let value = HSTRING::from(format!("\"{}\" {ARG_TRAY}", exe.display()));
        let bytes = (value.len() as u32 + 1) * 2;
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_VALUE,
            REG_SZ.0,
            Some(value.as_ptr() as *const _),
            bytes,
        );
    }
}

/// Fragt GitHub sofort nach einer neueren Version; das Ergebnis kommt als `WM_UPDATE_MANUAL`.
pub(super) fn check_update_now() {
    let Some(hwnd) = with_app(|app| app.hwnd.0 as isize) else {
        return;
    };
    std::thread::spawn(move || {
        let code = match update::check_now() {
            None => 0,
            Some(None) => 1,
            Some(Some(_)) => 2,
        };
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd as *mut _)),
                WM_UPDATE_MANUAL,
                WPARAM(code),
                LPARAM(0),
            );
        }
    });
}

pub(super) fn on_manual_update(code: usize) {
    let owner = window::visible();
    unsafe {
        match (code, update::newer_version()) {
            (2, Some(version)) => {
                let text = HSTRING::from(t("app.update_available").replace("{}", &version));
                if MessageBoxW(owner, &text, APP_NAME, MB_YESNO | MB_ICONQUESTION) == IDYES {
                    open_url(update::RELEASES_URL);
                }
                with_app(|app| app.refresh_menu_bar());
            }
            (1, _) => {
                let text =
                    HSTRING::from(t("app.up_to_date").replace("{}", env!("CARGO_PKG_VERSION")));
                MessageBoxW(owner, &text, APP_NAME, MB_ICONINFORMATION);
            }
            _ => {
                MessageBoxW(
                    owner,
                    &HSTRING::from(t("app.update_check_failed")),
                    APP_NAME,
                    MB_ICONWARNING,
                );
            }
        }
    }
}

pub(super) fn settings_values(
    cfg: &Config,
    provider: ai::Provider,
    autostart: bool,
) -> settings::Values {
    settings::Values {
        volume: cfg.volume,
        auto_language: cfg.auto_language,
        clean_text: cfg.clean_text,
        skip_page_edges: cfg.skip_page_edges,
        page_edges_ai: cfg.page_edges_ai,
        microphone: cfg.microphone.clone(),
        dict_clean_fillers: cfg.dict_clean_fillers,
        dict_auto_correct: cfg.dict_auto_correct,
        correction_mode: cfg.correction_mode.clone(),
        correction_custom: cfg.correction_custom.clone(),
        assistant: cfg.assistant,
        provider,
        hotkey_read: cfg.hotkey_read.clone(),
        hotkey_pause: cfg.hotkey_pause.clone(),
        hotkey_menu: cfg.hotkey_menu.clone(),
        hotkey_ocr: cfg.hotkey_ocr.clone(),
        hotkey_dictate: cfg.hotkey_dictate.clone(),
        hotkey_faster: cfg.hotkey_faster.clone(),
        hotkey_slower: cfg.hotkey_slower.clone(),
        hotkey_louder: cfg.hotkey_louder.clone(),
        hotkey_quieter: cfg.hotkey_quieter.clone(),
        mouse_menu: cfg.mouse_menu.clone(),
        language: cfg.language.clone(),
        theme: cfg.theme.clone(),
        autostart,
        close_to_pill: cfg.close_to_pill,
        remember_text: cfg.remember_text,
        update_check: cfg.update_check,
        proxy: cfg.proxy.clone(),
    }
}

pub(super) fn open_settings(page: settings::Page) {
    let Some((values, items, selected, rate)) = with_app(|app| {
        (
            app.settings(),
            app.voice_items(),
            app.current_voice(),
            app.rate_index(),
        )
    }) else {
        return;
    };
    let voices = settings::Voices {
        items,
        selected,
        rates: RATES.iter().map(|(_, key)| t(key).to_string()).collect(),
        rate,
    };
    let callbacks = settings::Callbacks {
        on_voice: |voice, rate| {
            with_app(|app| {
                if let Some(voice) = voice.filter(|v| Some(*v) != app.current_voice()) {
                    app.select_voice(voice);
                }
                if rate != app.rate_index() {
                    app.select_rate(rate);
                }
            });
        },
        on_sample: || {
            with_app(App::speak_sample);
        },
        on_ai_voices: open_ai_voices,
        on_dict_setup: open_dict_setup,
        on_ai_setup: open_ai_setup,
        on_save: |values| {
            if with_app(|app| app.apply_settings(values)) == Some(true) {
                open_ai_setup();
            }
        },
    };
    settings::open(window::visible(), page, values, voices, callbacks);
}

pub(super) fn open_url(url: &str) {
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(url),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub(super) fn on_update_found() {
    with_app(|app| {
        app.cfg.last_update_check = update::last_check();
        app.cfg.save();
    });
    if let (Some(version), Some(hwnd)) = (update::newer_version(), with_app(|app| app.hwnd)) {
        let text = t("app.version_available_click_here").replace("{}", &version);
        tray::balloon_tagged(hwnd, t("app.new_version"), &text, BALLOON_UPDATE);
    }
}

/// Version und Hersteller. Läuft als eigenes Meldungsfenster, deshalb außerhalb von `with_app`.
pub(super) fn show_about() {
    let body = t("app.reads_selected_text_aloud");
    let text = HSTRING::from(format!("Hedgie {}\n{body}", env!("CARGO_PKG_VERSION")));
    let title = HSTRING::from(t("app.about_vorleser_2"));
    unsafe {
        MessageBoxW(
            window::visible(),
            &text,
            &title,
            MB_ICONINFORMATION | MB_SETFOREGROUND,
        );
    }
}
