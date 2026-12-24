//! Zustand des Programms: `App`, Mitlesen-Position, gemeinsame Schalter, Start und Einstellungen.

use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum State {
    Idle,
    Speaking,
    Paused,
}

pub(super) struct App {
    pub(super) hwnd: HWND,
    pub(super) tts: Tts,
    pub(super) cfg: Config,
    pub(super) state: State,
    /// Aktueller Text für genau einen neuen Versuch, falls die Stimme mit einem Fehler abbricht.
    pub(super) retry: Option<String>,
    /// Mitlesen: Der gesprochene Text steht im Fenster; das aktuelle Wort wird dort markiert.
    pub(super) follow: Option<Follow>,
    /// Laufendes Diktat (Mikrofon); beim Verwerfen endet die Aufnahme.
    pub(super) dictation: Option<dictation::Recorder>,
    pub(super) dict_target: DictTarget,
    /// Was in diesem Diktat in ein anderes Programm getippt wurde (für „Korrigieren“).
    pub(super) dict_typed: String,
    /// „Korrigieren“ wurde während des Diktats gedrückt: nach dem letzten Abschnitt korrigieren.
    pub(super) dict_correct_pending: bool,
    /// ✓ in der Diktier-Pille: diesmal nicht automatisch korrigieren.
    pub(super) dict_skip_correct: bool,
    /// Das ganze Diktat dieser Runde (für „Letzte Diktate“ und zum Vorlesen).
    pub(super) dict_session: String,
    /// Vorlesen wurde während des Diktats gedrückt: nach dem letzten Abschnitt vorlesen.
    pub(super) dict_read_pending: bool,
    /// Das Diktat wird gerade vorgelesen; danach wartet die Pille auf ✓ oder ✨.
    pub(super) dict_reading_back: bool,
    /// Erkannter Text, der noch nicht getippt ist, weil das Zielprogramm nicht vorn war.
    pub(super) dict_waiting: Vec<String>,
    /// Der Mini-Player begleitet das laufende Vorlesen (Text von außen, Fenster zu).
    pub(super) player_on: bool,
    /// Satzanfänge des Textes, den der Player begleitet (für „Satz 2 von 5“).
    pub(super) player_sentences: Vec<u32>,
    /// Für den laufenden Text ist vorübergehend eine Stimme passend zu seiner Sprache gewählt;
    /// hier steht die Stimme, die danach wieder gilt.
    pub(super) temp_voice: Option<String>,
    /// Die Datei, deren Text im Fenster steht (für Lesestand und Lesezeichen).
    pub(super) doc: Option<OpenDoc>,
    /// Kapitel des Textes im Fenster (leer, wenn die Datei keine erkennen ließ).
    pub(super) chapters: Vec<DocChapter>,
}

#[derive(Clone, Copy)]
pub(super) struct Follow {
    /// Position des gesprochenen Textes im Textfeld.
    pub(super) base: u32,
    /// Markierung, die nach dem Vorlesen wiederhergestellt wird.
    pub(super) restore: (u32, u32),
    /// Zuletzt gemeldetes Wort bzw. Satz, im Textfeld.
    pub(super) pos: u32,
    /// Ende des vorzulesenden Bereichs im Textfeld.
    pub(super) end: u32,
    /// Das Textfeld, in dem mitgelesen wird.
    pub(super) pane: window::Pane,
}

impl Follow {
    pub(super) fn new(base: u32, end: u32, restore: (u32, u32)) -> Follow {
        Follow {
            base,
            restore,
            pos: base,
            end,
            pane: window::Pane::Text,
        }
    }

    pub(super) fn in_pane(self, pane: window::Pane) -> Follow {
        Follow { pane, ..self }
    }
}

/// Zeilenenden so, wie das Textfeld sie speichert. Der gesprochene Text muss zeichengenau dem
/// angezeigten entsprechen, sonst trifft die Markierung beim Mitlesen das falsche Wort.
pub(super) fn to_crlf(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n")
}

thread_local! {
    pub(super) static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Nachricht, mit der der Explorer nach einem Neustart zum erneuten Anlegen des Symbols auffordert.
pub(super) static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

/// Testlauf neben einer laufenden Instanz (Umgebungsvariable `VORLESER_TEST`): eigene
/// Instanzsperre, keine globalen Tastenkombinationen, kein Maus-Auslöser, kein Ton, keine
/// gespeicherten Einstellungen.
pub(super) static TEST_MODE: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Ziel der gerade geschriebenen Audiodatei.
    pub(super) static PENDING_WAV: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Ergebnis der Texterkennung eines Ausschnitts.
pub(super) static RECOGNIZED: std::sync::Mutex<Option<Result<String, String>>> =
    std::sync::Mutex::new(None);
pub(super) static AI_RESULT: std::sync::Mutex<Option<Result<String, String>>> =
    std::sync::Mutex::new(None);
/// Die KI arbeitet gerade.
pub(super) static AI_BUSY: AtomicBool = AtomicBool::new(false);
/// Woran die KI gerade arbeitet: Zusammenfassung (false) oder Korrektur (true).
pub(super) static AI_CORRECTING: AtomicBool = AtomicBool::new(false);
/// Erkannter Text des Diktats, der noch ins Fenster muss.
pub(super) static DICT_TEXTS: std::sync::Mutex<std::collections::VecDeque<String>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());
pub(super) static DICT_ERROR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
/// „Abbrechen“ während die KI schreibt.
pub(super) static AI_CANCEL: AtomicBool = AtomicBool::new(false);
/// Bisher geschriebener Text der KI (für die Anzeige beim Schreiben).
/// Im Fenstertitel steht gerade der Hinweis auf einen erneuten Versuch.
pub(super) static AI_RETRY_SHOWN: AtomicBool = AtomicBool::new(false);
pub(super) static AI_PARTIAL: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
/// Liefert zum Streaming der KI: merkt sich den Text, meldet ihn höchstens alle 120 ms ans
/// Fenster und sagt, ob weitergeschrieben werden soll.
/// Zeitpunkt, zu dem die laufende Zusammenfassung begann (für die Restzeit).
pub(super) static AI_STARTED: std::sync::Mutex<Option<std::time::Instant>> =
    std::sync::Mutex::new(None);

/// Die laufende Zusammenfassung ist ein Protokoll (wird nicht gleich vorgelesen).
pub(super) static AI_MINUTES: AtomicBool = AtomicBool::new(false);
/// Eine Aufnahme wird gerade abgeschrieben; `TRANSCRIBE_CANCEL` bricht ab.
pub(super) static TRANSCRIBING: AtomicBool = AtomicBool::new(false);
pub(super) static TRANSCRIBE_CANCEL: AtomicBool = AtomicBool::new(false);
/// Ergebnis der Abschrift: Dateiname, Dauer in Sekunden und Abschnitte (Anfang, Text).
pub(super) static TRANSCRIPT: std::sync::Mutex<
    Option<Result<(String, f64, Vec<(f64, String)>), String>>,
> = std::sync::Mutex::new(None);
/// Die laufende Korrektur gilt einem Diktat in einem anderen Programm.
pub(super) static AI_FOR_PROGRAM: AtomicBool = AtomicBool::new(false);
/// Name in der Diktier-Pille, wenn ins eigene Fenster diktiert wird.
pub(super) const APP_NAME_TEXT: &str = "Hedgie";

/// Im laufenden Diktat wurde schon Text erkannt (sonst gibt es nichts zu korrigieren).
pub(super) static DICT_GOT_TEXT: AtomicBool = AtomicBool::new(false);
/// Es wird gerade eine Datei gelesen.
pub(super) static LOADING: AtomicBool = AtomicBool::new(false);

/// Solange ein Menü offen ist, wird kein zweites geöffnet.
pub(super) static MENU_OPEN: AtomicBool = AtomicBool::new(false);

/// Führt `f` mit dem App-Zustand aus. `None` vor der Initialisierung oder bei verschachteltem Aufruf.
pub(super) fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        guard.as_mut().map(f)
    })
}

impl App {
    pub(super) fn new(hwnd: HWND) -> windows::core::Result<App> {
        let cfg = Config::load();
        http::set_proxy(&cfg.proxy);
        let mut tts = Tts::new()?;
        tts.notify_window(hwnd, WM_TTS)?;
        if !cfg.voice.is_empty() {
            tts.set_voice(&cfg.voice);
        }
        tts.set_rate(cfg.rate);
        // Der Testlauf bleibt stumm.
        tts.set_volume(if TEST_MODE.load(Ordering::Relaxed) {
            0
        } else {
            cfg.volume
        });
        let mut app = App {
            hwnd,
            tts,
            cfg,
            state: State::Idle,
            retry: None,
            follow: None,
            dictation: None,
            dict_target: DictTarget::Window,
            dict_typed: String::new(),
            dict_correct_pending: false,
            dict_skip_correct: false,
            dict_session: String::new(),
            dict_read_pending: false,
            dict_reading_back: false,
            dict_waiting: Vec::new(),
            player_on: false,
            player_sentences: Vec::new(),
            temp_voice: None,
            doc: None,
            chapters: Vec::new(),
        };
        documents::SKIP_PAGE_EDGES.store(app.cfg.skip_page_edges, Ordering::Relaxed);
        app.add_icon();
        app.register_hotkeys();
        app.fill_window();
        if app.apply_installer_choice() && !app.provider().is_ready() {
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_OPEN_AI_SETUP, WPARAM(0), LPARAM(0));
            }
        }
        app.show_assistant();
        if !TEST_MODE.load(Ordering::Relaxed) {
            update::start(
                hwnd,
                WM_UPDATE,
                app.cfg.update_check,
                app.cfg.last_update_check,
            );
        }
        Ok(app)
    }

    pub(super) fn add_icon(&self) {
        tray::add(self.hwnd, tray::load_icon(), WM_TRAY, &self.tip());
    }

    pub(super) fn tip(&self) -> String {
        match self.state {
            State::Idle => t("app.vorleser_reads_selected_text")
                .replace("{}", &i18n::hotkey(&self.cfg.hotkey_read)),
            State::Speaking => t("app.vorleser_reading").to_string(),
            State::Paused => t("app.vorleser_paused").to_string(),
        }
    }

    pub(super) fn register_hotkeys(&self) {
        if TEST_MODE.load(Ordering::Relaxed) {
            return;
        }
        let hotkeys = [
            (HOTKEY_READ, &self.cfg.hotkey_read),
            (HOTKEY_PAUSE, &self.cfg.hotkey_pause),
            (HOTKEY_MENU, &self.cfg.hotkey_menu),
            (HOTKEY_OCR, &self.cfg.hotkey_ocr),
            (HOTKEY_DICTATE, &self.cfg.hotkey_dictate),
            (HOTKEY_FASTER, &self.cfg.hotkey_faster),
            (HOTKEY_SLOWER, &self.cfg.hotkey_slower),
            (HOTKEY_LOUDER, &self.cfg.hotkey_louder),
            (HOTKEY_QUIETER, &self.cfg.hotkey_quieter),
        ];
        let mut failed = Vec::new();
        for (id, text) in hotkeys {
            if text.trim().is_empty() {
                continue;
            }
            let ok = config::parse_hotkey(text).is_some_and(|(mods, vk)| unsafe {
                let mods = HOT_KEY_MODIFIERS(mods) | MOD_NOREPEAT;
                RegisterHotKey(Some(self.hwnd), id, mods, vk).is_ok()
            });
            if !ok {
                failed.push(text.as_str());
            }
        }
        let trigger = config::parse_mouse_trigger(&self.cfg.mouse_menu);
        mouse::set(self.hwnd, WM_MOUSE_MENU, trigger.unwrap_or(0));
        if trigger.is_none() && !self.cfg.mouse_menu.trim().is_empty() {
            failed.push(self.cfg.mouse_menu.as_str());
        }
        if !failed.is_empty() {
            let failed: Vec<String> = failed.iter().map(|text| i18n::hotkey(text)).collect();
            let text = format!("{} {}", t("app.unavailable_or_invalid"), failed.join(", "));
            tray::balloon(self.hwnd, t("app.shortcut"), &text);
        }
    }

    pub(super) fn settings(&self) -> settings::Values {
        settings_values(&self.cfg, self.provider(), autostart_enabled())
    }

    /// Übernimmt das Einstellungsfenster. `true`, wenn der Officeassistent gerade eingeschaltet
    /// wurde, aber noch keine KI eingerichtet ist (dann folgt der Einrichtungsassistent).
    pub(super) fn apply_settings(&mut self, values: settings::Values) -> bool {
        self.cfg.microphone = values.microphone;
        self.cfg.dict_clean_fillers = values.dict_clean_fillers;
        self.cfg.dict_auto_correct = values.dict_auto_correct;
        self.cfg.correction_mode = values.correction_mode;
        if values.autostart != autostart_enabled() {
            set_autostart(values.autostart);
        }
        self.apply_ai_settings(values.provider, values.correction_custom);
        let needs_ai_setup =
            values.assistant != self.cfg.assistant && self.set_assistant(values.assistant);
        self.cfg.hotkey_read = values.hotkey_read;
        self.cfg.hotkey_pause = values.hotkey_pause;
        self.cfg.hotkey_menu = values.hotkey_menu;
        self.cfg.hotkey_ocr = values.hotkey_ocr;
        self.cfg.hotkey_dictate = values.hotkey_dictate;
        self.cfg.hotkey_faster = values.hotkey_faster;
        self.cfg.hotkey_slower = values.hotkey_slower;
        self.cfg.hotkey_louder = values.hotkey_louder;
        self.cfg.hotkey_quieter = values.hotkey_quieter;
        self.cfg.mouse_menu = values.mouse_menu;
        self.cfg.volume = values.volume;
        self.cfg.clean_text = values.clean_text;
        self.cfg.update_check = values.update_check;
        self.cfg.remember_text = values.remember_text;
        if !values.remember_text {
            reading::clear();
        }
        self.cfg.close_to_pill = values.close_to_pill;
        self.cfg.skip_page_edges = values.skip_page_edges;
        self.cfg.page_edges_ai = values.page_edges_ai;
        self.cfg.auto_language = values.auto_language;
        if values.theme != self.cfg.theme {
            theme::set_choice(&values.theme);
            window::refresh_look();
            self.update_player();
        }
        self.cfg.theme = values.theme;
        documents::SKIP_PAGE_EDGES.store(values.skip_page_edges, Ordering::Relaxed);
        self.cfg.proxy = values.proxy;
        http::set_proxy(&self.cfg.proxy);
        if values.language != self.cfg.language {
            self.set_language(&values.language);
        }
        update::set_enabled(values.update_check);
        self.cfg.save();
        for id in [
            HOTKEY_READ,
            HOTKEY_PAUSE,
            HOTKEY_MENU,
            HOTKEY_OCR,
            HOTKEY_DICTATE,
            HOTKEY_FASTER,
            HOTKEY_SLOWER,
            HOTKEY_LOUDER,
            HOTKEY_QUIETER,
        ] {
            unsafe {
                let _ = UnregisterHotKey(Some(self.hwnd), id);
            }
        }
        self.register_hotkeys();
        self.tts.set_volume(self.cfg.volume);
        tray::set_tip(self.hwnd, &self.tip());
        self.update_pill();
        self.show_assistant();
        self.refresh_menu_bar();
        needs_ai_setup
    }

    /// Mini-Pille am Bildschirmrand: sichtbar, solange das Fenster zu ist und weder Diktat noch
    /// Mini-Player laufen (wenn so eingestellt).
    pub(super) fn update_pill(&self) {
        let show = self.cfg.close_to_pill
            && !window::is_open()
            && !dictbar::visible()
            && !player::visible();
        if !show {
            minipill::hide();
            return;
        }
        let key = |value: &str| {
            if value.trim().is_empty() {
                t("help.off").to_string()
            } else {
                i18n::hotkey(value)
            }
        };
        let hint = t("pill.hint")
            .replacen("{}", &key(&self.cfg.hotkey_dictate), 1)
            .replacen("{}", &key(&self.cfg.hotkey_read), 1);
        let position = self
            .cfg
            .pill_position
            .split_once(',')
            .and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?)));
        minipill::show(&hint, position, on_pill_action);
    }

    /// Der Installer kann den Officeassistenten vorab einschalten (einmalig). `true`, wenn er
    /// ihn gerade eingeschaltet hat.
    pub(super) fn apply_installer_choice(&mut self) -> bool {
        let mut value = [0u16; 8];
        let mut size = (value.len() * 2) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                INSTALLER_KEY,
                w!("Assistant"),
                RRF_RT_REG_SZ,
                None,
                Some(value.as_mut_ptr() as *mut _),
                Some(&mut size),
            )
        };
        if status == ERROR_SUCCESS && !config::is_read_only() {
            self.cfg.assistant = value[0] == b'1' as u16;
            self.cfg.save();
            unsafe {
                let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, INSTALLER_KEY, w!("Assistant"));
            }
            return self.cfg.assistant;
        }
        false
    }
}
