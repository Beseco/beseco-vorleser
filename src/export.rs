//! Text als Audiodatei oder kapitelweise als Hörbuch speichern.

use crate::{
    mp3, reading, t, tts, window, with_app, APP_NAME, PENDING_WAV, WM_EXPORT_PROGRESS, WM_WAV_DONE,
};
use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Controls::Dialogs::{
    GetSaveFileNameW, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, PostMessageW, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_YESNO,
};

/// Fragt nach einem Dateinamen und schreibt den Text des Fensters als MP3- oder WAV-Datei.
pub(super) fn save_audio() {
    let owner = window::visible();
    let Some(text) = window::text() else {
        unsafe {
            MessageBoxW(
                owner,
                &HSTRING::from(t("app.text_field_empty")),
                APP_NAME,
                MB_ICONINFORMATION,
            );
        }
        return;
    };
    let mut file = [0u16; 520];
    for (slot, unit) in file.iter_mut().zip("Hedgie.mp3".encode_utf16()) {
        *slot = unit;
    }
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner.unwrap_or_default(),
        lpstrFilter: w!("MP3 (*.mp3)\0*.mp3\0WAV (*.wav)\0*.wav\0"),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        // Ohne angegebene Endung hängt der Dialog die des gewählten Dateityps an.
        lpstrDefExt: w!("mp3"),
        Flags: OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    if !unsafe { GetSaveFileNameW(&mut dialog) }.as_bool() {
        return;
    }
    let len = file
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(file.len());
    let path = String::from_utf16_lossy(&file[..len]);
    let Some((hwnd, voice, rate, text)) = with_app(|app| {
        (
            app.hwnd.0 as isize,
            app.tts.current_voice_id(),
            app.tts.current_rate(),
            app.prepare(text),
        )
    }) else {
        return;
    };
    // Die Synthese läuft auf einem eigenen Thread, damit das Fenster bedienbar bleibt.
    PENDING_WAV.with(|cell| *cell.borrow_mut() = Some(path.clone()));
    window::set_title(Some(t("app.saving_title")));
    with_app(|app| app.refresh_menu_bar());
    std::thread::spawn(move || {
        let saved = unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let mp3 = path.to_lowercase().ends_with(".mp3");
            if mp3 {
                save_mp3(voice.as_deref(), rate, &text, &path)
            } else {
                tts::save_wav(voice.as_deref(), rate, &text, &path).is_ok()
            }
        };
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd as *mut _)),
                WM_WAV_DONE,
                WPARAM(saved as usize),
                LPARAM(0),
            );
        }
    });
}

/// Spricht `text` in eine MP3-Datei. Erst als WAV in einen eigenen Ordner, dann umwandeln. Nicht
/// in %TEMP%: Dort halten manche Virenscanner (Trend Micro Apex One) solche Zwischendateien für
/// Ransomware. COM muss auf dem Thread schon laufen.
fn save_mp3(voice: Option<&str>, rate: i32, text: &str, path: &str) -> bool {
    let cache = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Vorleser")
        .join("cache");
    let _ = std::fs::create_dir_all(&cache);
    let wav = cache.join("export.wav");
    let saved = tts::save_wav(voice, rate, text, &wav.to_string_lossy()).is_ok()
        && mp3::wav_to_mp3(&wav, path).is_ok();
    let _ = std::fs::remove_file(&wav);
    saved
}

/// Ein Stück Text für den kapitelweisen Export.
#[derive(Debug, PartialEq)]
struct ExportPart {
    title: String,
    start: u32,
    end: u32,
}

/// Teilt den Text an den Kapiteln (Position, Ebene, Titel) für den Export. Geteilt wird an der
/// obersten Ebene, die mindestens zwei Kapitel hat (sonst an allen). Text vor dem ersten Kapitel
/// wird ein eigenes Stück `intro`; Stücke ohne Text fallen weg.
fn export_parts(content: &[u16], chapters: &[(u32, u8, String)], intro: &str) -> Vec<ExportPart> {
    let len = content.len() as u32;
    let level = (1..=3)
        .find(|l| chapters.iter().filter(|c| c.1 <= *l).count() >= 2)
        .unwrap_or(3);
    let mut starts: Vec<(u32, &str)> = chapters
        .iter()
        .filter(|c| c.1 <= level)
        .map(|c| (c.0.min(len), c.2.as_str()))
        .collect();
    starts.sort_by_key(|s| s.0);
    starts.dedup_by_key(|s| s.0);
    if starts.first().is_some_and(|s| s.0 > 0) {
        starts.insert(0, (0, intro));
    }
    let has_text = |start: u32, end: u32| {
        String::from_utf16_lossy(&content[start as usize..end as usize])
            .chars()
            .any(char::is_alphanumeric)
    };
    let mut parts = Vec::new();
    for (i, (start, title)) in starts.iter().enumerate() {
        let end = starts.get(i + 1).map_or(len, |next| next.0);
        if has_text(*start, end) {
            parts.push(ExportPart {
                title: title.to_string(),
                start: *start,
                end,
            });
        }
    }
    parts
}

/// Dateiname für ein Kapitel: „<Name> - 03 - <Titel>.mp3“, ohne Zeichen, die Windows in
/// Dateinamen nicht erlaubt.
fn chapter_file_name(stem: &str, number: usize, total: usize, title: &str) -> String {
    let width = total.to_string().len().max(2);
    let title: String = title
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                ' '
            } else {
                c
            }
        })
        .take(60)
        .collect();
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = title.trim_end_matches(['.', ' ']);
    if title.is_empty() {
        format!("{stem} - {number:0width$}.mp3")
    } else {
        format!("{stem} - {number:0width$} - {title}.mp3")
    }
}

/// Speichert jedes Kapitel als eigene MP3-Datei im Ordner der gewählten Datei; ihr Name wird zum
/// Anfang der Dateinamen. Titel, Name und Nummer kommen als ID3-Tag in die Dateien.
pub(super) fn export_chapters() {
    let owner = window::visible();
    let Some(source) = window::source() else {
        return;
    };
    let Some((parts, name)) = with_app(|app| {
        let chapters: Vec<(u32, u8, String)> = app
            .chapters
            .iter()
            .map(|c| {
                (
                    reading::find_mark(&source.content, &c.mark),
                    c.level,
                    c.title.clone(),
                )
            })
            .collect();
        let name = app.doc.as_ref().and_then(|doc| {
            std::path::Path::new(&doc.path)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
        });
        (
            export_parts(&source.content, &chapters, t("app.chapter_intro")),
            name.unwrap_or_else(|| "Hedgie".to_string()),
        )
    }) else {
        return;
    };
    if parts.is_empty() {
        unsafe {
            MessageBoxW(
                owner,
                &HSTRING::from(t("app.text_field_empty")),
                APP_NAME,
                MB_ICONINFORMATION,
            );
        }
        return;
    }
    let mut file = [0u16; 520];
    let suggestion: String = name
        .chars()
        .map(|c| if "<>:\"/\\|?*".contains(c) { ' ' } else { c })
        .take(200)
        .collect();
    for (slot, unit) in file
        .iter_mut()
        .zip(format!("{suggestion}.mp3").encode_utf16())
    {
        *slot = unit;
    }
    let title = HSTRING::from(t("app.export_chapters_title"));
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner.unwrap_or_default(),
        lpstrFilter: w!("MP3 (*.mp3)\0*.mp3\0"),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        lpstrDefExt: w!("mp3"),
        Flags: OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    if !unsafe { GetSaveFileNameW(&mut dialog) }.as_bool() {
        return;
    }
    let len = file
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(file.len());
    let chosen = std::path::PathBuf::from(String::from_utf16_lossy(&file[..len]));
    let folder = chosen
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_default();
    let stem = chosen
        .file_stem()
        .map_or_else(|| name.clone(), |s| s.to_string_lossy().into_owned());
    let total = parts.len();
    let files: Vec<String> = parts
        .iter()
        .enumerate()
        .map(|(i, part)| {
            folder
                .join(chapter_file_name(&stem, i + 1, total, &part.title))
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    if files.iter().any(|f| std::path::Path::new(f).exists()) {
        let question =
            HSTRING::from(t("app.export_overwrite").replace("{}", &folder.to_string_lossy()));
        if unsafe { MessageBoxW(owner, &question, APP_NAME, MB_YESNO | MB_ICONQUESTION) } != IDYES {
            return;
        }
    }
    let Some((hwnd, voice, rate, texts)) = with_app(|app| {
        let texts: Vec<String> = parts
            .iter()
            .map(|p| {
                app.prepare(String::from_utf16_lossy(
                    &source.content[p.start as usize..p.end as usize],
                ))
            })
            .collect();
        (
            app.hwnd.0 as isize,
            app.tts.current_voice_id(),
            app.tts.current_rate(),
            texts,
        )
    }) else {
        return;
    };
    let titles: Vec<String> = parts.into_iter().map(|p| p.title).collect();
    PENDING_WAV.with(|cell| *cell.borrow_mut() = Some(folder.to_string_lossy().into_owned()));
    window::set_title(Some(t("app.saving_title")));
    with_app(|app| app.refresh_menu_bar());
    std::thread::spawn(move || {
        let post = |msg: u32, wparam: usize, lparam: isize| unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd as *mut _)),
                msg,
                WPARAM(wparam),
                LPARAM(lparam),
            );
        };
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let mut saved = true;
        for (i, ((text, title), path)) in texts.iter().zip(&titles).zip(&files).enumerate() {
            post(WM_EXPORT_PROGRESS, i + 1, total as isize);
            if !save_mp3(voice.as_deref(), rate, text, path) {
                saved = false;
                break;
            }
            let _ = mp3::tag_file(path, title, &stem, i + 1, total);
        }
        post(WM_WAV_DONE, saved as usize, 0);
    });
}

pub(super) fn on_wav_done(saved: bool) {
    window::set_title(None);
    let path = PENDING_WAV
        .with(|cell| cell.borrow_mut().take())
        .unwrap_or_default();
    with_app(|app| app.refresh_menu_bar());
    let (message, icon) = if saved {
        (format!("{}\n{path}", t("app.saved")), MB_ICONINFORMATION)
    } else {
        (t("app.audio_file_could_not").to_string(), MB_ICONERROR)
    };
    unsafe {
        MessageBoxW(window::visible(), &HSTRING::from(message), APP_NAME, icon);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_text_for_chapter_export() {
        let text: Vec<u16> = "Vorwort. Eins: Text. Eins-a. Zwei: Text."
            .encode_utf16()
            .collect();
        let chapter = |pos: u32, level: u8, title: &str| (pos, level, title.to_string());
        let chapters = [
            chapter(9, 1, "Eins"),
            chapter(21, 2, "Eins-a"),
            chapter(29, 1, "Zwei"),
        ];
        let part = |title: &str, start: u32, end: u32| ExportPart {
            title: title.into(),
            start,
            end,
        };
        // Geteilt wird an Ebene 1; der Text davor wird ein eigenes Stück.
        assert_eq!(
            export_parts(&text, &chapters, "Anfang"),
            vec![
                part("Anfang", 0, 9),
                part("Eins", 9, 29),
                part("Zwei", 29, 40)
            ]
        );
        // Nur ein Kapitel auf Ebene 1: dann an Ebene 2.
        let chapters = [
            chapter(0, 1, "Buch"),
            chapter(9, 2, "Eins"),
            chapter(29, 2, "Zwei"),
        ];
        assert_eq!(
            export_parts(&text, &chapters, "Anfang"),
            vec![
                part("Buch", 0, 9),
                part("Eins", 9, 29),
                part("Zwei", 29, 40)
            ]
        );
        // Leere Stücke fallen weg.
        let blank: Vec<u16> = "  \r\nText".encode_utf16().collect();
        assert_eq!(
            export_parts(&blank, &[chapter(4, 1, "A")], "Anfang"),
            vec![part("A", 4, 8)]
        );
    }

    #[test]
    fn names_chapter_files() {
        assert_eq!(
            chapter_file_name("Buch", 3, 12, "Kapitel 3: Wer? Was/Wie..."),
            "Buch - 03 - Kapitel 3 Wer Was Wie.mp3"
        );
        assert_eq!(
            chapter_file_name("Buch", 7, 120, "A\tB"),
            "Buch - 007 - A B.mp3"
        );
        assert_eq!(chapter_file_name("Buch", 1, 2, "???"), "Buch - 01.mp3");
    }
}
