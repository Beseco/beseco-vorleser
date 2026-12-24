//! Befehle, Tastenkombinationen und Aktionen der Leisten: verteilt alles an die Programmteile.

use super::*;

impl App {
    pub(super) fn command(&mut self, cmd: u32, selection: Option<String>) {
        match cmd {
            CMD_READ_SELECTION => self.speak(selection, t("app.no_text_selected")),
            CMD_READ_CLIPBOARD => self.speak(
                selection::clipboard_text(),
                t("app.clipboard_contains_no_text"),
            ),
            CMD_PAUSE => self.toggle_pause(),
            CMD_STOP => self.stop(),
            CMD_OPEN => window::show(),
            CMD_UPDATE => open_url(update::RELEASES_URL),
            CMD_READ_WINDOW => self.speak_window(),
            CMD_READ_RESULT => self.speak_pane(window::Pane::Result),
            // Vor `CMD_LANGUAGE` prüfen: Das fängt sonst alles ab 3000.
            _ if (CMD_HISTORY..CMD_HISTORY + history::LIMIT as u32).contains(&cmd) => {
                self.copy_history((cmd - CMD_HISTORY) as usize);
            }
            CMD_HISTORY_CLEAR => {
                history::clear();
                self.refresh_menu_bar();
            }
            _ if (CMD_CORRECTION_MODE..CMD_CORRECTION_MODE + 4).contains(&cmd) => {
                if let Some(mode) = ai::Correction::ALL.get((cmd - CMD_CORRECTION_MODE) as usize) {
                    self.set_correction_mode(*mode);
                }
            }
            _ if (CMD_SUMMARY_MODE..CMD_SUMMARY_MODE + 3).contains(&cmd) => {
                if let Some(mode) = ai::Summary::ALL.get((cmd - CMD_SUMMARY_MODE) as usize) {
                    self.set_summary_mode(*mode);
                }
            }
            CMD_NEXT_CHAPTER => self.step_chapter(true),
            CMD_PREV_CHAPTER => self.step_chapter(false),
            // Ebenfalls vor `CMD_LANGUAGE`.
            _ if (CMD_CHAPTER..CMD_CHAPTER + CHAPTER_LIMIT as u32).contains(&cmd) => {
                self.goto_chapter((cmd - CMD_CHAPTER) as usize);
            }
            CMD_BOOKMARK_ADD => self.add_bookmark(),
            CMD_BOOKMARK_CLEAR => self.clear_bookmarks(),
            _ if (CMD_BOOKMARK..CMD_BOOKMARK + reading::BOOKMARK_LIMIT as u32).contains(&cmd) => {
                self.goto_bookmark((cmd - CMD_BOOKMARK) as usize);
            }
            CMD_GUIDE_SHOW => self.show_guide(false),
            CMD_GUIDE_READ => self.show_guide(true),
            CMD_PREV => self.navigate(false),
            CMD_NEXT => self.navigate(true),
            CMD_TOPMOST => self.set_topmost(!self.cfg.always_on_top),
            CMD_CLEAN => {
                if let Some(text) = window::source().map(|s| String::from_utf16_lossy(&s.content)) {
                    self.stop();
                    window::set_text(&to_crlf(&textprep::clean(&text)));
                }
            }
            _ if cmd >= CMD_LANGUAGE => {
                let index = (cmd - CMD_LANGUAGE) as usize;
                let code = if index == 0 {
                    Some(i18n::AUTO)
                } else {
                    i18n::languages().get(index - 1).map(|(code, _)| *code)
                };
                if let Some(code) = code {
                    self.set_language(code);
                }
            }
            _ if cmd >= CMD_VOICE => self.select_voice((cmd - CMD_VOICE) as usize),
            _ if cmd >= CMD_RATE => self.select_rate((cmd - CMD_RATE) as usize),
            _ => {}
        }
    }
}

/// Führt einen Befehl aus Tray-Menü, Menüleiste oder Tastenkürzel aus. Befehle, die eigene
/// Fenster oder Dialoge öffnen, laufen außerhalb von `with_app`.
pub(super) fn run(cmd: u32, selection: Option<String>) {
    match cmd {
        CMD_QUIT => {
            if let Some(hwnd) = with_app(|app| app.hwnd) {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
        CMD_ABOUT => show_about(),
        CMD_AI_VOICES => open_ai_voices(),
        CMD_SETTINGS => open_settings(settings::Page::Reading),
        CMD_RECENT_CLEAR => forget_recent(None),
        _ if (CMD_RECENT..CMD_RECENT + reading::RECENT_LIMIT as u32).contains(&cmd) => {
            if with_app(|app| app.cfg.remember_text) != Some(true) {
                return;
            }
            if let Some(path) = reading::recent()
                .into_iter()
                .nth((cmd - CMD_RECENT) as usize)
            {
                if matches!(std::path::Path::new(&path).try_exists(), Ok(false)) {
                    forget_recent(Some(&path));
                    let message = HSTRING::from(t("recent.missing").replace("{}", &path));
                    unsafe {
                        MessageBoxW(window::visible(), &message, APP_NAME, MB_ICONWARNING);
                    }
                } else {
                    load_file(path);
                }
            }
        }
        CMD_OPEN_FILE => open_file(),
        CMD_SAVE_WAV => {
            if PENDING_WAV.with(|cell| cell.borrow().is_none()) {
                save_audio();
            }
        }
        CMD_EXPORT_CHAPTERS => {
            if PENDING_WAV.with(|cell| cell.borrow().is_none()) {
                export_chapters();
            }
        }
        CMD_CLOSE_WINDOW => window::hide(),
        CMD_UNDO => window::edit(window::Edit::Undo),
        CMD_CUT => window::edit(window::Edit::Cut),
        CMD_COPY => window::edit(window::Edit::Copy),
        CMD_PASTE => window::edit(window::Edit::Paste),
        CMD_SELECT_ALL => window::edit(window::Edit::SelectAll),
        CMD_CLEAR => {
            with_app(|app| {
                app.stop();
                app.leave_doc();
            });
            window::edit(window::Edit::Clear);
        }
        CMD_MANUAL => open_url(if i18n::current() == "de" {
            MANUAL_URL
        } else {
            MANUAL_URL_EN
        }),
        CMD_REPORT => open_url(REPORT_URL),
        CMD_CHECK_UPDATE => check_update_now(),
        CMD_SCREEN_OCR => screen_ocr(),
        CMD_AI_SETTINGS => open_ai_settings(),
        CMD_TRANSCRIBE => {
            if TRANSCRIBING.load(Ordering::Relaxed) {
                TRANSCRIBE_CANCEL.store(true, Ordering::Relaxed);
            } else if let Some(path) = choose_recording() {
                transcribe(path);
            }
        }
        CMD_SUMMARIZE | CMD_CORRECT if AI_BUSY.load(Ordering::Relaxed) => {
            AI_CANCEL.store(true, Ordering::Relaxed)
        }
        CMD_SUMMARIZE => {
            if with_app(App::summarize) == Some(false) {
                open_ai_setup();
            }
        }
        CMD_CORRECT => {
            if with_app(App::correct) == Some(false) {
                open_ai_setup();
            }
        }
        CMD_DICTATE => {
            if with_app(App::toggle_dictation) == Some(false) {
                open_dict_setup();
            }
        }
        _ => {
            with_app(|app| app.command(cmd, selection));
        }
    }
}

/// Startet die Auswahl eines Bildschirmausschnitts; der Text darin wird erkannt und vorgelesen.
pub(super) fn screen_ocr() {
    if !snip::is_open() {
        snip::start(on_snip);
    }
}

pub(super) fn on_snip(selection: Option<snip::Selection>) {
    let (Some((bgra, width, height)), Some(hwnd)) =
        (selection, with_app(|app| app.hwnd.0 as isize))
    else {
        return;
    };
    std::thread::spawn(move || {
        ocr::init_thread();
        *RECOGNIZED.lock().unwrap() = Some(ocr::pixels(&bgra, width, height));
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd as *mut _)),
                WM_OCR_DONE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    });
}

pub(super) fn on_ocr_done() {
    let result = RECOGNIZED.lock().unwrap().take();
    with_app(|app| match result {
        Some(Ok(text)) if !text.trim().is_empty() => app.speak(Some(text.trim().to_string()), ""),
        Some(Err(error)) => tray::balloon(app.hwnd, APP_NAME_TEXT, &error),
        _ => tray::balloon(app.hwnd, APP_NAME_TEXT, t("app.no_text_recognized")),
    });
}

/// Kurzer Name für die Anzeige unten im Fenster: „Microsoft Hedda Desktop - German“ → „Hedda“,
/// „Thorsten HD (KI-Stimme)“ → „Thorsten HD“.
pub(super) fn short_voice_name(name: &str) -> String {
    let name = name.split(" - ").next().unwrap_or(name);
    let name = name.split(" (").next().unwrap_or(name);
    let name = name.strip_prefix("Microsoft ").unwrap_or(name);
    name.strip_suffix(" Desktop")
        .unwrap_or(name)
        .trim()
        .to_string()
}

/// Geschwindigkeit als Faktor, z. B. „1,2×“. Bei SAPI verdreifacht +10 das Tempo ungefähr.
pub(super) fn speed_label(rate: i32) -> String {
    format!("{:.1}×", 3f32.powf(rate as f32 / 10.0)).replace('.', t("number.decimal"))
}

/// Stimme oder Geschwindigkeit unten im Fenster: Menü über der Schaltfläche.
pub(super) fn choose_from_bar(id: u32) {
    use windows::Win32::UI::WindowsAndMessaging::{
        TrackPopupMenu, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
    };
    let Some(anchor) = window::anchor(id) else {
        return;
    };
    let Some(menu) = with_app(|app| unsafe {
        if id == window::ID_VOICE {
            app.build_voice_menu(0)
        } else {
            let menu = CreatePopupMenu().unwrap_or_default();
            for (i, (rate, key)) in RATES.iter().enumerate() {
                let label = format!("{}\t{}", speed_label(*rate), t(key));
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    (CMD_RATE + i as u32) as usize,
                    &HSTRING::from(label),
                );
            }
            let id = CMD_RATE + app.rate_index() as u32;
            let _ = CheckMenuRadioItem(menu, id, id, id, MF_BYCOMMAND.0);
            menu
        }
    }) else {
        return;
    };
    let Some(owner) = window::visible() else {
        return;
    };
    let cmd = unsafe {
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN | TPM_LEFTALIGN;
        let chosen = TrackPopupMenu(menu, flags, anchor.left, anchor.top - 4, None, owner, None);
        let _ = DestroyMenu(menu);
        chosen.0 as u32
    };
    if cmd != 0 {
        run(cmd, None);
    }
}

/// Markierten Text vorlesen (Strg+Alt+V, sprechender Kopf der Mini-Pille), ohne Markierung den Text
/// aus der Zwischenablage (ab sechs Wörtern); während des Vorlesens hört es auf.
pub(super) fn read_selection() {
    if with_app(|app| app.state != State::Idle) == Some(true) {
        with_app(App::stop);
    } else {
        // Die Markierung wird außerhalb von `with_app` ermittelt, weil das bis zu
        // einer Sekunde dauern kann und dabei Nachrichten eintreffen können.
        let text = selection::selected_or_clipboard_text();
        let hint = if text.is_none() && typing::foreground_is_elevated() {
            t("app.elevated_window")
        } else {
            t("app.no_text_selected")
        };
        with_app(|app| app.speak(text, hint));
    }
}

/// Klick in der Mini-Pille.
pub(super) fn on_pill_action(action: minipill::Action) {
    match action {
        minipill::Action::Dictate => dictate_anywhere(),
        minipill::Action::Read => read_selection(),
        minipill::Action::OpenWindow => window::show(),
        minipill::Action::History(index) => {
            with_app(|app| app.copy_history(index));
        }
        minipill::Action::ClearHistory => {
            history::clear();
            with_app(|app| app.refresh_menu_bar());
        }
        minipill::Action::Moved(x, y) => {
            with_app(|app| {
                app.cfg.pill_position = format!("{x},{y}");
                app.cfg.save();
            });
        }
        minipill::Action::ResetPosition => {
            with_app(|app| {
                app.cfg.pill_position.clear();
                app.cfg.save();
                app.update_pill();
            });
        }
        minipill::Action::Hide => {
            with_app(|app| {
                app.cfg.close_to_pill = false;
                app.cfg.save();
                app.update_pill();
                app.refresh_menu_bar();
            });
        }
    }
}

/// Klick im Mini-Player.
pub(super) fn on_player_action(action: player::Action) {
    with_app(|app| match action {
        player::Action::Prev => app.navigate(false),
        player::Action::Next => app.navigate(true),
        player::Action::PlayPause => app.toggle_pause(),
        player::Action::Rate(index) => app.select_rate(index),
        player::Action::Stop => app.stop(),
        player::Action::OpenWindow => {
            window::show();
            app.update_player();
        }
    });
}

/// Befehle aus dem Fenster (Schaltflächen, Auswahllisten, Menüleiste und Tastenkürzel).
pub(super) fn on_window_command(id: u32, code: u32) {
    if id >= window::MENU_BASE {
        run(id - window::MENU_BASE, None);
        return;
    }
    match (id, code) {
        (window::ID_READ, window::CLICKED) => {
            with_app(App::speak_window);
        }
        (window::ID_PAUSE, window::CLICKED) => {
            with_app(App::toggle_pause);
        }
        (window::ID_STOP, window::CLICKED) => {
            with_app(App::stop);
        }
        (window::ID_SETUP_AI, window::CLICKED) => open_ai_setup(),
        (window::ID_VISIBILITY, _) => {
            with_app(|app| {
                app.update_pill();
                app.update_player();
            });
        }
        (window::ID_VOICE, window::CLICKED) => choose_from_bar(window::ID_VOICE),
        (window::ID_SPEED, window::CLICKED) => choose_from_bar(window::ID_SPEED),
        (window::ID_SUMMARIZE, window::CLICKED) => run(CMD_SUMMARIZE, None),
        (window::ID_DICTATE, window::CLICKED) => run(CMD_DICTATE, None),
        (window::ID_CORRECT, window::CLICKED) => run(CMD_CORRECT, None),
        (window::ID_CORRECTION_MODE, window::SELECTED) => {
            if let Some(mode) =
                window::selected_correction_mode().and_then(|i| ai::Correction::ALL.get(i))
            {
                with_app(|app| app.set_correction_mode(*mode));
            }
        }
        (window::ID_READ_RESULT, window::CLICKED) => run(CMD_READ_RESULT, None),
        (window::ID_SUMMARY_MODE, window::SELECTED) => {
            if let Some(mode) =
                window::selected_summary_mode().and_then(|i| ai::Summary::ALL.get(i))
            {
                with_app(|app| app.set_summary_mode(*mode));
            }
        }
        (window::ID_PREV, window::CLICKED) => {
            with_app(|app| app.navigate(false));
        }
        (window::ID_NEXT, window::CLICKED) => {
            with_app(|app| app.navigate(true));
        }
        _ => {}
    }
}

pub(super) fn on_hotkey(hwnd: HWND, id: i32) {
    match id {
        HOTKEY_READ => read_selection(),
        HOTKEY_PAUSE => {
            with_app(App::toggle_pause);
        }
        HOTKEY_MENU => show_selection_menu(hwnd),
        HOTKEY_OCR => screen_ocr(),
        HOTKEY_DICTATE => dictate_anywhere(),
        HOTKEY_FASTER => {
            with_app(|app| app.nudge_rate(1));
        }
        HOTKEY_SLOWER => {
            with_app(|app| app.nudge_rate(-1));
        }
        HOTKEY_LOUDER => {
            with_app(|app| app.nudge_volume(10));
        }
        HOTKEY_QUIETER => {
            with_app(|app| app.nudge_volume(-10));
        }
        _ => {}
    }
}
