//! KI und Aufnahmen.

use super::*;

/// Statusanzeige für das Ergebnisfeld bei langen Texten: Teil x von y, Balken, Restzeit.
/// `None` bei kurzen Texten (ein Schritt).
pub(super) fn ai_progress_text(step: usize, steps: usize) -> Option<String> {
    if steps <= 1 || step == 0 {
        return None;
    }
    let headline = if step >= steps {
        t("app.ai_final").to_string()
    } else {
        t("app.ai_reading")
            .replacen("{}", &step.to_string(), 1)
            .replacen("{}", &(steps - 1).to_string(), 1)
    };
    const CELLS: usize = 24;
    let done = ((step - 1) * CELLS / steps).min(CELLS);
    let bar = format!("{}{}", "■".repeat(done), "□".repeat(CELLS - done));
    let elapsed = AI_STARTED
        .lock()
        .unwrap()
        .map_or(0.0, |s| s.elapsed().as_secs_f64());
    let eta = match ai::remaining_minutes(step - 1, steps, elapsed) {
        None => t("app.ai_eta_unknown").to_string(),
        Some(0) => t("app.ai_eta_soon").to_string(),
        Some(1) => t("app.ai_eta_one").to_string(),
        Some(m) => t("app.ai_eta_minutes").replacen("{}", &m.to_string(), 1),
    };
    Some(format!("{headline}\n\n{bar}\n\n{eta}"))
}

pub(super) fn ai_streamer(hwnd: isize, show: bool) -> impl FnMut(&str) -> bool {
    let mut last = std::time::Instant::now() - std::time::Duration::from_secs(1);
    move |text: &str| {
        if text.is_empty() && ai::RETRY_WAIT.load(Ordering::Relaxed) > 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd as *mut _)),
                    WM_AI_DELTA,
                    WPARAM(1),
                    LPARAM(0),
                );
            }
        }
        if show && !text.is_empty() && last.elapsed() >= std::time::Duration::from_millis(120) {
            last = std::time::Instant::now();
            *AI_PARTIAL.lock().unwrap() = text.to_string();
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd as *mut _)),
                    WM_AI_DELTA,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
        !AI_CANCEL.load(Ordering::Relaxed)
    }
}

/// Dateiauswahl für eine Aufnahme.
pub(super) fn choose_recording() -> Option<String> {
    let mut file = [0u16; 1024];
    let all: Vec<String> = audio::EXTENSIONS.iter().map(|e| format!("*.{e}")).collect();
    let filter = format!("{}\0{}\0\0", t("app.recordings"), all.join(";"));
    let filter: Vec<u16> = filter.encode_utf16().collect();
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: window::visible().unwrap_or_default(),
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    unsafe { GetOpenFileNameW(&mut dialog) }.as_bool().then(|| {
        let len = file
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(file.len());
        String::from_utf16_lossy(&file[..len])
    })
}

/// Schreibt eine Aufnahme im Hintergrund ab; danach entsteht mit KI das Protokoll.
pub(super) fn transcribe(path: String) {
    let owner = window::visible();
    let message = |text: &str| unsafe {
        MessageBoxW(owner, &HSTRING::from(text), APP_NAME, MB_ICONINFORMATION);
    };
    if with_app(|app| app.cfg.assistant) != Some(true) {
        message(t("audio.needs_assistant"));
        return;
    }
    let Some(model) = dictation::best_installed() else {
        open_dict_setup();
        return;
    };
    if TRANSCRIBING.swap(true, Ordering::Relaxed) {
        message(t("audio.busy"));
        return;
    }
    TRANSCRIBE_CANCEL.store(false, Ordering::Relaxed);
    let Some(hwnd) = with_app(|app| app.hwnd.0 as isize) else {
        return;
    };
    with_app(|app| app.refresh_menu_bar());
    window::set_title(Some(&t("audio.reading").replace("{}", "0")));
    let language = i18n::current().to_string();
    std::thread::spawn(move || {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_MULTITHREADED,
            );
        }
        let post = |msg: u32, wparam: usize| unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), msg, WPARAM(wparam), LPARAM(0));
        };
        let cancelled = || TRANSCRIBE_CANCEL.load(Ordering::Relaxed);
        let name = std::path::Path::new(&path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Entpacken zählt bis 5 %, das Erkennen den Rest.
        let result = audio::decode(&path, |done, total| {
            if total > 0.0 {
                post(WM_TRANSCRIBE_PROGRESS, (done / total * 5.0) as usize);
            }
            !cancelled()
        })
        .and_then(|samples| {
            let duration = samples.len() as f64 / audio::RATE as f64;
            let lines =
                dictation::transcribe_recording(&samples, model, &language, |done, total| {
                    post(
                        WM_TRANSCRIBE_PROGRESS,
                        5 + (done / total.max(1.0) * 95.0) as usize,
                    );
                    !cancelled()
                })?;
            Ok((name, duration, lines))
        });
        *TRANSCRIPT.lock().unwrap() = Some(result);
        post(WM_TRANSCRIBE_DONE, 0);
    });
}

pub(super) fn on_transcribe_done() {
    TRANSCRIBING.store(false, Ordering::Relaxed);
    window::set_title(None);
    with_app(|app| app.refresh_menu_bar());
    match TRANSCRIPT.lock().unwrap().take() {
        Some(Ok((name, duration, lines))) => {
            if lines.is_empty() {
                unsafe {
                    MessageBoxW(
                        window::visible(),
                        &HSTRING::from(t("audio.no_speech")),
                        APP_NAME,
                        MB_ICONINFORMATION,
                    );
                }
                return;
            }
            let header = t("audio.header").replacen("{}", &name, 1).replacen(
                "{}",
                &audio::timestamp(duration),
                1,
            );
            let mut text = format!("{header}\r\n\r\n");
            for (start, line) in &lines {
                text.push_str(&format!("[{}] {line}\r\n", audio::timestamp(*start)));
            }
            with_app(|app| {
                app.stop();
                app.leave_doc();
            });
            window::set_text(&text);
            window::show();
            window::mark(0, 0);
            // Mit KI gleich das Protokoll dazu.
            with_app(|app| {
                if app.provider().is_ready() {
                    app.set_summary_mode(ai::Summary::Minutes);
                    app.summarize();
                }
            });
        }
        Some(Err(error)) if error != t("err.cancelled") => unsafe {
            MessageBoxW(
                window::visible(),
                &HSTRING::from(error),
                APP_NAME,
                MB_ICONWARNING,
            );
        },
        _ => {}
    }
}

pub(super) fn open_ai_voices() {
    aivoices::open(window::visible(), on_ai_voices_changed);
}

/// Nach Download (`Some` mit der neuen Stimme) oder Entfernen einer KI-Stimme.
fn on_ai_voices_changed(new_voice: Option<String>) {
    with_app(|app| {
        let before = app.tts.current_voice_id();
        app.tts.reload_voices();
        app.fill_window();
        if let Some(index) =
            new_voice.and_then(|id| app.tts.voices().iter().position(|v| v.id == id))
        {
            app.select_voice(index);
        } else if app.tts.current_voice_id() != before {
            // Die eingestellte Stimme wurde entfernt; es gilt wieder die Windows-Stimme.
            app.stop();
            if let Some(id) = app.tts.current_voice_id() {
                app.cfg.voice = id;
                app.cfg.save();
            }
            app.sync_window();
        }
    });
}

pub(super) fn summary_label(mode: ai::Summary) -> &'static str {
    match mode {
        ai::Summary::Short => t("summary.short"),
        ai::Summary::Bullets => t("summary.bullets"),
        ai::Summary::Detailed => t("summary.detailed"),
        ai::Summary::Minutes => t("summary.minutes"),
    }
}

pub(super) fn provider_name(kind: ai::Kind) -> &'static str {
    match kind {
        ai::Kind::None => t("aiset.kind_none"),
        ai::Kind::Ollama => "Ollama",
        ai::Kind::OpenAi => t("assist.cloud"),
    }
}

/// Die ausführlichen KI-Einstellungen: Seite „KI-Assistent“ der Einstellungen.
pub(super) fn open_ai_settings() {
    open_settings(settings::Page::Ai);
}

/// Der Einrichtungsassistent: eine Frage, ein Knopf. Die ausführlichen KI-Einstellungen sind
/// von dort aus erreichbar.
pub(super) fn open_ai_setup() {
    let Some(provider) = with_app(|app| app.provider()) else {
        return;
    };
    aisetup::open(
        window::visible(),
        &provider,
        |provider| {
            // Ist das Einstellungsfenster offen, zeigt es den neuen Anbieter gleich mit.
            settings::set_provider(&provider);
            with_app(|app| {
                let custom = app.cfg.correction_custom.clone();
                app.apply_ai_settings(provider, custom);
            });
        },
        open_ai_settings,
    );
}

pub(super) fn correction_label(mode: ai::Correction) -> &'static str {
    match mode {
        ai::Correction::Spelling => t("correction.spelling"),
        ai::Correction::Style => t("correction.style"),
        ai::Correction::Rewrite => t("correction.rewrite"),
        ai::Correction::Custom => t("correction.custom"),
    }
}

impl App {
    pub(super) fn provider(&self) -> ai::Provider {
        ai::Provider {
            kind: ai::Kind::from_code(&self.cfg.ai_kind),
            url: self.cfg.ai_url.clone(),
            key: ai::unprotect(&self.cfg.ai_key),
            model: self.cfg.ai_model.clone(),
        }
    }

    /// Arbeitsbereich, Auswahl der Zusammenfassungsart und Anzeige des Anbieters.
    pub(super) fn show_assistant(&self) {
        window::set_assistant(self.cfg.assistant);
        let labels: Vec<&str> = ai::Summary::ALL.iter().map(|s| summary_label(*s)).collect();
        let mode = ai::Summary::from_code(&self.cfg.summary_mode);
        window::set_summary_modes(
            &labels,
            ai::Summary::ALL
                .iter()
                .position(|s| *s == mode)
                .unwrap_or(0),
        );
        let provider = self.provider();
        let status = if provider.is_ready() {
            t("assist.status").replace(
                "{}",
                &format!("{} · {}", provider_name(provider.kind), provider.model),
            )
        } else {
            t("assist.not_configured").to_string()
        };
        window::set_ai_status(&status);
        window::set_ai_ready(provider.is_ready());
        let labels: Vec<&str> = ai::Correction::ALL
            .iter()
            .map(|c| correction_label(*c))
            .collect();
        let correction = ai::Correction::from_code(&self.cfg.correction_mode);
        window::set_correction_modes(
            &labels,
            ai::Correction::ALL
                .iter()
                .position(|c| *c == correction)
                .unwrap_or(0),
        );
        if self.dictation.is_none() {
            let hint = if dictation::best_installed().is_some() {
                t("assist.dict_hint")
            } else {
                t("assist.dict_not_set_up")
            };
            window::set_dictating(false, hint);
        }
        let anywhere = if self.cfg.hotkey_dictate.trim().is_empty() {
            t("help.off").to_string()
        } else {
            i18n::hotkey(&self.cfg.hotkey_dictate)
        };
        window::set_dict_hint(&t("assist.dict_anywhere").replace("{}", &anywhere));
    }

    pub(super) fn set_correction_mode(&mut self, mode: ai::Correction) {
        self.cfg.correction_mode = mode.code().to_string();
        self.cfg.save();
        self.show_assistant();
        self.refresh_menu_bar();
    }

    /// Überarbeitet den Text links (oder die Markierung) in der eingestellten Stufe; das Ergebnis
    /// erscheint rechts.
    pub(super) fn correct(&mut self) -> bool {
        let provider = self.provider();
        if !provider.is_ready() {
            tray::balloon(self.hwnd, APP_NAME_TEXT, t("app.ai_not_ready"));
            return false;
        }
        let Some(text) = window::text() else {
            tray::balloon(self.hwnd, APP_NAME_TEXT, t("app.text_field_empty"));
            return true;
        };
        if AI_BUSY.swap(true, Ordering::Relaxed) {
            return true;
        }
        AI_CORRECTING.store(true, Ordering::Relaxed);
        AI_CANCEL.store(false, Ordering::Relaxed);
        let mode = ai::Correction::from_code(&self.cfg.correction_mode);
        let custom = self.cfg.correction_custom.clone();
        let hwnd = self.hwnd.0 as isize;
        window::set_ai_busy(true);
        window::set_title(Some(t("app.ai_correcting")));
        window::set_result_label("assist.corrected");
        window::set_result_live("");
        std::thread::spawn(move || {
            *AI_RESULT.lock().unwrap() =
                Some(provider.correct(&text, mode, &custom, ai_streamer(hwnd, true)));
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_AI_DONE, WPARAM(0), LPARAM(0));
            }
        });
        true
    }

    pub(super) fn set_assistant(&mut self, on: bool) -> bool {
        self.cfg.assistant = on;
        self.cfg.save();
        self.show_assistant();
        self.refresh_menu_bar();
        if on {
            window::show();
        }
        // Beim ersten Einschalten gleich die Einrichtung anbieten.
        on && !self.provider().is_ready()
    }

    pub(super) fn set_summary_mode(&mut self, mode: ai::Summary) {
        self.cfg.summary_mode = mode.code().to_string();
        self.cfg.save();
        self.show_assistant();
        self.refresh_menu_bar();
    }

    /// Fasst den markierten Text bzw. den ganzen Text links zusammen; das Ergebnis erscheint
    /// rechts und wird vorgelesen.
    pub(super) fn summarize(&mut self) -> bool {
        let provider = self.provider();
        if !provider.is_ready() {
            tray::balloon(self.hwnd, APP_NAME_TEXT, t("app.ai_not_ready"));
            return false;
        }
        let Some(text) = window::text() else {
            tray::balloon(self.hwnd, APP_NAME_TEXT, t("app.text_field_empty"));
            return true;
        };
        if AI_BUSY.swap(true, Ordering::Relaxed) {
            return true;
        }
        AI_CORRECTING.store(false, Ordering::Relaxed);
        let text = self.prepare(text);
        let mode = ai::Summary::from_code(&self.cfg.summary_mode);
        AI_MINUTES.store(mode == ai::Summary::Minutes, Ordering::Relaxed);
        AI_CANCEL.store(false, Ordering::Relaxed);
        let hwnd = self.hwnd.0 as isize;
        window::set_ai_busy(true);
        window::set_title(Some(t("app.ai_working")));
        window::set_result_label(if mode == ai::Summary::Minutes {
            "assist.minutes"
        } else {
            "assist.result"
        });
        *AI_STARTED.lock().unwrap() = Some(std::time::Instant::now());
        window::set_result_live(t("app.ai_single"));
        std::thread::spawn(move || {
            let post = |msg: u32, wparam: usize, lparam: isize| unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd as *mut _)),
                    msg,
                    WPARAM(wparam),
                    LPARAM(lparam),
                );
            };
            let result = provider.summarize(
                &text,
                mode,
                |step, steps| post(WM_AI_PROGRESS, step, steps as isize),
                ai_streamer(hwnd, true),
            );
            *AI_RESULT.lock().unwrap() = Some(result);
            post(WM_AI_DONE, 0, 0);
        });
        true
    }

    pub(super) fn on_ai_done(&mut self) {
        AI_BUSY.store(false, Ordering::Relaxed);
        window::set_ai_busy(false);
        window::set_title(None);
        match AI_RESULT.lock().unwrap().take() {
            Some(Ok(result)) if AI_FOR_PROGRAM.swap(false, Ordering::Relaxed) => {
                self.replace_in_program(&result);
                dictbar::set_state(dictbar::State::Finished);
            }
            Some(Ok(result)) if AI_CORRECTING.load(Ordering::Relaxed) => {
                window::set_result_label("assist.corrected");
                window::set_text_in(window::Pane::Result, &to_crlf(&result));
                dictbar::set_state(dictbar::State::Finished);
            }
            Some(Ok(minutes)) if AI_MINUTES.swap(false, Ordering::Relaxed) => {
                // Ein Protokoll ist zum Lesen und Weitergeben da, nicht zum Vorlesen.
                window::set_result_label("assist.minutes");
                window::set_text_in(window::Pane::Result, &to_crlf(&minutes));
            }
            Some(Ok(summary)) => {
                self.stop();
                window::set_result_label("assist.result");
                window::set_text_in(window::Pane::Result, &to_crlf(&summary));
                self.speak_pane(window::Pane::Result);
            }
            // Abgebrochen: das bis dahin Geschriebene bleibt stehen.
            Some(Err(error)) if error == t("err.cancelled") => {
                AI_FOR_PROGRAM.store(false, Ordering::Relaxed);
                AI_MINUTES.store(false, Ordering::Relaxed);
                dictbar::set_state(dictbar::State::Finished);
            }
            Some(Err(error)) => {
                AI_FOR_PROGRAM.store(false, Ordering::Relaxed);
                dictbar::set_state(dictbar::State::Finished);
                let text = HSTRING::from(format!("{}\n\n{error}", t("app.ai_failed")));
                unsafe {
                    MessageBoxW(window::visible(), &text, APP_NAME, MB_ICONWARNING);
                }
            }
            None => {}
        }
    }

    pub(super) fn apply_ai_settings(&mut self, provider: ai::Provider, custom: String) {
        self.cfg.correction_custom = custom;
        self.cfg.ai_kind = provider.kind.code().to_string();
        self.cfg.ai_url = provider.url;
        self.cfg.ai_key = ai::protect(&provider.key);
        self.cfg.ai_model = provider.model;
        self.cfg.save();
        self.show_assistant();
        self.refresh_menu_bar();
    }
}
