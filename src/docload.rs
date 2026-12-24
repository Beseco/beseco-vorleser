//! Dateien öffnen und Kapitel im Textfeld finden.

use crate::{
    ai, audio, documents, ocr, reading, richtext, t, to_crlf, transcribe, window, with_app,
    APP_NAME, CHAPTER_LIMIT, LOADING, WM_FILE_LOADED, WM_FILE_PROGRESS,
};
use std::sync::atomic::Ordering;
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, PostMessageW, IDYES, MB_ICONINFORMATION, MB_ICONQUESTION, MB_YESNO,
};

/// Ein Kapitel im Textfeld; die Stelle wird wie ein Lesezeichen wiedergefunden, auch wenn sich
/// der Text verschoben hat.
pub(super) struct DocChapter {
    pub(super) title: String,
    pub(super) level: u8,
    pub(super) mark: reading::Mark,
}

/// Die Datei, deren Text gerade im Fenster steht.
pub(super) struct OpenDoc {
    pub(super) hidden: bool,
    pub(super) path: String,
    pub(super) key: String,
    pub(super) bookmarks: Vec<reading::Mark>,
}

/// Eine gelesene Datei, fertig fürs Textfeld.
struct LoadedFile {
    path: String,
    /// Kennung für den Lesestand ([`reading::file_key`]).
    key: Option<String>,
    text: String,
    chapters: Vec<documents::Chapter>,
    /// Überschriften für die Darstellung im Textblatt.
    headings: Vec<documents::Heading>,
}

/// Ergebnis des Hintergrund-Threads, der eine Datei liest.
static LOADED_FILE: std::sync::Mutex<Option<Result<LoadedFile, String>>> =
    std::sync::Mutex::new(None);

/// Menüeintrag für ein Kapitel: eingerückt nach Ebene, gekürzt, `&` verdoppelt.
pub(super) fn chapter_label(chapter: &DocChapter) -> String {
    let mut title: String = chapter.title.chars().take(70).collect();
    if title.len() < chapter.title.len() {
        title.push_str(" …");
    }
    let indent = "    ".repeat(chapter.level.saturating_sub(1) as usize);
    format!("{indent}{}", title.replace('&', "&&"))
}

/// Ziel für „Nächstes/Voriges Kapitel“ bei Lesestelle `pos`; `starts` aufsteigend. Zurück geht
/// es an den Anfang des laufenden Kapitels, kurz nach dem Anfang an den des vorigen.
pub(super) fn chapter_step(starts: &[u32], pos: u32, forward: bool) -> Option<u32> {
    if forward {
        return starts.iter().copied().find(|s| *s > pos);
    }
    let before: Vec<u32> = starts.iter().copied().filter(|s| *s <= pos).collect();
    match before.as_slice() {
        [.., previous, current] if pos - current < 3 => Some(*previous),
        [current] if pos - current < 3 => None,
        [.., current] => Some(*current),
        [] => None,
    }
}

/// Überschriften einer gelesenen Datei als Bereiche im Textfeld (UTF-16 mit CR LF).
pub(super) fn doc_headings(text: &str, headings: &[documents::Heading]) -> Vec<richtext::Heading> {
    let ats: Vec<usize> = headings.iter().flat_map(|h| [h.at, h.end]).collect();
    let positions = documents::utf16_crlf_positions(text, &ats);
    headings
        .iter()
        .zip(positions.chunks(2))
        .map(|(h, pos)| (pos[0], pos[1], h.level))
        .collect()
}

/// Kapitel einer gelesenen Datei als Stellen im Textfeld (`content`: dessen Inhalt). `text` ist
/// der Text, auf den sich die Positionen der Kapitel beziehen.
fn doc_chapters(text: &str, chapters: Vec<documents::Chapter>, content: &[u16]) -> Vec<DocChapter> {
    let ats: Vec<usize> = chapters.iter().map(|c| c.at).collect();
    let positions = documents::utf16_crlf_positions(text, &ats);
    chapters
        .into_iter()
        .zip(positions)
        .take(CHAPTER_LIMIT)
        .map(|(chapter, pos)| DocChapter {
            title: chapter.title,
            level: chapter.level,
            mark: reading::Mark {
                pos,
                snippet: reading::snippet(content, pos),
            },
        })
        .collect()
}

pub(super) fn forget_recent(path: Option<&str>) {
    with_app(|app| {
        reading::forget_recent(path);
        // Späteres Speichern der offenen Datei darf den Eintrag nicht wieder einblenden.
        if let Some(doc) = &mut app.doc {
            if path.is_none_or(|p| p == doc.path) {
                doc.hidden = true;
            }
        }
        app.refresh_menu_bar();
    });
}

/// Lädt eine Datei ins Textfeld (über Datei → Öffnen oder durch Hineinziehen). Gelesen wird
/// im Hintergrund; PDFs und Bilder laufen über die Texterkennung und können dauern.
pub(super) fn load_file(path: String) {
    // Aufnahmen werden abgeschrieben (Officeassistent).
    if audio::is_audio(&path) {
        transcribe(path);
        return;
    }
    let owner = window::visible();
    let message = if !documents::is_supported(&path) && !path.to_lowercase().ends_with(".doc") {
        Some(t("app.only_text_files"))
    } else if LOADING.swap(true, Ordering::Relaxed) {
        Some(t("app.still_loading"))
    } else {
        None
    };
    if let Some(message) = message {
        unsafe {
            MessageBoxW(owner, &HSTRING::from(message), APP_NAME, MB_ICONINFORMATION);
        }
        return;
    }
    let Some(hwnd) = with_app(|app| app.hwnd.0 as isize) else {
        return;
    };
    let edges_ai = path
        .to_lowercase()
        .ends_with(".pdf")
        .then(page_edges_provider)
        .flatten();
    window::set_title(Some(t("app.loading_title")));
    std::thread::spawn(move || {
        ocr::init_thread();
        let post = |msg: u32, wparam: usize, lparam: isize| unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd as *mut _)),
                msg,
                WPARAM(wparam),
                LPARAM(lparam),
            );
        };
        let progress = |page: u32, pages: u32| {
            post(WM_FILE_PROGRESS, page as usize, pages as isize);
            true
        };
        // Ein Fehler beim Einlesen (z. B. eine ungewöhnlich gebaute Datei) darf Hedgie nicht
        // beenden: Er wird zur Meldung „Datei lässt sich nicht lesen“.
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match edges_ai {
            // PDF mit KI-Prüfung: erst die schnelle Erkennung, dann fragt die KI nach dem Rest.
            Some(provider) => documents::pdf_pages(&path, progress).map(|(mut pages, outline)| {
                if documents::SKIP_PAGE_EDGES.load(Ordering::Relaxed) {
                    documents::strip_edges(&mut pages);
                }
                if pages.len() >= 2 {
                    if let Ok(lines) = provider.page_edges(&documents::page_edges(&pages, 3)) {
                        documents::remove_lines(&mut pages, &lines, 3);
                    }
                }
                documents::pdf_document(pages, &outline)
            }),
            None => documents::extract(&path, progress),
        }));
        let result = read
            .unwrap_or_else(|_| Err(t("app.file_unreadable").to_string()))
            .and_then(|doc| {
                if doc.text.trim().is_empty() {
                    Err(t("err.no_text_in_file").to_string())
                } else {
                    Ok(doc)
                }
            })
            .map(|doc| LoadedFile {
                key: reading::file_key(&path),
                path: path.clone(),
                text: doc.text,
                chapters: doc.chapters,
                headings: doc.headings,
            });
        *LOADED_FILE.lock().unwrap() = Some(result);
        post(WM_FILE_LOADED, 0, 0);
    });
}

/// Soll die KI beim Öffnen einer PDF Kopf- und Fußzeilen suchen? Bei einem Cloud-Anbieter nur
/// nach Rückfrage, weil dabei die Ränder jeder Seite übertragen werden.
fn page_edges_provider() -> Option<ai::Provider> {
    let provider =
        with_app(|app| (app.cfg.assistant && app.cfg.page_edges_ai).then(|| app.provider()))??;
    if !provider.is_ready() {
        return None;
    }
    if provider.kind == ai::Kind::OpenAi {
        let question = HSTRING::from(t("app.page_edges_question").replace("{}", &provider.url));
        let answer = unsafe {
            MessageBoxW(
                window::visible(),
                &question,
                APP_NAME,
                MB_YESNO | MB_ICONQUESTION,
            )
        };
        if answer != IDYES {
            return None;
        }
    }
    Some(provider)
}

pub(super) fn on_file_loaded() {
    LOADING.store(false, Ordering::Relaxed);
    window::set_title(None);
    match LOADED_FILE.lock().unwrap().take() {
        Some(Ok(file)) => {
            // Vorher den Lesestand der bisherigen Datei merken.
            with_app(|app| {
                app.stop();
                app.leave_doc();
            });
            let text = to_crlf(&file.text);
            window::set_document(&text, &doc_headings(&file.text, &file.headings));
            window::show();
            let content: Vec<u16> = text.encode_utf16().collect();
            let chapters = doc_chapters(&file.text, file.chapters, &content);
            let pos =
                with_app(|app| app.open_doc(file.path, file.key, chapters, &content)).unwrap_or(0);
            window::mark(pos, pos);
        }
        Some(Err(error)) => unsafe {
            MessageBoxW(
                window::visible(),
                &HSTRING::from(error),
                APP_NAME,
                MB_ICONINFORMATION,
            );
        },
        None => {}
    }
}

pub(super) fn open_file() {
    let mut file = [0u16; 1024];
    // Dateitypen für den Dialog, je Eintrag Name und Muster, getrennt durch Nullzeichen.
    let all: Vec<String> = documents::EXTENSIONS
        .iter()
        .map(|e| format!("*.{e}"))
        .collect();
    let all = all.join(";");
    let types = [
        (t("app.all_supported"), all.as_str()),
        ("Word (*.docx)", "*.docx"),
        ("OpenDocument (*.odt)", "*.odt"),
        ("PDF (*.pdf)", "*.pdf"),
        ("RTF (*.rtf)", "*.rtf"),
        ("E-Book (*.epub)", "*.epub"),
        ("HTML (*.html, *.htm)", "*.html;*.htm;*.xhtml"),
        (
            t("app.images"),
            "*.png;*.jpg;*.jpeg;*.bmp;*.tif;*.tiff;*.gif",
        ),
        (t("app.text_files"), "*.txt;*.md;*.csv"),
        (
            t("app.recordings"),
            "*.mp3;*.m4a;*.aac;*.wav;*.wma;*.flac;*.ogg;*.opus;*.mp4;*.m4v;*.webm",
        ),
    ];
    let mut filter = String::new();
    for (name, pattern) in types {
        filter.push_str(&format!("{name}\0{pattern}\0"));
    }
    filter.push('\0');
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
    if unsafe { GetOpenFileNameW(&mut dialog) }.as_bool() {
        let len = file
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(file.len());
        load_file(String::from_utf16_lossy(&file[..len]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_through_chapters() {
        let starts = [10, 50, 90];
        assert_eq!(chapter_step(&starts, 0, true), Some(10));
        assert_eq!(chapter_step(&starts, 50, true), Some(90));
        assert_eq!(chapter_step(&starts, 95, true), None);
        // Zurück: an den Anfang des laufenden Kapitels, direkt am Anfang ins vorige.
        assert_eq!(chapter_step(&starts, 70, false), Some(50));
        assert_eq!(chapter_step(&starts, 51, false), Some(10));
        assert_eq!(chapter_step(&starts, 10, false), None);
        assert_eq!(chapter_step(&starts, 5, false), None);
        assert_eq!(chapter_step(&[], 5, true), None);
    }

    #[test]
    fn places_chapters_in_the_text_field() {
        let text = "Vorwort\nKapitel & Ende\nText";
        let content: Vec<u16> = to_crlf(text).encode_utf16().collect();
        let chapters = vec![documents::Chapter {
            title: "Kapitel & Ende".into(),
            level: 2,
            at: 8,
        }];
        let placed = doc_chapters(text, chapters, &content);
        assert_eq!(placed[0].mark.pos, 9);
        assert_eq!(placed[0].mark.snippet, "Kapitel & Ende");
        assert_eq!(chapter_label(&placed[0]), "    Kapitel && Ende");
    }
}
