//! Diktieren im eigenen Fenster und in anderen Programmen.

use super::*;

/// Wohin ein Diktat schreibt.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum DictTarget {
    /// Ins Textfeld des Vorleser-Fensters.
    Window,
    /// In ein anderes Programm (Fenster als Zahl), per Tastatureingabe.
    Program(isize),
}

/// Klick in der Diktier-Pille.
pub(super) fn on_dictbar_action(action: dictbar::Action) {
    let needs_setup = with_app(|app| match action {
        dictbar::Action::Finish => {
            if app.dictation.is_some() {
                app.dict_skip_correct = true;
                app.toggle_dictation_to(app.dict_target);
            }
            false
        }
        dictbar::Action::Correct => {
            app.correct_dictation();
            false
        }
        dictbar::Action::ReadBack => {
            app.read_back_dictation();
            false
        }
        dictbar::Action::Close => {
            if app.dictation.is_some() {
                app.toggle_dictation_to(app.dict_target);
            }
            app.dict_waiting.clear();
            dictbar::hide();
            app.update_pill();
            false
        }
        dictbar::Action::Poll => {
            if app.flush_dictation() {
                let state = if app.dictation.is_some() {
                    dictbar::State::Listening
                } else {
                    dictbar::State::Finished
                };
                dictbar::set_state(state);
            }
            false
        }
    });
    if needs_setup == Some(true) {
        open_dict_setup();
    }
}

/// Strg+Alt+D: diktiert in das Programm im Vordergrund (oder ins Vorleser-Fenster).
pub(super) fn dictate_anywhere() {
    let foreground = typing::foreground();
    if window::visible() != Some(foreground)
        && with_app(|app| app.dictation.is_none()) == Some(true)
        && typing::foreground_is_elevated()
    {
        // Windows lässt Tastatureingaben in Fenster mit höheren Rechten nicht durch.
        with_app(|app| tray::balloon(app.hwnd, APP_NAME_TEXT, t("app.elevated_window")));
        return;
    }
    let target = if window::visible() == Some(foreground) {
        DictTarget::Window
    } else {
        DictTarget::Program(foreground.0 as isize)
    };
    let needs_setup = with_app(|app| {
        let target = if app.dictation.is_some() {
            app.dict_target
        } else {
            target
        };
        !app.toggle_dictation_to(target)
    });
    if needs_setup == Some(true) {
        open_dict_setup();
    }
}

pub(super) fn open_dict_setup() {
    dictsetup::open(window::visible(), |_| {
        settings::refresh_dictation();
        with_app(|app| app.show_assistant());
    });
}

impl App {
    /// Diktat ins Vorleser-Fenster (F8). `false`, wenn die Spracherkennung erst eingerichtet werden muss.
    pub(super) fn toggle_dictation(&mut self) -> bool {
        self.toggle_dictation_to(DictTarget::Window)
    }

    /// Startet oder beendet das Diktat. `false`, wenn die Spracherkennung erst eingerichtet werden muss.
    pub(super) fn toggle_dictation_to(&mut self, target: DictTarget) -> bool {
        if self.dictation.is_some() {
            // Das Verwerfen beendet die Aufnahme; der letzte Abschnitt wird noch erkannt.
            self.dictation = None;
            window::set_dictating(false, t("assist.dict_finishing"));
            dictbar::set_state(dictbar::State::Writing);
            self.refresh_menu_bar();
            return true;
        }
        let Some(model) = dictation::best_installed() else {
            return false;
        };
        // Sonst nähme das Mikrofon die eigene Sprachausgabe auf.
        self.stop();
        DICT_GOT_TEXT.store(false, Ordering::Relaxed);
        let (sender, segments) = std::sync::mpsc::channel::<Vec<i16>>();
        let recorder = match dictation::Recorder::start(sender, &self.cfg.microphone) {
            Ok(recorder) => recorder,
            Err(error) => {
                unsafe {
                    MessageBoxW(
                        window::visible(),
                        &HSTRING::from(error),
                        APP_NAME,
                        MB_ICONWARNING,
                    );
                }
                return true;
            }
        };
        let hwnd = self.hwnd.0 as isize;
        let language = i18n::current().to_string();
        std::thread::spawn(move || {
            let post = |msg: u32, wparam: usize| unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as *mut _)), msg, WPARAM(wparam), LPARAM(0));
            };
            match dictation::Server::start(model, &language) {
                Ok(server) => {
                    post(WM_DICT_READY, 1);
                    // Läuft, bis die Aufnahme endet und alle Abschnitte erkannt sind.
                    for segment in segments {
                        if segment.is_empty() {
                            post(WM_DICT_READY, 2);
                            continue;
                        }
                        post(WM_DICT_READY, 3);
                        match server.transcribe(&segment) {
                            Ok(text) if !text.is_empty() => {
                                DICT_TEXTS.lock().unwrap().push_back(text);
                                post(WM_DICT_TEXT, 0);
                            }
                            Ok(_) => {}
                            Err(error) => *DICT_ERROR.lock().unwrap() = Some(error),
                        }
                        post(WM_DICT_READY, 1);
                    }
                }
                Err(error) => {
                    *DICT_ERROR.lock().unwrap() = Some(error);
                    post(WM_DICT_READY, 0);
                }
            }
            post(WM_DICT_DONE, 0);
        });
        let program = match target {
            DictTarget::Window => APP_NAME_TEXT.to_string(),
            DictTarget::Program(hwnd) => typing::program_name(HWND(hwnd as *mut _)),
        };
        dictbar::show(
            &program,
            self.provider().is_ready(),
            Some(recorder.level_meter()),
            on_dictbar_action,
        );
        minipill::hide();
        self.dictation = Some(recorder);
        self.dict_target = target;
        self.dict_typed.clear();
        self.dict_waiting.clear();
        self.dict_correct_pending = false;
        self.dict_skip_correct = false;
        self.dict_session.clear();
        self.dict_read_pending = false;
        self.dict_reading_back = false;
        if target == DictTarget::Window {
            window::show();
        }
        window::set_dictating(true, t("assist.dict_preparing"));
        self.refresh_menu_bar();
        true
    }

    pub(super) fn on_dict_ready(&mut self, state: usize) {
        if state != 0 {
            let running = self.dictation.is_some();
            // Nach dem Beenden wird nur noch der letzte Abschnitt geschrieben.
            let bar = match state {
                2 if running => dictbar::State::Silent,
                1 if running => dictbar::State::Listening,
                _ => dictbar::State::Writing,
            };
            dictbar::set_state(bar);
            if running {
                window::set_dictating(
                    true,
                    if state == 2 {
                        t("assist.dict_silent")
                    } else {
                        t("assist.dict_listening")
                    },
                );
            }
            return;
        }
        self.dictation = None;
        let error = DICT_ERROR.lock().unwrap().take().unwrap_or_default();
        window::set_dictating(false, "");
        dictbar::hide();
        unsafe {
            MessageBoxW(
                window::visible(),
                &HSTRING::from(error),
                APP_NAME,
                MB_ICONWARNING,
            );
        }
    }

    pub(super) fn on_dict_text(&mut self) {
        let texts: Vec<String> = DICT_TEXTS.lock().unwrap().drain(..).collect();
        for text in texts {
            let text = if self.cfg.dict_clean_fillers {
                dictation::remove_fillers(&text)
            } else {
                text
            };
            if text.is_empty() {
                continue; // Nur „äh“ gesagt.
            }
            DICT_GOT_TEXT.store(true, Ordering::Relaxed);
            let piece = window::dictated_text(&self.dict_session, &text);
            self.dict_session.push_str(&piece);
            match self.dict_target {
                DictTarget::Window => window::insert_text(&text),
                DictTarget::Program(_) => self.dict_waiting.push(text),
            }
        }
        self.flush_dictation();
    }

    /// Tippt wartenden Text, aber nur ins Zielprogramm: Ist gerade ein anderes Fenster vorn,
    /// wartet er, bis das Zielprogramm wieder vorn ist (nie in ein fremdes Fenster).
    pub(super) fn flush_dictation(&mut self) -> bool {
        let DictTarget::Program(target) = self.dict_target else {
            return true;
        };
        if self.dict_waiting.is_empty() {
            return true;
        }
        if typing::foreground().0 as isize != target {
            dictbar::set_state(dictbar::State::Waiting);
            return false;
        }
        for text in std::mem::take(&mut self.dict_waiting) {
            let piece = window::dictated_text(&self.dict_typed, &text);
            typing::type_text(&piece);
            self.dict_typed.push_str(&piece);
        }
        true
    }

    pub(super) fn on_dict_done(&mut self) {
        if self.dictation.is_some() {
            return; // Ein neues Diktat läuft schon.
        }
        self.show_assistant();
        dictbar::set_state(if self.flush_dictation() {
            dictbar::State::Finished
        } else {
            dictbar::State::Waiting
        });
        if let Some(error) = DICT_ERROR.lock().unwrap().take() {
            tray::balloon(self.hwnd, APP_NAME_TEXT, &error);
        }
        let got_text = DICT_GOT_TEXT.swap(false, Ordering::Relaxed);
        history::add(&self.dict_session);
        self.refresh_menu_bar();
        let skip = std::mem::take(&mut self.dict_skip_correct);
        if std::mem::take(&mut self.dict_read_pending) {
            self.read_back_dictation();
        } else if std::mem::take(&mut self.dict_correct_pending) {
            self.correct_dictation();
        } else if !skip
            && got_text
            && self.dict_target == DictTarget::Window
            && self.cfg.dict_auto_correct
            && self.provider().is_ready()
            && window::text().is_some()
        {
            self.correct();
        }
    }

    /// „Korrigieren“ in der Diktier-Pille. Läuft das Diktat noch, wird es erst beendet, damit der
    /// letzte Abschnitt dabei ist. Im Fenster erscheint die Fassung rechts; in einem anderen
    /// Programm ersetzt sie den eben diktierten Text.
    pub(super) fn correct_dictation(&mut self) {
        if self.dictation.is_some() {
            self.dict_correct_pending = true;
            self.toggle_dictation_to(self.dict_target);
            return;
        }
        if self.dict_target == DictTarget::Window {
            if self.correct() {
                dictbar::set_state(dictbar::State::Correcting);
            }
            return;
        }
        let provider = self.provider();
        if !provider.is_ready()
            || self.dict_typed.trim().is_empty()
            || AI_BUSY.swap(true, Ordering::Relaxed)
        {
            return;
        }
        AI_CORRECTING.store(true, Ordering::Relaxed);
        AI_FOR_PROGRAM.store(true, Ordering::Relaxed);
        dictbar::set_state(dictbar::State::Correcting);
        let text = self.dict_typed.clone();
        let mode = ai::Correction::from_code(&self.cfg.correction_mode);
        let custom = self.cfg.correction_custom.clone();
        let hwnd = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            *AI_RESULT.lock().unwrap() =
                Some(provider.correct(&text, mode, &custom, ai_streamer(hwnd, false)));
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_AI_DONE, WPARAM(0), LPARAM(0));
            }
        });
    }

    /// Ersetzt im anderen Programm den diktierten Text durch die korrigierte Fassung, aber nur,
    /// wenn das Programm noch vorn ist; sonst bleibt der Text unangetastet.
    pub(super) fn replace_in_program(&mut self, corrected: &str) {
        let DictTarget::Program(target) = self.dict_target else {
            return;
        };
        if typing::foreground().0 as isize != target || !self.dict_waiting.is_empty() {
            tray::balloon(self.hwnd, APP_NAME_TEXT, t("dictbar.not_replaced"));
            return;
        }
        let corrected = corrected.trim();
        let leading = self.dict_typed.len() - self.dict_typed.trim_start().len();
        let corrected = format!("{}{corrected}", &self.dict_typed[..leading]);
        typing::backspace(self.dict_typed.chars().count());
        typing::type_text(&corrected);
        history::replace_newest(&self.dict_session, &corrected);
        self.dict_session = corrected.clone();
        self.dict_typed = corrected;
    }

    /// Ein Diktat aus „Letzte Diktate“ in die Zwischenablage legen.
    pub(super) fn copy_history(&mut self, index: usize) {
        let Some(text) = history::get(index) else {
            return;
        };
        let message = if selection::set_clipboard_text(&text) {
            t("history.copied")
        } else {
            t("history.copy_failed")
        };
        tray::balloon(self.hwnd, APP_NAME_TEXT, message);
    }

    /// Vorlesen-Knopf der Diktier-Pille: liest das ganze Diktat vor. Läuft das Diktat noch, wird
    /// es erst beendet (sonst nähme das Mikrofon die Stimme auf), ohne automatische Korrektur.
    /// Liest Hedgie gerade vor, hört es auf.
    pub(super) fn read_back_dictation(&mut self) {
        if self.state != State::Idle {
            self.stop();
            return;
        }
        if self.dictation.is_some() {
            self.dict_read_pending = true;
            self.dict_skip_correct = true;
            self.toggle_dictation_to(self.dict_target);
            return;
        }
        let text = Some(self.dict_session.trim().to_string()).filter(|t| !t.is_empty());
        self.speak(text, t("dictbar.nothing_to_read"));
        if self.state != State::Idle {
            self.dict_reading_back = true;
            dictbar::set_state(dictbar::State::Reading);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_and_closes_dictation_bar_without_recording() {
        dictbar::show(APP_NAME_TEXT, false, None, on_dictbar_action);
        assert!(dictbar::visible());
        dictbar::hide();
        assert!(!dictbar::visible());
    }
}
