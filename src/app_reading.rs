//! Vorlesen und Mitlesen: Stimme und Tempo, Text starten, Pause, Stopp, Wortmarkierung.

use super::*;

impl App {
    /// Stellt die Sprache der Oberfläche um; Fenster und Menüs wechseln sofort.
    pub(super) fn set_language(&mut self, code: &str) {
        self.cfg.language = code.to_string();
        self.cfg.save();
        i18n::init(code);
        window::relabel();
        self.show_assistant();
        // Die Namen der KI-Stimmen tragen einen übersetzten Zusatz.
        self.tts.reload_voices();
        self.fill_window();
        tray::set_tip(self.hwnd, &self.tip());
    }

    /// Text so, wie er gesprochen wird (je nach Einstellung bereinigt).
    pub(super) fn prepare(&self, text: String) -> String {
        if self.cfg.clean_text {
            textprep::clean(&text)
        } else {
            text
        }
    }

    pub(super) fn set_state(&mut self, state: State) {
        if self.state != state {
            self.state = state;
            // Vorlesen des Diktats zu Ende (oder abgebrochen): Die Pille bleibt für ✓ oder ✨.
            if state == State::Idle && std::mem::take(&mut self.dict_reading_back) {
                dictbar::set_state(dictbar::State::Review);
            }
            tray::set_tip(self.hwnd, &self.tip());
            window::set_playback(state != State::Idle, state == State::Paused);
            self.refresh_menu_bar();
            self.update_player();
            self.update_progress();
        }
    }

    /// Gerade gesprochener Satz und Zahl der Sätze im vorgelesenen Bereich.
    pub(super) fn sentence_progress(&self) -> Option<(usize, usize)> {
        let follow = self.follow?;
        let total = self
            .player_sentences
            .iter()
            .filter(|s| **s < follow.end)
            .count()
            .max(1);
        let current = self
            .player_sentences
            .iter()
            .filter(|s| **s <= follow.pos)
            .count()
            .clamp(1, total);
        Some((current, total))
    }

    /// „Satz 3 von 9“ und der Balken im Fenster.
    pub(super) fn update_progress(&self) {
        window::set_progress(if self.state == State::Idle {
            None
        } else {
            self.sentence_progress()
        });
    }

    /// Zeigt den Mini-Player mit dem aktuellen Stand oder blendet ihn aus.
    pub(super) fn update_player(&mut self) {
        if !self.player_on {
            return;
        }
        if self.state == State::Idle || window::is_open() {
            self.player_on = false;
            player::hide();
            self.update_pill();
            return;
        }
        let voice = self.current_voice().map_or(String::new(), |i| {
            short_voice_name(&self.tts.voices()[i].name)
        });
        let progress = self
            .sentence_progress()
            .map_or(String::new(), |(current, total)| {
                t("player.sentence")
                    .replacen("{}", &current.to_string(), 1)
                    .replacen("{}", &total.to_string(), 1)
            });
        let rates = RATES
            .iter()
            .map(|(rate, key)| format!("{}  {}", speed_label(*rate), t(key)))
            .collect();
        let info = player::Info {
            voice,
            progress,
            paused: self.state == State::Paused,
            speed: speed_label(self.cfg.rate),
            rates,
            rate: self.rate_index(),
        };
        player::show(info, on_player_action);
        minipill::hide();
    }

    /// Index der gerade eingestellten Stimme in `tts.voices()`.
    pub(super) fn current_voice(&self) -> Option<usize> {
        let current = self.tts.current_voice_id()?;
        self.tts.voices().iter().position(|v| v.id == current)
    }

    /// Stimmen nach Sprache gruppiert (Indizes in `tts.voices()`); die Sprache der
    /// Windows-Oberfläche steht vorn.
    pub(super) fn voice_groups(&self) -> Vec<(&str, Vec<usize>)> {
        let primary = |lang_id: u16| lang_id & 0x3ff;
        let ui_language = primary(unsafe { GetUserDefaultUILanguage() });
        let mut groups: BTreeMap<(bool, &str), Vec<usize>> = BTreeMap::new();
        for (i, voice) in self.tts.voices().iter().enumerate() {
            let foreign = primary(voice.lang_id) != ui_language;
            groups
                .entry((foreign, voice.language.as_str()))
                .or_default()
                .push(i);
        }
        groups
            .into_iter()
            .map(|((_, language), indices)| (language, indices))
            .collect()
    }

    /// Alle Stimmen, nach Sprache sortiert: Index und Name.
    pub(super) fn voice_items(&self) -> Vec<(usize, String)> {
        let voices = self.tts.voices();
        self.voice_groups()
            .into_iter()
            .flat_map(|(_, indices)| indices)
            .map(|i| (i, voices[i].name.clone()))
            .collect()
    }

    pub(super) fn rate_index(&self) -> usize {
        RATES
            .iter()
            .position(|(rate, _)| *rate == self.cfg.rate)
            .unwrap_or(0)
    }

    pub(super) fn select_voice(&mut self, index: usize) {
        if let Some((id, lang)) = self
            .tts
            .voices()
            .get(index)
            .map(|v| (v.id.clone(), v.lang_id & 0x3ff))
        {
            if self.tts.set_voice(&id) {
                self.temp_voice = None;
                // Merken, welche Stimme für diese Sprache gewünscht ist.
                if lang != 0 {
                    let mut entries: Vec<String> = self
                        .cfg
                        .language_voices
                        .split('|')
                        .filter(|e| !e.is_empty() && !e.starts_with(&format!("{lang}=")))
                        .map(str::to_string)
                        .collect();
                    entries.push(format!("{lang}={id}"));
                    self.cfg.language_voices = entries.join("|");
                }
                self.cfg.voice = id;
                self.cfg.save();
            } else {
                tray::balloon(self.hwnd, APP_NAME_TEXT, t("app.voice_cannot_used"));
            }
        }
        self.sync_window();
    }

    pub(super) fn select_rate(&mut self, index: usize) {
        if let Some((rate, _)) = RATES.get(index) {
            self.tts.set_rate(*rate);
            self.cfg.rate = *rate;
            self.cfg.save();
        }
        self.sync_window();
        self.update_player();
    }

    /// Tempo per Tastenkombination ändern (auch während des Vorlesens), merken und kurz anzeigen.
    pub(super) fn nudge_rate(&mut self, delta: i32) {
        let rate = config::step_rate(self.cfg.rate, delta);
        if rate != self.cfg.rate {
            self.tts.set_rate(rate);
            self.cfg.rate = rate;
            self.cfg.save();
        }
        self.sync_window();
        self.update_player();
        let text = t("app.speed_now").replace("{}", &speed_label(rate));
        tray::balloon(self.hwnd, APP_NAME_TEXT, &text);
    }

    /// Lautstärke per Tastenkombination ändern (auch während des Vorlesens), merken und anzeigen.
    pub(super) fn nudge_volume(&mut self, delta: i32) {
        let volume = config::step_volume(self.cfg.volume, delta);
        if volume != self.cfg.volume {
            self.tts.set_volume(volume);
            self.cfg.volume = volume;
            self.cfg.save();
        }
        let text = t("app.volume_now").replace("{}", &volume.to_string());
        tray::balloon(self.hwnd, APP_NAME_TEXT, &text);
    }

    /// Kurzer Beispielsatz in der Sprache der eingestellten Stimme.
    pub(super) fn speak_sample(&mut self) {
        let german = self
            .current_voice()
            .is_none_or(|i| self.tts.voices()[i].lang_id & 0x3ff == 0x07);
        let sample = if german {
            "Guten Tag! So klingt diese Stimme beim Vorlesen eines kurzen Textes."
        } else {
            "Hello! This is how this voice sounds when reading a short text."
        };
        self.end_follow();
        self.start(sample.to_string(), None);
    }

    /// Liest Text von außerhalb (Markierung, Zwischenablage) vor oder zeigt `hint`, wenn es
    /// nichts vorzulesen gibt. Ist das Fenster offen, erscheint der Text dort zum Mitlesen.
    pub(super) fn speak(&mut self, text: Option<String>, hint: &str) {
        let Some(text) = text else {
            tray::balloon(self.hwnd, APP_NAME_TEXT, hint);
            return;
        };
        self.end_follow();
        self.leave_doc();
        let text = to_crlf(&self.prepare(text));
        // Der Text kommt immer ins Fenster, auch wenn es zu ist: So gehen Satzsprünge, und bei
        // geschlossenem Fenster begleitet ihn der Mini-Player.
        window::set_text(&text);
        let follow = Follow::new(0, text.encode_utf16().count() as u32, (0, 0));
        self.player_on = !window::is_open();
        self.start(text, Some(follow));
        self.update_player();
    }

    /// Liest den markierten Teil des Textfelds vor; ohne Markierung ab dem Satz, in dem die
    /// Schreibmarke steht, und steht sie am Anfang oder Ende, den ganzen Text.
    pub(super) fn speak_window(&mut self) {
        self.speak_pane(window::focused_pane());
    }

    /// Wie [`App::speak_window`], für ein bestimmtes Textfeld des Arbeitsbereichs.
    pub(super) fn speak_pane(&mut self, pane: window::Pane) {
        // Zuerst die eigene Wortmarkierung zurücknehmen, sonst gälte sie als Auswahl.
        self.end_follow();
        let Some(source) = window::source_of(pane) else {
            return;
        };
        let (start, end) = source.selection;
        let len = source.content.len() as u32;
        if start == end && start > 0 && start < len {
            let starts = textprep::sentence_starts(&source.content);
            let from = textprep::sentence_at(&starts, start).unwrap_or(0);
            self.speak_range(pane, &source.content, from, len, (from, from));
            return;
        }
        let (text, follow) = if start < end {
            let part = String::from_utf16_lossy(&source.content[start as usize..end as usize]);
            (part, Follow::new(start, end, (start, end)))
        } else {
            // Die Bereinigung wird sichtbar ins Textfeld übernommen: gelesen wird, was dort steht.
            let shown = String::from_utf16_lossy(&source.content);
            let text = to_crlf(&self.prepare(shown.clone()));
            if text != shown {
                window::set_text_in(pane, &text);
            }
            let len = text.encode_utf16().count() as u32;
            (text, Follow::new(0, len, (0, 0)))
        };
        if text.trim().is_empty() {
            tray::balloon(self.hwnd, APP_NAME_TEXT, t("app.text_field_empty"));
            return;
        }
        self.start(text, Some(follow.in_pane(pane)));
    }

    /// Liest einen Bereich des Textfelds vor (Weiterlesen, Navigation).
    pub(super) fn speak_range(
        &mut self,
        pane: window::Pane,
        content: &[u16],
        start: u32,
        end: u32,
        restore: (u32, u32),
    ) {
        let end = end.min(content.len() as u32);
        if start >= end {
            return;
        }
        let text = String::from_utf16_lossy(&content[start as usize..end as usize]);
        self.start(text, Some(Follow::new(start, end, restore).in_pane(pane)));
    }

    /// Springt einen Satz vor oder zurück. Beim Vorlesen geht es dort weiter, sonst wandert
    /// nur die Schreibmarke (F5 liest dann ab dort).
    pub(super) fn navigate(&mut self, forward: bool) {
        let pane = self.follow.map_or_else(window::focused_pane, |f| f.pane);
        let Some(source) = window::source_of(pane) else {
            return;
        };
        let starts = textprep::sentence_starts(&source.content);
        match self.follow {
            Some(follow) => match textprep::neighbor(&starts, follow.pos, forward) {
                Some(target) if target < follow.end => {
                    self.tts.stop();
                    self.speak_range(pane, &source.content, target, follow.end, follow.restore);
                }
                // Hinter dem letzten Satz: aufhören, wie am Ende des Textes.
                _ if forward => self.stop(),
                _ => {}
            },
            None => {
                if let Some(target) = textprep::neighbor(&starts, source.selection.0, forward) {
                    window::mark_in(pane, target, target);
                }
            }
        }
    }

    /// Stimme für die Sprache von `text`, wenn sie von der eingestellten abweicht: die zuletzt für
    /// diese Sprache gewählte, sonst eine passende (KI-Stimmen zuerst).
    pub(super) fn voice_for(&self, text: &str) -> Option<String> {
        if !self.cfg.auto_language {
            return None;
        }
        let lang = langdetect::detect(text)?;
        let voices = self.tts.voices();
        let current = self.tts.current_voice_id()?;
        let main = voices.iter().find(|v| v.id == current)?;
        if main.lang_id & 0x3ff == lang {
            return None;
        }
        let remembered = self
            .cfg
            .language_voices
            .split('|')
            .find_map(|e| e.strip_prefix(&format!("{lang}=")));
        if let Some(id) = remembered.filter(|id| voices.iter().any(|v| v.id == *id)) {
            return Some(id.to_string());
        }
        let matching = voices.iter().filter(|v| v.lang_id & 0x3ff == lang);
        let mut candidates: Vec<&tts::Voice> = matching.collect();
        candidates.sort_by_key(|v| !v.id.starts_with("piper:"));
        candidates.first().map(|v| v.id.clone())
    }

    /// Nach dem Vorlesen gilt wieder die eingestellte Stimme.
    pub(super) fn restore_voice(&mut self) {
        if let Some(id) = self.temp_voice.take() {
            self.tts.set_voice(&id);
            self.sync_window();
        }
    }

    pub(super) fn start(&mut self, text: String, follow: Option<Follow>) {
        self.restore_voice();
        if let Some(id) = self.voice_for(&text) {
            let previous = self.tts.current_voice_id();
            if self.tts.set_voice(&id) {
                self.temp_voice = previous;
                self.sync_window();
            }
        }
        match self.tts.speak(&text) {
            Ok(()) => {
                self.retry = Some(text);
                self.player_sentences = follow
                    .and_then(|f| window::source_of(f.pane))
                    .map(|s| textprep::sentence_starts(&s.content))
                    .unwrap_or_default();
                self.follow = follow;
                self.update_progress();
                self.set_state(State::Speaking);
                // Nach einem Satzsprung zeigt der Player gleich den neuen Satz.
                self.update_player();
            }
            Err(_) => tray::balloon(self.hwnd, APP_NAME_TEXT, t("app.speech_output_failed")),
        }
    }

    /// Markiert das gerade gesprochene Wort im Fenster.
    pub(super) fn on_word(&mut self, start: u32, len: u32) {
        let mut sentence_changed = false;
        if let Some(follow) = &mut self.follow {
            let before = self
                .player_sentences
                .iter()
                .filter(|s| **s <= follow.pos)
                .count();
            follow.pos = follow.base + start;
            window::mark_in(follow.pane, follow.pos, follow.pos + len);
            sentence_changed = before
                != self
                    .player_sentences
                    .iter()
                    .filter(|s| **s <= follow.pos)
                    .count();
        }
        if sentence_changed {
            self.update_progress();
            if self.player_on {
                self.update_player();
            }
        }
    }

    /// Beendet das Mitlesen und stellt die ursprüngliche Markierung wieder her.
    pub(super) fn end_follow(&mut self) {
        if let Some(follow) = self.follow.take() {
            window::mark_in(follow.pane, follow.restore.0, follow.restore.1);
        }
    }

    pub(super) fn set_topmost(&mut self, on: bool) {
        self.cfg.always_on_top = on;
        self.cfg.save();
        window::set_topmost(on);
        self.refresh_menu_bar();
    }

    /// Die Ausgabe ist zu Ende; `result` ist ein Fehler, wenn die Stimme abgebrochen hat.
    pub(super) fn on_finished(&mut self, result: windows::core::Result<()>) {
        let retry = self.retry.take();
        if result.is_err() {
            // Online-Stimmen scheitern gelegentlich an ihrem Dienst; ein zweiter Versuch hilft oft.
            if retry.is_some_and(|text| self.tts.speak(&text).is_ok()) {
                return;
            }
            let hint = t("app.voice_could_not_speak");
            tray::balloon(self.hwnd, APP_NAME_TEXT, hint);
        }
        self.end_follow();
        self.restore_voice();
        self.set_state(State::Idle);
        self.save_session();
    }

    pub(super) fn toggle_pause(&mut self) {
        match self.state {
            State::Speaking => {
                self.tts.pause();
                self.set_state(State::Paused);
            }
            State::Paused => {
                self.tts.resume();
                self.set_state(State::Speaking);
            }
            State::Idle => {}
        }
    }

    /// Hält an. Die Schreibmarke bleibt am Anfang des gerade gesprochenen Satzes, damit F5 dort
    /// weiterliest.
    pub(super) fn stop(&mut self) {
        self.retry = None;
        self.tts.stop();
        if let Some(follow) = self.follow.take() {
            let starts = window::source_of(follow.pane)
                .map(|s| textprep::sentence_starts(&s.content))
                .unwrap_or_default();
            let at = textprep::sentence_at(&starts, follow.pos).unwrap_or(follow.pos);
            window::mark_in(follow.pane, at, at);
        }
        self.restore_voice();
        self.set_state(State::Idle);
        self.save_session();
    }
}
