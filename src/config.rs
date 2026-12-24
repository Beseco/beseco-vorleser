//! Einstellungen in `%APPDATA%\Vorleser\settings.ini` (einfache `key=value`-Zeilen).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Im Testlauf werden Einstellungen gelesen, aber nie geschrieben.
static READ_ONLY: AtomicBool = AtomicBool::new(false);

pub fn set_read_only() {
    READ_ONLY.store(true, Relaxed);
}

pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
pub const MOD_WIN: u32 = 0x8;

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// SAPI-Token-ID der Stimme; leer = Standardstimme des Systems.
    pub voice: String,
    /// SAPI-Geschwindigkeit, -10 bis +10.
    pub rate: i32,
    pub hotkey_read: String,
    pub hotkey_pause: String,
    pub hotkey_menu: String,
    /// Bildschirmausschnitt erkennen und vorlesen.
    pub hotkey_ocr: String,
    /// Diktieren in das Programm im Vordergrund.
    pub hotkey_dictate: String,
    /// Während des Vorlesens: schneller / langsamer / lauter / leiser.
    pub hotkey_faster: String,
    pub hotkey_slower: String,
    pub hotkey_louder: String,
    pub hotkey_quieter: String,
    /// Mausauslöser für das Menü, z. B. "Strg+Rechtsklick"; leer = aus.
    pub mouse_menu: String,
    /// Lautstärke in Prozent.
    pub volume: u32,
    /// Zeilenumbrüche, Silbentrennung und Links vor dem Vorlesen bereinigen.
    pub clean_text: bool,
    /// Das Fenster bleibt über anderen Fenstern.
    pub always_on_top: bool,
    /// Einmal am Tag auf GitHub nach einer neueren Version suchen.
    pub update_check: bool,
    /// Zeitpunkt der letzten erfolgreichen Suche, Sekunden seit 1970.
    pub last_update_check: u64,
    /// Sprache der Oberfläche: "auto", "de" oder "en".
    pub language: String,
    /// Proxy: leer = wie Windows, sonst Adresse eines Proxy-Skripts (wpad.dat) oder `host:port`.
    pub proxy: String,
    /// Text und Leseposition beim Beenden merken, um später weiterzulesen.
    pub remember_text: bool,
    /// Gemerkte Leseposition im Text (UTF-16-Einheiten).
    pub resume_pos: u32,
    /// Die Anleitung wurde beim ersten Start schon gezeigt.
    pub guide_shown: bool,
    /// Beseco Officeassistent (KI-Funktionen) eingeschaltet.
    pub assistant: bool,
    /// KI-Anbieter: "none", "ollama" oder "openai".
    pub ai_kind: String,
    pub ai_url: String,
    /// Schlüssel, mit dem Windows-Konto verschlüsselt ("dpapi:…").
    pub ai_key: String,
    pub ai_model: String,
    /// Art der Zusammenfassung: "short", "bullets" oder "detailed".
    pub summary_mode: String,
    /// Korrekturstufe für Diktate: "spelling", "style", "rewrite" oder "custom".
    pub correction_mode: String,
    /// Eigene Vorgabe für die Korrektur, z. B. „als freundliche E-Mail“.
    pub correction_custom: String,
    /// Nach dem Diktat automatisch korrigieren (wenn eine KI eingerichtet ist).
    pub dict_auto_correct: bool,
    /// Beim Diktieren Füllwörter („äh“) und doppelt gesprochene Wörter weglassen.
    pub dict_clean_fillers: bool,
    /// Mikrofon fürs Diktieren (Name wie in Windows); leer = Windows-Standard.
    pub microphone: String,
    /// Beim Schließen des Fensters bleibt eine Mini-Pille am Bildschirmrand (sonst nur das
    /// Symbol im Infobereich).
    pub close_to_pill: bool,
    /// Kopf- und Fußzeilen in PDFs weglassen.
    pub skip_page_edges: bool,
    /// Zusätzlich die KI nach Kopf- und Fußzeilen fragen (Officeassistent).
    pub page_edges_ai: bool,
    /// Stimme passend zur Sprache des Textes wählen.
    pub auto_language: bool,
    /// Zuletzt gewählte Stimme je Sprache: „7=Stimmen-ID|9=Stimmen-ID“ (primäre Sprachkennung).
    pub language_voices: String,
    /// Selbst gewählte Stelle der Mini-Pille „x,y“ (Pixel); leer = unten mittig, mitwandernd.
    pub pill_position: String,
    /// Design: „auto“ (wie Windows), „light“ oder „dark“.
    pub theme: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            voice: String::new(),
            rate: 0,
            hotkey_read: "Strg+Alt+V".into(),
            hotkey_pause: "Strg+Alt+P".into(),
            hotkey_menu: "Strg+Alt+M".into(),
            hotkey_ocr: "Strg+Alt+O".into(),
            hotkey_dictate: "Strg+Alt+D".into(),
            hotkey_faster: "Strg+Alt+Hoch".into(),
            hotkey_slower: "Strg+Alt+Runter".into(),
            hotkey_louder: "Strg+Alt+Rechts".into(),
            hotkey_quieter: "Strg+Alt+Links".into(),
            mouse_menu: "Strg+Rechtsklick".into(),
            volume: 100,
            clean_text: true,
            always_on_top: false,
            update_check: true,
            last_update_check: 0,
            language: "auto".into(),
            proxy: String::new(),
            remember_text: true,
            resume_pos: 0,
            guide_shown: false,
            assistant: false,
            ai_kind: "none".into(),
            ai_url: String::new(),
            ai_key: String::new(),
            ai_model: String::new(),
            summary_mode: "short".into(),
            correction_mode: "spelling".into(),
            correction_custom: String::new(),
            dict_auto_correct: true,
            dict_clean_fillers: true,
            microphone: String::new(),
            close_to_pill: true,
            skip_page_edges: true,
            page_edges_ai: false,
            auto_language: true,
            language_voices: String::new(),
            pill_position: String::new(),
            theme: "auto".into(),
        }
    }
}

impl Config {
    pub fn parse(text: &str) -> Config {
        let mut cfg = Config::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "voice" => cfg.voice = value.to_string(),
                "rate" => cfg.rate = value.parse().unwrap_or(0).clamp(-10, 10),
                "hotkey_read" => cfg.hotkey_read = value.to_string(),
                "hotkey_pause" => cfg.hotkey_pause = value.to_string(),
                "hotkey_menu" => cfg.hotkey_menu = value.to_string(),
                "hotkey_ocr" => cfg.hotkey_ocr = value.to_string(),
                "hotkey_dictate" => cfg.hotkey_dictate = value.to_string(),
                "hotkey_faster" => cfg.hotkey_faster = value.to_string(),
                "hotkey_slower" => cfg.hotkey_slower = value.to_string(),
                "hotkey_louder" => cfg.hotkey_louder = value.to_string(),
                "hotkey_quieter" => cfg.hotkey_quieter = value.to_string(),
                "mouse_menu" => cfg.mouse_menu = value.to_string(),
                "volume" => cfg.volume = value.parse().unwrap_or(100).min(100),
                "clean_text" => cfg.clean_text = value != "0",
                "always_on_top" => cfg.always_on_top = value == "1",
                "update_check" => cfg.update_check = value != "0",
                "last_update_check" => cfg.last_update_check = value.parse().unwrap_or(0),
                "language" => cfg.language = value.to_string(),
                "proxy" => cfg.proxy = value.to_string(),
                "remember_text" => cfg.remember_text = value != "0",
                "resume_pos" => cfg.resume_pos = value.parse().unwrap_or(0),
                "guide_shown" => cfg.guide_shown = value == "1",
                "assistant" => cfg.assistant = value == "1",
                "ai_kind" => cfg.ai_kind = value.to_string(),
                "ai_url" => cfg.ai_url = value.to_string(),
                "ai_key" => cfg.ai_key = value.to_string(),
                "ai_model" => cfg.ai_model = value.to_string(),
                "summary_mode" => cfg.summary_mode = value.to_string(),
                "correction_mode" => cfg.correction_mode = value.to_string(),
                "correction_custom" => cfg.correction_custom = value.to_string(),
                "dict_auto_correct" => cfg.dict_auto_correct = value != "0",
                "dict_clean_fillers" => cfg.dict_clean_fillers = value != "0",
                "microphone" => cfg.microphone = value.to_string(),
                "close_to_pill" => cfg.close_to_pill = value != "0",
                "skip_page_edges" => cfg.skip_page_edges = value != "0",
                "page_edges_ai" => cfg.page_edges_ai = value != "0",
                "auto_language" => cfg.auto_language = value != "0",
                "language_voices" => cfg.language_voices = value.to_string(),
                "theme" => cfg.theme = value.to_string(),
                "pill_position" => cfg.pill_position = value.to_string(),
                _ => {}
            }
        }
        cfg
    }

    pub fn serialize(&self) -> String {
        format!(
            "# Vorleser-Einstellungen. Tastenkombinationen z. B. Strg+Alt+V, Ctrl+Shift+F9, Win+Alt+R; leer = aus.\r\n\
             # mouse_menu: Zusatztaste(n) + Rechtsklick, z. B. Strg+Rechtsklick oder Strg+Shift+Rechtsklick.\r\n\
             voice={}\r\nrate={}\r\nhotkey_read={}\r\nhotkey_pause={}\r\nhotkey_menu={}\r\nhotkey_ocr={}\r\nhotkey_dictate={}\r\nhotkey_faster={}\r\nhotkey_slower={}\r\nhotkey_louder={}\r\nhotkey_quieter={}\r\nmouse_menu={}\r\n\
             volume={}\r\nclean_text={}\r\nalways_on_top={}\r\n\
             update_check={}\r\nlast_update_check={}\r\nlanguage={}\r\nproxy={}\r\n\
             remember_text={}\r\nresume_pos={}\r\nguide_shown={}\r\n\
             assistant={}\r\nai_kind={}\r\nai_url={}\r\nai_key={}\r\nai_model={}\r\nsummary_mode={}\r\n\
             correction_mode={}\r\ncorrection_custom={}\r\ndict_auto_correct={}\r\ndict_clean_fillers={}\r\nmicrophone={}\r\nclose_to_pill={}\r\nskip_page_edges={}\r\npage_edges_ai={}\r\nauto_language={}\r\nlanguage_voices={}\r\npill_position={}\r\ntheme={}\r\n",
            self.voice,
            self.rate,
            self.hotkey_read,
            self.hotkey_pause,
            self.hotkey_menu,
            self.hotkey_ocr,
            self.hotkey_dictate,
            self.hotkey_faster,
            self.hotkey_slower,
            self.hotkey_louder,
            self.hotkey_quieter,
            self.mouse_menu,
            self.volume,
            self.clean_text as u8,
            self.always_on_top as u8,
            self.update_check as u8,
            self.last_update_check,
            self.language,
            self.proxy,
            self.remember_text as u8,
            self.resume_pos,
            self.guide_shown as u8,
            self.assistant as u8,
            self.ai_kind,
            self.ai_url,
            self.ai_key,
            self.ai_model,
            self.summary_mode,
            self.correction_mode,
            self.correction_custom,
            self.dict_auto_correct as u8,
            self.dict_clean_fillers as u8,
            self.microphone,
            self.close_to_pill as u8,
            self.skip_page_edges as u8,
            self.page_edges_ai as u8,
            self.auto_language as u8,
            self.language_voices,
            self.pill_position,
            self.theme
        )
    }

    pub fn load() -> Config {
        match path().and_then(|p| std::fs::read_to_string(p).ok()) {
            Some(text) => Config::parse(&text),
            None => Config::default(),
        }
    }

    pub fn save(&self) {
        if READ_ONLY.load(Relaxed) {
            return;
        }
        if let Some(p) = path() {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(p, self.serialize());
        }
    }
}

/// Datei, in der der Text des Fensters zum Weiterlesen gemerkt wird.
pub fn session_path() -> Option<PathBuf> {
    path().map(|p| p.with_file_name("letzter-text.txt"))
}

pub fn is_read_only() -> bool {
    READ_ONLY.load(Relaxed)
}

fn path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("Vorleser").join("settings.ini"))
}

/// Wandelt z. B. "Strg+Alt+V" in (Modifikatoren, virtueller Tastencode) um.
pub fn parse_hotkey(text: &str) -> Option<(u32, u32)> {
    let mut mods = 0;
    let mut key = None;
    for part in text.split('+') {
        let part = part.trim().to_ascii_uppercase();
        match parse_modifier(&part) {
            Some(m) => mods |= m,
            None if key.is_none() => key = Some(parse_key(&part)?),
            None => return None,
        }
    }
    match key {
        Some(vk) if mods != 0 => Some((mods, vk)),
        _ => None,
    }
}

/// Wandelt z. B. "Strg+Rechtsklick" in die Zusatztasten um, die beim Rechtsklick gedrückt sein müssen.
/// Ohne Zusatztaste gäbe es kein normales Kontextmenü mehr, deshalb ist das ungültig.
pub fn parse_mouse_trigger(text: &str) -> Option<u32> {
    let mut mods = 0;
    let mut click = false;
    for part in text.split('+') {
        let part = part.trim().to_ascii_uppercase();
        match parse_modifier(&part) {
            Some(m) => mods |= m,
            None if !click && matches!(part.as_str(), "RECHTSKLICK" | "RIGHTCLICK") => click = true,
            None => return None,
        }
    }
    (click && mods != 0).then_some(mods)
}

fn parse_modifier(name: &str) -> Option<u32> {
    match name {
        "STRG" | "CTRL" | "CONTROL" => Some(MOD_CONTROL),
        "ALT" => Some(MOD_ALT),
        "SHIFT" | "UMSCHALT" => Some(MOD_SHIFT),
        "WIN" => Some(MOD_WIN),
        _ => None,
    }
}

/// Gegenstück zu [`parse_hotkey`]; `None`, wenn die Taste nicht unterstützt wird.
pub fn format_hotkey(mods: u32, vk: u32) -> Option<String> {
    let key = match vk {
        0x30..=0x39 | 0x41..=0x5A => (vk as u8 as char).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
        0x20 => "Leertaste".to_string(),
        0x13 => "Pause".to_string(),
        0x26 => "Hoch".to_string(),
        0x28 => "Runter".to_string(),
        0x25 => "Links".to_string(),
        0x27 => "Rechts".to_string(),
        _ => return None,
    };
    let names = [
        (MOD_CONTROL, "Strg"),
        (MOD_ALT, "Alt"),
        (MOD_SHIFT, "Shift"),
        (MOD_WIN, "Win"),
    ];
    let mut parts: Vec<&str> = names
        .iter()
        .filter(|(m, _)| mods & m != 0)
        .map(|(_, n)| *n)
        .collect();
    if parts.is_empty() {
        return None;
    }
    parts.push(&key);
    Some(parts.join("+"))
}

fn parse_key(name: &str) -> Option<u32> {
    let bytes = name.as_bytes();
    if bytes.len() == 1 && (bytes[0].is_ascii_uppercase() || bytes[0].is_ascii_digit()) {
        return Some(bytes[0] as u32);
    }
    if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
        if (1..=24).contains(&n) {
            return Some(0x70 + n - 1);
        }
    }
    match name {
        "SPACE" | "LEERTASTE" => Some(0x20),
        "PAUSE" => Some(0x13),
        "HOCH" | "UP" => Some(0x26),
        "RUNTER" | "DOWN" => Some(0x28),
        "LINKS" | "LEFT" => Some(0x25),
        "RECHTS" | "RIGHT" => Some(0x27),
        _ => None,
    }
}

/// Tempo um `delta` Stufen ändern (SAPI-Stufen, begrenzt auf -10 bis 10).
pub fn step_rate(rate: i32, delta: i32) -> i32 {
    rate.saturating_add(delta).clamp(-10, 10)
}

/// Lautstärke um `delta` Prozentpunkte ändern (begrenzt auf 0 bis 100).
pub fn step_volume(volume: u32, delta: i32) -> u32 {
    (volume as i32).saturating_add(delta).clamp(0, 100) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkeys() {
        assert_eq!(
            parse_hotkey("Strg+Alt+V"),
            Some((MOD_CONTROL | MOD_ALT, 0x56))
        );
        assert_eq!(
            parse_hotkey("ctrl + shift + f9"),
            Some((MOD_CONTROL | MOD_SHIFT, 0x78))
        );
        assert_eq!(
            parse_hotkey("Win+Alt+Leertaste"),
            Some((MOD_WIN | MOD_ALT, 0x20))
        );
        assert_eq!(parse_hotkey("V"), None);
        assert_eq!(parse_hotkey("Strg+Alt"), None);
        assert_eq!(parse_hotkey("Strg+A+B"), None);
        assert_eq!(parse_hotkey(""), None);
    }

    #[test]
    fn hotkey_formatting_roundtrips() {
        for text in ["Strg+Alt+V", "Strg+Shift+F9", "Alt+Win+Leertaste", "Strg+7"] {
            let (mods, vk) = parse_hotkey(text).unwrap();
            let formatted = format_hotkey(mods, vk).unwrap();
            assert_eq!(parse_hotkey(&formatted), Some((mods, vk)));
        }
        assert_eq!(
            format_hotkey(MOD_CONTROL | MOD_ALT, 0x56).as_deref(),
            Some("Strg+Alt+V")
        );
        assert_eq!(format_hotkey(MOD_CONTROL, 0x0D), None);
        assert_eq!(format_hotkey(0, 0x41), None);
    }

    #[test]
    fn mouse_triggers() {
        assert_eq!(parse_mouse_trigger("Strg+Rechtsklick"), Some(MOD_CONTROL));
        assert_eq!(
            parse_mouse_trigger("ctrl + shift + rightclick"),
            Some(MOD_CONTROL | MOD_SHIFT)
        );
        assert_eq!(parse_mouse_trigger("Rechtsklick"), None);
        assert_eq!(parse_mouse_trigger("Strg"), None);
        assert_eq!(parse_mouse_trigger("Strg+V"), None);
        assert_eq!(parse_mouse_trigger(""), None);
    }

    #[test]
    fn roundtrip() {
        let cfg = Config {
            voice: r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Speech\Voices\Tokens\TTS_MS_DE-DE_HEDDA_11.0".into(),
            rate: 3,
            hotkey_read: "Strg+Alt+R".into(),
            hotkey_pause: String::new(),
            hotkey_menu: "Win+Alt+M".into(),
            hotkey_ocr: String::new(),
            hotkey_dictate: "Strg+Shift+D".into(),
            hotkey_faster: "Strg+Alt+F9".into(),
            hotkey_slower: String::new(),
            hotkey_louder: "Win+Alt+Rechts".into(),
            hotkey_quieter: "Strg+Alt+Links".into(),
            mouse_menu: "Strg+Shift+Rechtsklick".into(),
            volume: 70,
            clean_text: false,
            always_on_top: true,
            update_check: false,
            last_update_check: 1_760_000_000,
            language: "en".into(),
            proxy: "http://wpad.firma.local/wpad.dat".into(),
            remember_text: false,
            resume_pos: 42,
            guide_shown: true,
            assistant: true,
            ai_kind: "ollama".into(),
            ai_url: "http://ki-server:11434".into(),
            ai_key: "dpapi:00ff".into(),
            ai_model: "llama3.1:8b".into(),
            summary_mode: "bullets".into(),
            correction_mode: "custom".into(),
            correction_custom: "als freundliche E-Mail".into(),
            dict_auto_correct: false,
            dict_clean_fillers: false,
            microphone: "Mikrofon (USB Audio)".into(),
            close_to_pill: false,
            skip_page_edges: false,
            page_edges_ai: true,
            auto_language: false,
            language_voices: "9=piper:en_US-lessac-high".into(),
            pill_position: "1600,900".into(),
            theme: "dark".into(),
        };
        assert_eq!(Config::parse(&cfg.serialize()), cfg);
    }

    #[test]
    fn arrow_keys_and_steps() {
        assert_eq!(
            parse_hotkey("Strg+Alt+Hoch"),
            Some((MOD_CONTROL | MOD_ALT, 0x26))
        );
        assert_eq!(
            parse_hotkey("ctrl+alt+left"),
            Some((MOD_CONTROL | MOD_ALT, 0x25))
        );
        for text in [
            "Strg+Alt+Hoch",
            "Strg+Alt+Runter",
            "Strg+Alt+Links",
            "Strg+Alt+Rechts",
        ] {
            let (mods, vk) = parse_hotkey(text).unwrap();
            assert_eq!(format_hotkey(mods, vk).as_deref(), Some(text));
        }
        assert_eq!(step_rate(0, 1), 1);
        assert_eq!(step_rate(10, 1), 10);
        assert_eq!(step_rate(-10, -1), -10);
        assert_eq!(step_volume(100, 10), 100);
        assert_eq!(step_volume(95, 10), 100);
        assert_eq!(step_volume(5, -10), 0);
        assert_eq!(step_volume(50, -10), 40);
    }

    #[test]
    fn old_config_gets_default_speed_keys() {
        let cfg = Config::parse("rate=2\nhotkey_read=Strg+Alt+R\n");
        assert_eq!(cfg.hotkey_faster, "Strg+Alt+Hoch");
        assert_eq!(cfg.hotkey_slower, "Strg+Alt+Runter");
        assert_eq!(cfg.hotkey_louder, "Strg+Alt+Rechts");
        assert_eq!(cfg.hotkey_quieter, "Strg+Alt+Links");
    }

    #[test]
    fn tolerant_parsing() {
        let cfg = Config::parse("rate = 99\nunbekannt=1\nkaputt\n; Kommentar\n");
        assert_eq!(cfg.rate, 10);
        assert_eq!(cfg.hotkey_read, "Strg+Alt+V");
    }
}
