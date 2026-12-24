//! Dokument im Fenster: Lesestand, Kapitel, Lesezeichen, Anleitung.

use super::*;

impl App {
    /// Merkt sich Text und Leseposition des Fensters, damit es später dort weitergeht.
    pub(super) fn save_session(&mut self) {
        let Some(path) = config::session_path() else {
            return;
        };
        if config::is_read_only() {
            return;
        }
        if !self.cfg.remember_text {
            let _ = std::fs::remove_file(path);
            reading::clear();
            return;
        }
        let Some(source) = window::source() else {
            return;
        };
        let pos = self.reading_pos(&source);
        self.store_doc(&source.content, pos);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if std::fs::write(&path, String::from_utf16_lossy(&source.content)).is_ok() {
            self.cfg.resume_pos = pos;
            self.cfg.save();
        }
    }

    /// Merkt sich Lesestand und Lesezeichen der geöffneten Datei.
    pub(super) fn store_doc(&self, content: &[u16], pos: u32) {
        let Some(doc) = &self.doc else { return };
        if !self.cfg.remember_text || content.is_empty() {
            return;
        }
        reading::store(reading::Entry {
            hidden: doc.hidden,
            path: doc.path.clone(),
            key: doc.key.clone(),
            position: reading::Mark {
                pos,
                snippet: reading::snippet(content, pos),
            },
            bookmarks: doc.bookmarks.clone(),
        });
    }

    /// Lesestelle im Textfeld: das gerade gesprochene Wort, sonst die Schreibmarke.
    pub(super) fn reading_pos(&self, source: &window::Source) -> u32 {
        self.follow
            .filter(|f| f.pane == window::Pane::Text)
            .map_or(source.selection.0, |f| f.pos)
    }

    /// Der Text im Fenster gehört ab jetzt zu keiner Datei mehr (vorher wird ihr Lesestand
    /// gemerkt).
    pub(super) fn leave_doc(&mut self) {
        if self.doc.is_none() && self.chapters.is_empty() {
            return;
        }
        if self.doc.is_some() {
            if let Some(source) = window::source() {
                self.store_doc(&source.content, self.reading_pos(&source));
            }
        }
        self.doc = None;
        self.chapters.clear();
        self.refresh_menu_bar();
    }

    /// Eine Datei steht jetzt im Fenster (`content` wie im Textfeld). Liefert die Stelle, an der
    /// es weitergeht: den gemerkten Lesestand, sonst den Anfang.
    pub(super) fn open_doc(
        &mut self,
        path: String,
        key: Option<String>,
        chapters: Vec<DocChapter>,
        content: &[u16],
    ) -> u32 {
        self.chapters = chapters;
        let Some(key) = key else {
            self.doc = None;
            self.refresh_menu_bar();
            return 0;
        };
        let saved = if self.cfg.remember_text {
            reading::find(&path, &key)
        } else {
            None
        };
        let pos = saved
            .as_ref()
            .map_or(0, |entry| reading::find_mark(content, &entry.position));
        let bookmarks = saved.map(|entry| entry.bookmarks).unwrap_or_default();
        self.doc = Some(OpenDoc {
            hidden: false,
            path,
            key,
            bookmarks,
        });
        self.store_doc(content, pos);
        self.refresh_menu_bar();
        pos
    }

    /// Springt an eine Stelle im Textfeld. Beim Vorlesen geht es dort weiter, sonst wandert nur
    /// die Schreibmarke (F5 liest dann ab dort).
    pub(super) fn jump_to(&mut self, target: u32) {
        window::show();
        let Some(source) = window::source() else {
            return;
        };
        let target = target.min(source.content.len() as u32);
        match self.follow.filter(|f| f.pane == window::Pane::Text) {
            Some(follow) => {
                self.tts.stop();
                let end = if target < follow.end {
                    follow.end
                } else {
                    source.content.len() as u32
                };
                self.speak_range(
                    window::Pane::Text,
                    &source.content,
                    target,
                    end,
                    follow.restore,
                );
            }
            None => window::mark(target, target),
        }
    }

    pub(super) fn goto_chapter(&mut self, index: usize) {
        let Some(chapter) = self.chapters.get(index) else {
            return;
        };
        let Some(source) = window::source() else {
            return;
        };
        let target = reading::find_mark(&source.content, &chapter.mark);
        self.jump_to(target);
    }

    /// Setzt ein Lesezeichen an der Lesestelle der geöffneten Datei und merkt es sich gleich.
    pub(super) fn add_bookmark(&mut self) {
        let Some(source) = window::source() else {
            return;
        };
        let pos = self.reading_pos(&source);
        let Some(doc) = self.doc.as_mut() else { return };
        reading::add_bookmark(
            &mut doc.bookmarks,
            reading::Mark {
                pos,
                snippet: reading::snippet(&source.content, pos),
            },
        );
        self.store_doc(&source.content, pos);
        self.refresh_menu_bar();
    }

    pub(super) fn clear_bookmarks(&mut self) {
        let Some(doc) = self.doc.as_mut() else { return };
        doc.bookmarks.clear();
        if let Some(source) = window::source() {
            self.store_doc(&source.content, self.reading_pos(&source));
        }
        self.refresh_menu_bar();
    }

    pub(super) fn goto_bookmark(&mut self, index: usize) {
        let Some(mark) = self.doc.as_ref().and_then(|doc| doc.bookmarks.get(index)) else {
            return;
        };
        let Some(source) = window::source() else {
            return;
        };
        let target = reading::find_mark(&source.content, mark);
        self.jump_to(target);
    }

    /// Zum nächsten Kapitel bzw. an den Anfang des laufenden (kurz nach dem Anfang: des vorigen).
    pub(super) fn step_chapter(&mut self, forward: bool) {
        let Some(source) = window::source() else {
            return;
        };
        let pos = self.reading_pos(&source);
        let mut starts: Vec<u32> = self
            .chapters
            .iter()
            .map(|c| reading::find_mark(&source.content, &c.mark))
            .collect();
        starts.sort_unstable();
        if let Some(target) = chapter_step(&starts, pos, forward) {
            self.jump_to(target);
        }
    }

    /// Die Anleitung mit den eingestellten Tastenkombinationen.
    pub(super) fn guide(&self) -> String {
        let mut text = t("help.guide").to_string();
        for (name, value) in [
            ("{read}", &self.cfg.hotkey_read),
            ("{pause}", &self.cfg.hotkey_pause),
            ("{faster}", &self.cfg.hotkey_faster),
            ("{slower}", &self.cfg.hotkey_slower),
            ("{louder}", &self.cfg.hotkey_louder),
            ("{quieter}", &self.cfg.hotkey_quieter),
            ("{menu}", &self.cfg.hotkey_menu),
            ("{ocr}", &self.cfg.hotkey_ocr),
            ("{mouse}", &self.cfg.mouse_menu),
        ] {
            let shown = if value.trim().is_empty() {
                t("help.off").to_string()
            } else {
                i18n::hotkey(value)
            };
            text = text.replace(name, &shown);
        }
        to_crlf(&text)
    }

    /// Zeigt die Anleitung im Fenster; mit `read` wird sie gleich vorgelesen.
    pub(super) fn show_guide(&mut self, read: bool) {
        self.stop();
        self.leave_doc();
        window::set_text(&self.guide());
        window::show();
        window::mark(0, 0);
        if read {
            self.speak_window();
        }
    }

    /// Holt Text und Leseposition vom letzten Mal zurück; beim allerersten Start erscheint
    /// stattdessen die Anleitung.
    pub(super) fn restore_session(&mut self) {
        if !self.cfg.guide_shown && !config::is_read_only() {
            self.cfg.guide_shown = true;
            self.cfg.save();
            window::set_text(&self.guide());
            window::mark(0, 0);
            return;
        }
        if !self.cfg.remember_text || config::is_read_only() {
            return;
        }
        let Some(text) = config::session_path().and_then(|p| std::fs::read_to_string(p).ok())
        else {
            return;
        };
        if text.is_empty() {
            return;
        }
        window::set_text(&text);
        let pos = self.cfg.resume_pos.min(text.encode_utf16().count() as u32);
        window::mark(pos, pos);
    }
}
