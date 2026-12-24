//! Vorleser: liest markierten Text mit den Windows-Stimmen vor.
//! Ein Thread, ein verstecktes Fenster, ein Symbol im Infobereich.

#![windows_subsystem = "windows"]
// Bewusst erlaubt: Win32-Aufrufe brauchen viele Parameter und verschachtelte Typen; die
// Byte-Schleifen mit chunks_exact bleiben, weil as_chunks erst ab Rust 1.88 existiert.
#![allow(
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::chunks_exact_to_as_chunks
)]

mod ai;
mod aicheck;
mod aisetup;
mod aivoices;
mod app_ai;
mod app_dictate;
mod app_docs;
mod app_input;
mod app_menu;
mod app_reading;
mod app_state;
mod app_system;
mod audio;
mod config;
mod dictation;
mod dictbar;
mod dictsetup;
mod docload;
mod documents;
mod export;
mod history;
mod http;
mod i18n;
mod json;
mod langdetect;
mod lexicon;
mod minipill;
mod mouse;
mod mp3;
mod ocr;
mod ollama;
mod paint;
mod pdf;
mod piper;
mod player;
mod reading;
mod richtext;
mod selection;
mod settings;
mod snip;
mod textprep;
mod theme;
mod tray;
mod tts;
mod typing;
mod update;
mod window;
mod zip;

use app_ai::{
    ai_progress_text, ai_streamer, choose_recording, correction_label, on_transcribe_done,
    open_ai_settings, open_ai_setup, open_ai_voices, summary_label, transcribe,
};
use app_dictate::{dictate_anywhere, open_dict_setup, DictTarget};
use app_input::{
    on_hotkey, on_ocr_done, on_pill_action, on_player_action, on_window_command, run,
    short_voice_name, speed_label,
};
use app_menu::{show_menu, show_selection_menu};
use app_state::*;
use app_system::{
    autostart_command, autostart_enabled, check_update_now, on_manual_update, on_update_found,
    open_settings, open_url, set_autostart, settings_values, show_about,
};
use docload::{
    chapter_label, chapter_step, forget_recent, load_file, on_file_loaded, open_file, DocChapter,
    OpenDoc,
};
use export::{export_chapters, on_wav_done, save_audio};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_NOREPEAT,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, CheckMenuRadioItem, CreateMenu, CreatePopupMenu,
    CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowW,
    GetMessageW, IsDialogMessageW, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SendMessageW, TranslateMessage, HMENU, IDYES, MB_ICONERROR,
    MB_ICONINFORMATION, MB_ICONQUESTION, MB_ICONWARNING, MB_SETFOREGROUND, MB_YESNO,
    MENU_ITEM_FLAGS, MF_BYCOMMAND, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MSG,
    SW_SHOWNORMAL, WINDOW_EX_STYLE, WM_APP, WM_COPYDATA, WM_DESTROY, WM_ENDSESSION, WM_HOTKEY,
    WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW, WS_OVERLAPPED,
};

use config::Config;
use i18n::t;
use tts::Tts;

const APP_NAME: PCWSTR = w!("Hedgie");
/// Name des Autostart-Eintrags; bleibt aus der Zeit als „Vorleser“, damit vorhandene Einträge gelten.
const RUN_VALUE: PCWSTR = w!("Vorleser");
const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");

const WM_TRAY: u32 = WM_APP + 1;
const WM_TTS: u32 = WM_APP + 2;
const WM_MOUSE_MENU: u32 = WM_APP + 3;
/// Von einer zweiten Instanz gesendet: Fenster zeigen.
const WM_SHOW_WINDOW: u32 = WM_APP + 4;
/// Die Suche nach Updates ist fertig; `wparam` = 1, wenn es eine neuere Version gibt.
const WM_UPDATE: u32 = WM_APP + 5;
/// Die Audiodatei ist geschrieben; `wparam` = 1 bei Erfolg.
const WM_WAV_DONE: u32 = WM_APP + 6;
/// Ergebnis einer von Hand gestarteten Update-Suche: `wparam` 0 = Fehler, 1 = aktuell, 2 = neuer.
const WM_UPDATE_MANUAL: u32 = WM_APP + 7;
/// Eine Datei ist gelesen; das Ergebnis liegt in `LOADED_FILE`.
const WM_FILE_LOADED: u32 = WM_APP + 8;
/// Fortschritt beim Lesen: `wparam` = Seite, `lparam` = Seitenzahl.
const WM_FILE_PROGRESS: u32 = WM_APP + 9;
/// Die Texterkennung eines Bildschirmausschnitts ist fertig; das Ergebnis liegt in `RECOGNIZED`.
const WM_OCR_DONE: u32 = WM_APP + 10;
/// Die KI ist fertig; das Ergebnis liegt in `AI_RESULT`.
const WM_AI_DONE: u32 = WM_APP + 11;
/// Fortschritt der KI: `wparam` = Schritt, `lparam` = Zahl der Schritte.
const WM_AI_PROGRESS: u32 = WM_APP + 12;
/// Diktat: Spracherkennung bereit (`wparam` 1), gescheitert (0, Text in `DICT_ERROR`) oder das
/// Mikrofon bleibt stumm (2).
const WM_DICT_READY: u32 = WM_APP + 13;
/// Diktat: neuer Text in `DICT_TEXTS`.
const WM_DICT_TEXT: u32 = WM_APP + 14;
/// Diktat: alle Abschnitte erkannt, die Erkennung ist beendet.
const WM_DICT_DONE: u32 = WM_APP + 15;
/// Einrichtungsassistent der KI öffnen (nach dem Einschalten im Installer).
const WM_OPEN_AI_SETUP: u32 = WM_APP + 16;
/// Abschrift einer Aufnahme: Fortschritt in Prozent (`wparam`).
const WM_TRANSCRIBE_PROGRESS: u32 = WM_APP + 17;
/// Abschrift fertig, Ergebnis in `TRANSCRIPT`.
const WM_TRANSCRIBE_DONE: u32 = WM_APP + 18;
/// Die KI hat weitergeschrieben; der bisherige Text steht in `AI_PARTIAL`.
const WM_AI_DELTA: u32 = WM_APP + 19;
/// Kapitelweiser Export: Kapitel `wParam` von `lParam` wird gespeichert.
const WM_EXPORT_PROGRESS: u32 = WM_APP + 20;
/// Kennung der Update-Meldung im Infobereich.
const BALLOON_UPDATE: u32 = 1;
/// Klick auf eine Meldung im Infobereich (NIN_BALLOONUSERCLICK).
const BALLOON_CLICKED: u32 = 0x0405;

const MAIN_CLASS: PCWSTR = w!("VorleserFenster");
/// Mit diesem Argument (Autostart) bleibt das Fenster beim Start zu.
const ARG_TRAY: &str = "--tray";
/// Wie Windows' ASFW_ANY: jeder Prozess darf das Vordergrundfenster setzen.
const ANY_PROCESS: u32 = u32::MAX;

const HOTKEY_READ: i32 = 1;
const HOTKEY_PAUSE: i32 = 2;
const HOTKEY_MENU: i32 = 3;
const HOTKEY_OCR: i32 = 4;
const HOTKEY_DICTATE: i32 = 5;
const HOTKEY_FASTER: i32 = 6;
const HOTKEY_SLOWER: i32 = 7;
const HOTKEY_LOUDER: i32 = 8;
const HOTKEY_QUIETER: i32 = 9;

const CMD_READ_SELECTION: u32 = 1;
const CMD_READ_CLIPBOARD: u32 = 2;
const CMD_PAUSE: u32 = 3;
const CMD_STOP: u32 = 4;
const CMD_QUIT: u32 = 6;
const CMD_OPEN: u32 = 7;
const CMD_ABOUT: u32 = 8;
const CMD_SETTINGS: u32 = 9;
const CMD_UPDATE: u32 = 10;
const CMD_AI_VOICES: u32 = 11;
const CMD_RECENT: u32 = 5100;
const CMD_RECENT_CLEAR: u32 = 49;
const CMD_OPEN_FILE: u32 = 12;
const CMD_SAVE_WAV: u32 = 13;
const CMD_CLOSE_WINDOW: u32 = 14;
const CMD_UNDO: u32 = 15;
const CMD_CUT: u32 = 16;
const CMD_COPY: u32 = 17;
const CMD_PASTE: u32 = 18;
const CMD_SELECT_ALL: u32 = 19;
const CMD_CLEAN: u32 = 20;
const CMD_CLEAR: u32 = 21;
const CMD_READ_WINDOW: u32 = 22;
const CMD_TOPMOST: u32 = 24;
const CMD_MANUAL: u32 = 25;
const CMD_CHECK_UPDATE: u32 = 26;
const CMD_REPORT: u32 = 27;
const CMD_PREV: u32 = 28;
const CMD_NEXT: u32 = 29;
const CMD_SCREEN_OCR: u32 = 30;
const CMD_GUIDE_SHOW: u32 = 31;
const CMD_GUIDE_READ: u32 = 32;
const CMD_SUMMARIZE: u32 = 34;
const CMD_READ_RESULT: u32 = 35;
const CMD_AI_SETTINGS: u32 = 36;
const CMD_DICTATE: u32 = 37;
const CMD_CORRECT: u32 = 38;
const CMD_TRANSCRIBE: u32 = 42;
const CMD_HISTORY_CLEAR: u32 = 43;
const CMD_NEXT_CHAPTER: u32 = 44;
const CMD_PREV_CHAPTER: u32 = 45;
/// Gehe zu Kapitel: `CMD_CHAPTER` + Nummer (höchstens [`CHAPTER_LIMIT`] Kapitel).
const CMD_CHAPTER: u32 = 4000;
const CHAPTER_LIMIT: usize = 1000;
const CMD_BOOKMARK_ADD: u32 = 46;
const CMD_BOOKMARK_CLEAR: u32 = 47;
const CMD_EXPORT_CHAPTERS: u32 = 48;
/// Gehe zu Lesezeichen: `CMD_BOOKMARK` + Nummer in [`OpenDoc::bookmarks`].
const CMD_BOOKMARK: u32 = 5000;
/// Letzte Diktate: `CMD_HISTORY` + Nummer (neuestes zuerst) kopiert es in die Zwischenablage.
const CMD_HISTORY: u32 = 3800;
/// Korrekturstufe: `CMD_CORRECTION_MODE` + Nummer.
const CMD_CORRECTION_MODE: u32 = 3600;
/// Art der Zusammenfassung: `CMD_SUMMARY_MODE` + Nummer.
const CMD_SUMMARY_MODE: u32 = 3500;

/// Registrierungswert, mit dem der Installer den Officeassistenten einschaltet.
const INSTALLER_KEY: PCWSTR = w!(r"Software\Beseco\Vorleser");
const CMD_RATE: u32 = 100;
const CMD_VOICE: u32 = 1000;
/// Sprache der Oberfläche: `CMD_LANGUAGE` = automatisch, danach eine Nummer je Sprache.
const CMD_LANGUAGE: u32 = 3000;

const MANUAL_URL: &str = "https://github.com/Beseco/beseco-vorleser#readme";
const MANUAL_URL_EN: &str = "https://github.com/Beseco/beseco-vorleser/blob/main/README.en.md";
const REPORT_URL: &str = "https://github.com/Beseco/beseco-vorleser/issues/new/choose";

/// SAPI-Geschwindigkeit und Schlüssel des Namens.
const RATES: [(i32, &str); 9] = [
    (-6, "rate.very_slow"),
    (-4, "rate.slow"),
    (-2, "rate.slightly_slower"),
    (0, "rate.normal"),
    (2, "rate.slightly_faster"),
    (4, "rate.fast"),
    (6, "rate.faster"),
    (8, "rate.very_fast"),
    (10, "rate.maximum"),
];

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY => on_hotkey(hwnd, wparam.0 as i32),
        WM_TRAY => match lparam.0 as u32 {
            WM_RBUTTONUP => show_menu(hwnd, None),
            BALLOON_CLICKED => {
                if tray::take_balloon_tag() == BALLOON_UPDATE {
                    open_url(update::RELEASES_URL);
                }
            }
            WM_LBUTTONUP => {
                if with_app(|app| app.state != State::Idle) == Some(true) {
                    with_app(App::toggle_pause);
                } else {
                    window::show();
                }
            }
            _ => {}
        },
        WM_MOUSE_MENU => show_selection_menu(hwnd),
        WM_SHOW_WINDOW => window::show(),
        WM_COPYDATA => {
            let data = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
            if data.dwData == COPYDATA_OPEN_FILE && !data.lpData.is_null() {
                let units = unsafe {
                    std::slice::from_raw_parts(data.lpData as *const u16, data.cbData as usize / 2)
                };
                load_file(String::from_utf16_lossy(units));
            }
            return LRESULT(1);
        }
        WM_UPDATE => {
            if wparam.0 == 1 {
                on_update_found();
            } else {
                with_app(|app| {
                    app.cfg.last_update_check = update::last_check();
                    app.cfg.save();
                });
            }
        }
        WM_WAV_DONE => on_wav_done(wparam.0 == 1),
        WM_UPDATE_MANUAL => on_manual_update(wparam.0),
        WM_FILE_LOADED => on_file_loaded(),
        WM_FILE_PROGRESS => {
            let title = t("app.loading_page")
                .replacen("{}", &wparam.0.to_string(), 1)
                .replacen("{}", &lparam.0.to_string(), 1);
            window::set_title(Some(&title));
        }
        WM_OCR_DONE => on_ocr_done(),
        WM_AI_DONE => {
            with_app(App::on_ai_done);
        }
        WM_DICT_READY => {
            with_app(|app| app.on_dict_ready(wparam.0));
        }
        WM_DICT_TEXT => {
            with_app(App::on_dict_text);
        }
        WM_DICT_DONE => {
            with_app(App::on_dict_done);
        }
        WM_TRANSCRIBE_PROGRESS => {
            window::set_title(Some(
                &t("audio.progress").replace("{}", &wparam.0.min(100).to_string()),
            ));
        }
        WM_TRANSCRIBE_DONE => on_transcribe_done(),
        WM_EXPORT_PROGRESS => {
            let title = t("app.exporting_chapter")
                .replacen("{}", &wparam.0.to_string(), 1)
                .replacen("{}", &lparam.0.to_string(), 1);
            window::set_title(Some(&title));
        }
        WM_AI_DELTA if wparam.0 == 1 => {
            // Der Anbieter ist ausgelastet; der Vorleser wartet und versucht es dann erneut.
            let seconds = ai::RETRY_WAIT.load(Ordering::Relaxed);
            if AI_BUSY.load(Ordering::Relaxed) && seconds > 0 {
                AI_RETRY_SHOWN.store(true, Ordering::Relaxed);
                window::set_title(Some(&t("app.ai_retry").replace("{}", &seconds.to_string())));
            }
        }
        WM_AI_DELTA => {
            if AI_RETRY_SHOWN.swap(false, Ordering::Relaxed) {
                window::set_title(Some(t(if AI_CORRECTING.load(Ordering::Relaxed) {
                    "app.ai_correcting"
                } else {
                    "app.ai_working"
                })));
            }
            if AI_BUSY.load(Ordering::Relaxed) && !AI_FOR_PROGRAM.load(Ordering::Relaxed) {
                window::set_result_live(&to_crlf(&ai::clean_answer(&AI_PARTIAL.lock().unwrap())));
            }
        }
        WM_OPEN_AI_SETUP => {
            window::show();
            open_ai_setup();
        }
        WM_AI_PROGRESS => {
            let (step, steps) = (wparam.0, lparam.0 as usize);
            if AI_BUSY.load(Ordering::Relaxed) && !AI_FOR_PROGRAM.load(Ordering::Relaxed) {
                if let Some(text) = ai_progress_text(step, steps) {
                    window::set_result_live(&to_crlf(&text));
                }
            }
            let title = t("app.ai_working_part")
                .replacen("{}", &wparam.0.to_string(), 1)
                .replacen("{}", &lparam.0.to_string(), 1);
            window::set_title(Some(&title));
        }
        WM_TTS => {
            with_app(|app| {
                let progress = app.tts.poll();
                if let Some((start, len)) = progress.word {
                    app.on_word(start, len);
                }
                if let Some(result) = progress.finished {
                    app.on_finished(result);
                }
            });
        }
        // Auch beim Abmelden oder Herunterfahren den Text für später merken.
        WM_ENDSESSION if wparam.0 != 0 => {
            with_app(App::save_session);
        }
        WM_DESTROY => {
            with_app(App::save_session);
            tray::remove(hwnd);
            unsafe { PostQuitMessage(0) };
        }
        _ if msg != 0 && msg == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            with_app(|app| app.add_icon());
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
}
/// Kennung von `WM_COPYDATA`, mit der eine zweite Instanz eine Datei zum Öffnen übergibt.
const COPYDATA_OPEN_FILE: usize = 0x564F_524C;

/// Die beim Start übergebene Datei (erstes Argument, das keine Option ist).
fn file_argument() -> Option<String> {
    std::env::args().skip(1).find(|arg| !arg.starts_with("--"))
}

fn main() {
    unsafe {
        // Nur eine Instanz; das Handle bleibt bis zum Prozessende offen.
        let test = std::env::var_os("VORLESER_TEST").is_some();
        TEST_MODE.store(test, Ordering::Relaxed);
        // Mit VORLESER_TEST_DATA darf ein Testlauf schreiben; APPDATA zeigt dann auf einen Testordner.
        if test && std::env::var_os("VORLESER_TEST_DATA").is_none() {
            config::set_read_only();
        }
        let name = if test {
            w!("Local\\Vorleser.Test")
        } else {
            w!("Local\\Vorleser.Instanz")
        };
        let _mutex = CreateMutexW(None, true, name);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Das Programm läuft schon: dessen Fenster zeigen bzw. ihm die Datei übergeben,
            // statt ein zweites Mal zu starten.
            if let Ok(running) = FindWindowW(MAIN_CLASS, APP_NAME) {
                let _ = AllowSetForegroundWindow(ANY_PROCESS);
                match file_argument() {
                    Some(path) => {
                        let wide: Vec<u16> = path.encode_utf16().collect();
                        let data = COPYDATASTRUCT {
                            dwData: COPYDATA_OPEN_FILE,
                            cbData: (wide.len() * 2) as u32,
                            lpData: wide.as_ptr() as *mut _,
                        };
                        SendMessageW(
                            running,
                            WM_COPYDATA,
                            Some(WPARAM(0)),
                            Some(LPARAM(&data as *const _ as isize)),
                        );
                    }
                    None => {
                        let _ = PostMessageW(Some(running), WM_SHOW_WINDOW, WPARAM(0), LPARAM(0));
                    }
                }
            }
            return;
        }
        // Sonst zeichnet Windows das Menü auf hochauflösenden Bildschirmen unscharf.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        let Ok(instance) = GetModuleHandleW(None) else {
            return;
        };
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: MAIN_CLASS,
            ..Default::default()
        };
        RegisterClassW(&class);
        // Verstecktes Top-Level-Fenster statt Message-only-Fenster, damit "TaskbarCreated" ankommt.
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class.lpszClassName,
            APP_NAME,
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        ) else {
            return;
        };
        TASKBAR_CREATED.store(
            RegisterWindowMessageW(w!("TaskbarCreated")),
            Ordering::Relaxed,
        );

        // Die Sprache muss feststehen, bevor das Fenster seine Beschriftungen bekommt.
        // Im Testlauf lässt sich die Sprache über VORLESER_LANG vorgeben (für Screenshots).
        crate::lexicon::load();
        let saved = Config::load();
        let language = std::env::var("VORLESER_LANG")
            .ok()
            .filter(|_| test)
            .unwrap_or(saved.language);
        i18n::init(&language);
        theme::set_choice(&saved.theme);
        window::enable_visual_styles();
        let dialog =
            window::create(tray::load_icon(), on_window_command, load_file).unwrap_or_default();
        // Tastenkürzel des Fensters; Strg+Z, X, C und V erledigt das Textfeld selbst.
        const CONTROL: u8 = 0x08 | 0x01; // FCONTROL | FVIRTKEY
        const KEY: u8 = 0x01; // FVIRTKEY
        const ALT: u8 = 0x10 | 0x01; // FALT | FVIRTKEY
        const SHIFT: u8 = 0x04 | 0x01; // FSHIFT | FVIRTKEY
        window::set_accelerators(&[
            (CONTROL, b'O' as u16, CMD_OPEN_FILE),
            (CONTROL, b'S' as u16, CMD_SAVE_WAV),
            (CONTROL, b'A' as u16, CMD_SELECT_ALL),
            (KEY, 0x74, CMD_READ_WINDOW),  // F5
            (KEY, 0x75, CMD_PAUSE),        // F6
            (KEY, 0x76, CMD_STOP),         // F7
            (ALT, 0x25, CMD_PREV),         // Alt+Links
            (ALT, 0x27, CMD_NEXT),         // Alt+Rechts
            (ALT, 0x22, CMD_NEXT_CHAPTER), // Alt+Bild ab
            (ALT, 0x21, CMD_PREV_CHAPTER), // Alt+Bild auf
            (CONTROL, b'D' as u16, CMD_BOOKMARK_ADD),
            (KEY, 0x78, CMD_SUMMARIZE),     // F9
            (SHIFT, 0x78, CMD_READ_RESULT), // Umschalt+F9
            (KEY, 0x77, CMD_DICTATE),       // F8
            (SHIFT, 0x77, CMD_CORRECT),     // Umschalt+F8
            (CONTROL, 0xBC, CMD_SETTINGS),  // Strg+Komma
        ]);

        match App::new(hwnd) {
            Ok(app) => APP.with(|cell| *cell.borrow_mut() = Some(app)),
            Err(e) => {
                let text = HSTRING::from(format!("{}\n\n{e}", t("app.windows_speech_output_sapi")));
                MessageBoxW(None, &text, APP_NAME, MB_ICONERROR);
                return;
            }
        }

        with_app(|app| app.restore_session());
        // Von Hand gestartet öffnet sich das Fenster; der Autostart bleibt still im Infobereich.
        if !std::env::args().any(|arg| arg == ARG_TRAY) {
            window::show();
        } else {
            with_app(|app| app.update_pill());
        }
        // „Öffnen mit Vorleser“ bzw. vorleser.exe <Datei>
        if let Some(path) = file_argument() {
            load_file(path);
        }
        // Ergänzt bei einem Autostart-Eintrag für genau diese Datei das Argument --tray (ältere
        // Versionen trugen es nicht ein). Einträge für andere Kopien bleiben unangetastet.
        if let (Some(command), Ok(exe), false) =
            (autostart_command(), std::env::current_exe(), test)
        {
            let own = command
                .to_lowercase()
                .contains(&exe.display().to_string().to_lowercase());
            if own && !command.contains(ARG_TRAY) {
                set_autostart(true);
            }
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if window::translate_accelerator(&msg) {
                continue;
            }
            // Tab, Eingabe und Esc im Fenster wie in einem Dialog behandeln.
            let handled = settings::handle().is_some_and(|s| IsDialogMessageW(s, &msg).as_bool())
                || aivoices::handle().is_some_and(|s| IsDialogMessageW(s, &msg).as_bool())
                || dictsetup::handle().is_some_and(|s| IsDialogMessageW(s, &msg).as_bool())
                || aisetup::handle().is_some_and(|s| IsDialogMessageW(s, &msg).as_bool())
                || IsDialogMessageW(dialog, &msg).as_bool();
            if !handled {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        // Erst nach der Schleife freigeben, solange COM noch initialisiert ist.
        APP.with(|cell| cell.borrow_mut().take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_menu::recent_menu;

    #[test]
    fn recent_menu_disables_placeholder_and_routes_commands() {
        use windows::Win32::UI::WindowsAndMessaging::{
            DestroyMenu, GetMenuItemCount, GetMenuItemID, GetMenuState, MF_BYPOSITION,
        };
        let base = window::MENU_BASE;
        unsafe {
            let empty = recent_menu(base, &[]);
            assert_eq!(GetMenuItemCount(Some(empty)), 1);
            assert_ne!(GetMenuState(empty, 0, MF_BYPOSITION) & MF_GRAYED.0, 0);
            DestroyMenu(empty).unwrap();
            let menu = recent_menu(base, &["A&B.txt".into(), "B.txt".into()]);
            assert_eq!(GetMenuItemCount(Some(menu)), 4);
            assert_eq!(GetMenuItemID(menu, 0), base + CMD_RECENT);
            assert_eq!(GetMenuItemID(menu, 1), base + CMD_RECENT + 1);
            assert_eq!(GetMenuItemID(menu, 3), base + CMD_RECENT_CLEAR);
            DestroyMenu(menu).unwrap();
        }
    }

    #[test]
    fn shortens_voice_names() {
        assert_eq!(
            short_voice_name("Microsoft Hedda Desktop - German"),
            "Hedda"
        );
        assert_eq!(
            short_voice_name("Microsoft Katja - German (Germany)"),
            "Katja"
        );
        assert_eq!(short_voice_name("Thorsten HD (KI-Stimme)"), "Thorsten HD");
    }

    #[test]
    fn labels_speeds() {
        i18n::init("de");
        assert_eq!(speed_label(0), "1,0×");
        assert_eq!(speed_label(2), "1,2×");
        assert_eq!(speed_label(-6), "0,5×");
    }
}
