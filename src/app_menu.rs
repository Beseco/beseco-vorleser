//! Fenster und Menüs: Menüleiste, Kontextmenü, Stimmen- und Tempo-Menüs.

use super::*;

impl App {
    pub(super) fn fill_window(&self) {
        settings::set_voices(&self.voice_items(), self.current_voice());
        window::set_topmost(self.cfg.always_on_top);
        self.sync_window();
    }

    /// Gleicht das Fenster mit den Einstellungen ab (z. B. nach Änderung über das Menü).
    pub(super) fn sync_window(&self) {
        let voice = self.current_voice().map_or(String::new(), |i| {
            short_voice_name(&self.tts.voices()[i].name)
        });
        window::set_voice(&voice);
        window::set_speed(&speed_label(self.cfg.rate));
        window::set_playback(self.state != State::Idle, self.state == State::Paused);
        self.refresh_menu_bar();
    }

    pub(super) fn refresh_menu_bar(&self) {
        window::set_menu_bar(self.build_menu_bar());
    }

    /// `selection`: `None` lässt den Eintrag für markierten Text weg (Menü am Symbol),
    /// sonst gibt der Wert an, ob eine Markierung gefunden wurde.
    pub(super) fn build_menu(&self, selection: Option<bool>) -> HMENU {
        unsafe {
            let menu = CreatePopupMenu().unwrap_or_default();
            let active = self.state != State::Idle;
            if let Some(version) = update::newer_version() {
                let label = t("app.download_new_version").replace("{}", &version);
                item(menu, CMD_UPDATE, &label, true, false);
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
            item(menu, CMD_OPEN, t("app.open_vorleser"), true, false);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            if let Some(found) = selection {
                item(
                    menu,
                    CMD_READ_SELECTION,
                    t("app.read_selected_text"),
                    found,
                    false,
                );
            }
            item(
                menu,
                CMD_READ_CLIPBOARD,
                t("app.read_clipboard"),
                true,
                false,
            );
            let ocr = format!(
                "{}\t{}",
                t("app.read_screen"),
                i18n::hotkey(&self.cfg.hotkey_ocr)
            );
            item(menu, CMD_SCREEN_OCR, &ocr, true, false);
            let pause = if self.state == State::Paused {
                t("app.resume")
            } else {
                t("app.pause")
            };
            item(
                menu,
                CMD_PAUSE,
                &format!("{pause}\t{}", i18n::hotkey(&self.cfg.hotkey_pause)),
                active,
                false,
            );
            item(menu, CMD_STOP, t("app.stop"), active, false);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

            let voices = self.build_voice_menu(0);
            let _ = AppendMenuW(
                menu,
                MF_POPUP,
                voices.0 as usize,
                &HSTRING::from(t("app.voice")),
            );
            let rates = self.build_rate_menu(0);
            let _ = AppendMenuW(
                menu,
                MF_POPUP,
                rates.0 as usize,
                &HSTRING::from(t("app.speed")),
            );
            if self.cfg.assistant {
                append_history_menu(menu, 0);
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            // Alles Einstellbare (Autostart, KI-Stimmen, …) steht in den Einstellungen.
            item(menu, CMD_SETTINGS, t("app.settings"), true, false);
            item(menu, CMD_ABOUT, t("app.about_vorleser"), true, false);
            item(menu, CMD_QUIT, t("app.exit"), true, false);
            menu
        }
    }

    /// Geschwindigkeiten als Auswahlliste; `base` wird zu jeder Befehlsnummer addiert.
    pub(super) fn build_rate_menu(&self, base: u32) -> HMENU {
        unsafe {
            let rates = CreatePopupMenu().unwrap_or_default();
            for (i, (rate, key)) in RATES.iter().enumerate() {
                let id = base + CMD_RATE + i as u32;
                item(rates, id, t(key), true, false);
                if *rate == self.cfg.rate {
                    let last = base + CMD_RATE + RATES.len() as u32;
                    let _ = CheckMenuRadioItem(rates, base + CMD_RATE, last, id, MF_BYCOMMAND.0);
                }
            }
            rates
        }
    }

    /// Die Menüleiste des Fensters. Ihre Befehle tragen [`window::MENU_BASE`] als Aufschlag.
    pub(super) fn build_menu_bar(&self) -> HMENU {
        let base = window::MENU_BASE;
        let active = self.state != State::Idle;
        unsafe {
            let bar = CreateMenu().unwrap_or_default();
            let popup = |title: &str, menu: HMENU| {
                let _ = AppendMenuW(bar, MF_POPUP, menu.0 as usize, &HSTRING::from(title));
            };
            let separator = |menu: HMENU| {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            };

            let file = CreatePopupMenu().unwrap_or_default();
            item(file, base + CMD_OPEN_FILE, t("menu.open"), true, false);
            let paths = if self.cfg.remember_text {
                reading::recent()
            } else {
                Vec::new()
            };
            let recent = recent_menu(base, &paths);
            let _ = AppendMenuW(
                file,
                MF_POPUP,
                recent.0 as usize,
                &HSTRING::from(t("recent.menu")),
            );
            let saving = PENDING_WAV.with(|cell| cell.borrow().is_some());
            item(
                file,
                base + CMD_SAVE_WAV,
                t("menu.save_wav"),
                !saving,
                false,
            );
            item(
                file,
                base + CMD_EXPORT_CHAPTERS,
                t("menu.export_chapters"),
                !saving && !self.chapters.is_empty(),
                false,
            );
            separator(file);
            item(
                file,
                base + CMD_CLOSE_WINDOW,
                t("menu.close_window"),
                true,
                false,
            );
            item(file, base + CMD_QUIT, t("menu.exit"), true, false);
            popup(t("menu.file"), file);

            let edit = CreatePopupMenu().unwrap_or_default();
            item(edit, base + CMD_UNDO, t("menu.undo"), true, false);
            separator(edit);
            item(edit, base + CMD_CUT, t("menu.cut"), true, false);
            item(edit, base + CMD_COPY, t("menu.copy"), true, false);
            item(edit, base + CMD_PASTE, t("menu.paste"), true, false);
            item(
                edit,
                base + CMD_SELECT_ALL,
                t("menu.select_all"),
                true,
                false,
            );
            separator(edit);
            item(edit, base + CMD_CLEAN, t("menu.clean"), true, false);
            item(edit, base + CMD_CLEAR, t("menu.clear"), true, false);
            popup(t("menu.edit"), edit);

            let playback = CreatePopupMenu().unwrap_or_default();
            item(
                playback,
                base + CMD_READ_WINDOW,
                t("menu.read"),
                true,
                false,
            );
            let pause = if self.state == State::Paused {
                t("menu.resume")
            } else {
                t("menu.pause")
            };
            item(playback, base + CMD_PAUSE, pause, active, false);
            item(playback, base + CMD_STOP, t("menu.stop"), active, false);
            separator(playback);
            item(
                playback,
                base + CMD_PREV,
                t("menu.prev_sentence"),
                true,
                false,
            );
            item(
                playback,
                base + CMD_NEXT,
                t("menu.next_sentence"),
                true,
                false,
            );
            separator(playback);
            item(
                playback,
                base + CMD_READ_CLIPBOARD,
                t("menu.read_clipboard"),
                true,
                false,
            );
            let ocr = format!(
                "{}\t{}",
                t("menu.read_screen"),
                i18n::hotkey(&self.cfg.hotkey_ocr)
            );
            item(playback, base + CMD_SCREEN_OCR, &ocr, true, false);
            separator(playback);
            let voice = self.build_voice_menu(base);
            separator(voice);
            item(
                voice,
                base + CMD_AI_VOICES,
                t("menu.ai_voices"),
                true,
                false,
            );
            let _ = AppendMenuW(
                playback,
                MF_POPUP,
                voice.0 as usize,
                &HSTRING::from(t("menu.voice")),
            );
            let rates = self.build_rate_menu(base);
            let _ = AppendMenuW(
                playback,
                MF_POPUP,
                rates.0 as usize,
                &HSTRING::from(t("menu.speed")),
            );
            popup(t("menu.playback"), playback);

            let goto = CreatePopupMenu().unwrap_or_default();
            let has_chapters = !self.chapters.is_empty();
            item(
                goto,
                base + CMD_NEXT_CHAPTER,
                t("menu.next_chapter"),
                has_chapters,
                false,
            );
            item(
                goto,
                base + CMD_PREV_CHAPTER,
                t("menu.prev_chapter"),
                has_chapters,
                false,
            );
            separator(goto);
            if has_chapters {
                for (i, chapter) in self.chapters.iter().enumerate() {
                    item(
                        goto,
                        base + CMD_CHAPTER + i as u32,
                        &chapter_label(chapter),
                        true,
                        false,
                    );
                }
            } else {
                item(goto, 0, t("menu.no_chapters"), false, false);
            }
            separator(goto);
            // Lesezeichen gibt es nur für geöffnete Dateien; sie stehen in der Reihenfolge im Text.
            item(
                goto,
                base + CMD_BOOKMARK_ADD,
                t("menu.bookmark_add"),
                self.doc.is_some(),
                false,
            );
            let bookmarks = self.doc.as_ref().map_or(&[][..], |doc| &doc.bookmarks[..]);
            for i in reading::bookmark_order(bookmarks) {
                item(
                    goto,
                    base + CMD_BOOKMARK + i as u32,
                    &reading::label(&bookmarks[i]),
                    true,
                    false,
                );
            }
            item(
                goto,
                base + CMD_BOOKMARK_CLEAR,
                t("menu.bookmarks_clear"),
                !bookmarks.is_empty(),
                false,
            );
            popup(t("menu.goto"), goto);

            // Nur Befehle; Mikrofon, Füllwörter und die KI selbst stehen in den Einstellungen.
            if self.cfg.assistant {
                let assistant = CreatePopupMenu().unwrap_or_default();
                let busy = AI_BUSY.load(Ordering::Relaxed);
                // Ohne eingerichtete KI bleiben deren Befehle grau; Diktieren geht immer.
                let ready = self.provider().is_ready();
                let dictating = self.dictation.is_some();
                item(
                    assistant,
                    base + CMD_DICTATE,
                    if dictating {
                        t("menu.dictate_stop")
                    } else {
                        t("menu.dictate")
                    },
                    true,
                    dictating,
                );
                item(
                    assistant,
                    base + CMD_CORRECT,
                    t("menu.correct"),
                    ready && !busy,
                    false,
                );
                let corrections = CreatePopupMenu().unwrap_or_default();
                let current = ai::Correction::from_code(&self.cfg.correction_mode);
                for (i, mode) in ai::Correction::ALL.iter().enumerate() {
                    let id = base + CMD_CORRECTION_MODE + i as u32;
                    item(corrections, id, correction_label(*mode), ready, false);
                    if *mode == current {
                        let _ = CheckMenuRadioItem(corrections, id, id, id, MF_BYCOMMAND.0);
                    }
                }
                let _ = AppendMenuW(
                    assistant,
                    MF_POPUP,
                    corrections.0 as usize,
                    &HSTRING::from(t("menu.correction_mode")),
                );
                append_history_menu(assistant, base);
                separator(assistant);
                item(
                    assistant,
                    base + CMD_SUMMARIZE,
                    t("menu.summarize"),
                    ready && !busy,
                    false,
                );
                let modes = CreatePopupMenu().unwrap_or_default();
                let current = ai::Summary::from_code(&self.cfg.summary_mode);
                for (i, mode) in ai::Summary::ALL.iter().enumerate() {
                    let id = base + CMD_SUMMARY_MODE + i as u32;
                    item(modes, id, summary_label(*mode), ready, false);
                    if *mode == current {
                        let _ = CheckMenuRadioItem(modes, id, id, id, MF_BYCOMMAND.0);
                    }
                }
                let _ = AppendMenuW(
                    assistant,
                    MF_POPUP,
                    modes.0 as usize,
                    &HSTRING::from(t("menu.summary_mode")),
                );
                item(
                    assistant,
                    base + CMD_READ_RESULT,
                    t("menu.read_result"),
                    ready,
                    false,
                );
                separator(assistant);
                let transcribing = TRANSCRIBING.load(Ordering::Relaxed);
                item(
                    assistant,
                    base + CMD_TRANSCRIBE,
                    if transcribing {
                        t("menu.transcribe_cancel")
                    } else {
                        t("menu.transcribe")
                    },
                    true,
                    false,
                );
                separator(assistant);
                item(
                    assistant,
                    base + CMD_AI_SETTINGS,
                    t("menu.ai_settings"),
                    true,
                    false,
                );
                popup(t("menu.assistant"), assistant);
            }

            let tools = CreatePopupMenu().unwrap_or_default();
            item(
                tools,
                base + CMD_TOPMOST,
                t("menu.topmost"),
                true,
                self.cfg.always_on_top,
            );
            let languages = CreatePopupMenu().unwrap_or_default();
            item(
                languages,
                base + CMD_LANGUAGE,
                t("menu.language_auto"),
                true,
                false,
            );
            separator(languages);
            let available = i18n::languages();
            for (i, (_, name)) in available.iter().enumerate() {
                item(
                    languages,
                    base + CMD_LANGUAGE + 1 + i as u32,
                    name,
                    true,
                    false,
                );
            }
            let chosen = if self.cfg.language == i18n::AUTO {
                Some(0)
            } else {
                available
                    .iter()
                    .position(|(code, _)| *code == self.cfg.language)
                    .map(|i| i + 1)
            };
            if let Some(index) = chosen {
                let id = base + CMD_LANGUAGE + index as u32;
                let _ = CheckMenuRadioItem(languages, id, id, id, MF_BYCOMMAND.0);
            }
            // "Sprache / Language" bleibt zweisprachig und im Menü, damit man auch aus einer
            // fremden Sprache zurückfindet.
            let own = t("menu.language");
            let title = if own.replace('&', "") == "Language" {
                own.to_string()
            } else {
                format!("{own} / Language")
            };
            let _ = AppendMenuW(tools, MF_POPUP, languages.0 as usize, &HSTRING::from(title));
            separator(tools);
            item(tools, base + CMD_SETTINGS, t("menu.settings"), true, false);
            popup(t("menu.tools"), tools);

            let help = CreatePopupMenu().unwrap_or_default();
            item(
                help,
                base + CMD_GUIDE_SHOW,
                t("menu.guide_show"),
                true,
                false,
            );
            item(
                help,
                base + CMD_GUIDE_READ,
                t("menu.guide_read"),
                true,
                false,
            );
            separator(help);
            item(help, base + CMD_MANUAL, t("menu.manual"), true, false);
            item(
                help,
                base + CMD_CHECK_UPDATE,
                t("menu.check_update"),
                true,
                false,
            );
            item(help, base + CMD_REPORT, t("menu.report"), true, false);
            separator(help);
            item(help, base + CMD_ABOUT, t("menu.about"), true, false);
            popup(t("menu.help"), help);
            bar
        }
    }

    /// Ein Untermenü je Sprache; bei nur einer Sprache eine einfache Liste.
    /// `base` wird zu jeder Befehlsnummer addiert.
    pub(super) fn build_voice_menu(&self, base: u32) -> HMENU {
        let voices = self.tts.voices();
        let current = self.current_voice();
        let groups = self.voice_groups();
        unsafe {
            let menu = CreatePopupMenu().unwrap_or_default();
            let flat = groups.len() == 1;
            for (language, indices) in &groups {
                let target = if flat {
                    menu
                } else {
                    CreatePopupMenu().unwrap_or_default()
                };
                let mut holds_current = false;
                for &i in indices {
                    let voice = &voices[i];
                    let id = base + CMD_VOICE + i as u32;
                    // Der Zusatz " - German (Germany)" wiederholt nur den Namen der Gruppe.
                    let name = voice.name.split(" - ").next().unwrap_or(&voice.name);
                    item(
                        target,
                        id,
                        if flat { &voice.name } else { name },
                        true,
                        false,
                    );
                    if current == Some(i) {
                        let _ = CheckMenuRadioItem(target, id, id, id, MF_BYCOMMAND.0);
                        holds_current = true;
                    }
                }
                if !flat {
                    let flags = if holds_current {
                        MF_POPUP | MF_CHECKED
                    } else {
                        MF_POPUP
                    };
                    let _ = AppendMenuW(menu, flags, target.0 as usize, &HSTRING::from(*language));
                }
            }
            menu
        }
    }
}

/// Untermenü „Letzte Diktate“: Anklicken kopiert in die Zwischenablage. `base` wie bei den
/// übrigen Menüs.
pub(super) unsafe fn append_history_menu(menu: HMENU, base: u32) {
    let entries = history::entries();
    let sub = CreatePopupMenu().unwrap_or_default();
    if entries.is_empty() {
        item(sub, 0, t("history.empty"), false, false);
    }
    for (i, entry) in entries.iter().enumerate() {
        item(
            sub,
            base + CMD_HISTORY + i as u32,
            &history::label(entry),
            true,
            false,
        );
    }
    if !entries.is_empty() {
        let _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
        item(
            sub,
            base + CMD_HISTORY_CLEAR,
            t("history.clear"),
            true,
            false,
        );
    }
    let _ = AppendMenuW(
        menu,
        MF_POPUP,
        sub.0 as usize,
        &HSTRING::from(t("history.menu")),
    );
}

pub(super) unsafe fn recent_menu(base: u32, paths: &[String]) -> HMENU {
    let recent = CreatePopupMenu().unwrap_or_default();
    if paths.is_empty() {
        item(recent, 0, t("recent.empty"), false, false);
    } else {
        for (i, path) in paths.iter().enumerate() {
            let file_path = std::path::Path::new(path);
            let name = file_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(path);
            let folder = file_path.parent().and_then(|p| p.to_str()).unwrap_or("");
            let label = format!("{name}    {folder}").replace('&', "&&");
            item(recent, base + CMD_RECENT + i as u32, &label, true, false);
        }
        let _ = AppendMenuW(recent, MF_SEPARATOR, 0, PCWSTR::null());
        item(
            recent,
            base + CMD_RECENT_CLEAR,
            t("recent.clear"),
            true,
            false,
        );
    }
    recent
}

pub(super) unsafe fn item(menu: HMENU, id: u32, text: &str, enabled: bool, checked: bool) {
    let mut flags = MF_STRING;
    if !enabled {
        flags |= MF_GRAYED;
    }
    if checked {
        flags |= MF_CHECKED;
    }
    let _ = AppendMenuW(
        menu,
        flags as MENU_ITEM_FLAGS,
        id as usize,
        &HSTRING::from(text),
    );
}

/// Zeigt das Menü an der Mausposition. `selection` wie bei [`App::build_menu`], aber mit dem Text.
pub(super) fn show_menu(hwnd: HWND, selection: Option<Option<String>>) {
    if MENU_OPEN.swap(true, Ordering::Relaxed) {
        return;
    }
    let found = selection.as_ref().map(|s| s.is_some());
    let Some(menu) = with_app(|app| app.build_menu(found)) else {
        MENU_OPEN.store(false, Ordering::Relaxed);
        return;
    };
    // Das Menü läuft in einer eigenen Nachrichtenschleife; der App-Zustand ist dabei nicht ausgeliehen.
    let cmd = tray::popup(hwnd, menu);
    MENU_OPEN.store(false, Ordering::Relaxed);
    unsafe {
        let _ = DestroyMenu(menu);
    }
    if cmd != 0 {
        run(cmd, selection.flatten());
    }
}

/// Menü mit "Markierten Text vorlesen" an der Mausposition (Tastenkombination oder Mausauslöser).
pub(super) fn show_selection_menu(hwnd: HWND) {
    if MENU_OPEN.load(Ordering::Relaxed) {
        return;
    }
    // Vor dem Öffnen lesen: Das Menü nimmt der Anwendung den Fokus.
    let text = selection::selected_text();
    show_menu(hwnd, Some(text));
}
