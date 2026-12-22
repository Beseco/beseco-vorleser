//! Diktieren mit lokaler Spracherkennung (whisper.cpp, MIT-Lizenz). Programm und Modell werden
//! auf Wunsch geladen, per SHA-256 geprüft und unter `%LOCALAPPDATA%\Vorleser\whisper` abgelegt;
//! erkannt wird danach ohne Internet.
//!
//! Ablauf: Das Mikrofon nimmt mit 16 kHz auf, eine einfache Sprechpausen-Erkennung schneidet die
//! Aufnahme in Abschnitte, und jeder Abschnitt geht an einen lokal laufenden `whisper-server`,
//! der das Modell im Speicher behält. So erscheint der Text kurz nach jeder Sprechpause.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::Win32::Media::Audio::{
    waveInAddBuffer, waveInClose, waveInGetDevCapsW, waveInGetNumDevs, waveInOpen,
    waveInPrepareHeader, waveInReset, waveInStart, waveInStop, waveInUnprepareHeader,
    CALLBACK_NULL, HWAVEIN, WAVEFORMATEX, WAVEHDR, WAVEINCAPSW, WAVE_FORMAT_PCM, WAVE_MAPPER,
    WHDR_DONE,
};

use crate::http;
use crate::i18n::t;
use crate::json;
use crate::piper::{unpack, verify};

/// whisper.cpp für Windows (CPU), Build b5454.
const ENGINE_URL: &str =
    "https://github.com/ggml-org/whisper.cpp/releases/download/b5454/whisper-bin-x64.zip";
const ENGINE_SHA256: &str = "6ba69e3482d7826214f90a6a9c84ca07782aec1e1d0c6a7c30c994fd5d816ccb";
pub const ENGINE_SIZE: u64 = 8_928_640;
/// Modelle auf Hugging Face, auf einen festen Stand gepinnt.
const MODELS_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const RATE: u32 = 16_000;

pub struct Model {
    pub key: &'static str,
    file: &'static str,
    sha256: &'static str,
    pub size: u64,
}

/// Vom schnellsten zum genauesten.
pub const MODELS: [Model; 3] = [
    Model {
        key: "base",
        file: "ggml-base.bin",
        sha256: "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
        size: 147_951_465,
    },
    Model {
        key: "small",
        file: "ggml-small.bin",
        sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
        size: 487_601_967,
    },
    Model {
        key: "turbo",
        file: "ggml-large-v3-turbo-q5_0.bin",
        sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
        size: 574_041_195,
    },
];

fn base_dir() -> PathBuf {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    local.join("Vorleser").join("whisper")
}

fn engine_dir() -> PathBuf {
    base_dir().join("engine")
}

fn server_exe() -> PathBuf {
    engine_dir().join("Release").join("whisper-server.exe")
}

fn model_path(model: &Model) -> PathBuf {
    base_dir().join("models").join(model.file)
}

pub fn engine_installed() -> bool {
    server_exe().is_file()
}

pub fn is_installed(model: &Model) -> bool {
    engine_installed() && model_path(model).is_file()
}

/// Das genaueste installierte Modell.
pub fn best_installed() -> Option<&'static Model> {
    MODELS.iter().rev().find(|m| is_installed(m))
}

/// Lädt whisper.cpp (falls nötig) und das Modell. `progress`: Programm (false) oder Modell
/// (true), geladene und erwartete Bytes; `false` bricht ab.
pub fn install(
    model: &Model,
    mut progress: impl FnMut(bool, u64, u64) -> bool,
) -> Result<(), String> {
    let models = base_dir().join("models");
    std::fs::create_dir_all(&models).map_err(|e| e.to_string())?;
    if !engine_installed() {
        let zip = base_dir().join("whisper.zip.part");
        http::download(ENGINE_URL, &zip, |done, total| progress(false, done, total))?;
        verify(&zip, ENGINE_SHA256)?;
        let target = engine_dir();
        let _ = std::fs::remove_dir_all(&target);
        std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
        let unpacked = unpack(&zip, &target);
        let _ = std::fs::remove_file(&zip);
        if !unpacked || !engine_installed() {
            let _ = std::fs::remove_dir_all(&target);
            return Err(t("err.unpack").to_string());
        }
    }
    let part = models.join(format!("{}.part", model.file));
    http::download(
        &format!("{MODELS_URL}{}", model.file),
        &part,
        |done, total| progress(true, done, total),
    )?;
    verify(&part, model.sha256)?;
    std::fs::rename(&part, model_path(model)).map_err(|e| e.to_string())
}

pub fn remove(model: &Model) {
    let _ = std::fs::remove_file(model_path(model));
    if best_installed().is_none() {
        let _ = std::fs::remove_dir_all(engine_dir());
    }
}

/// Ein laufender `whisper-server` mit geladenem Modell.
pub struct Server {
    child: Child,
    port: u16,
}

impl Server {
    /// Startet den Server und wartet, bis das Modell geladen ist (einige Sekunden).
    pub fn start(model: &Model, language: &str) -> Result<Server, String> {
        // Einen freien Port suchen.
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .and_then(|l| l.local_addr())
            .map(|a| a.port())
            .map_err(|e| e.to_string())?;
        let threads = std::thread::available_parallelism()
            .map_or(4, |n| n.get())
            .clamp(2, 8);
        let child = Command::new(server_exe())
            .arg("-m")
            .arg(model_path(model))
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                &port.to_string(),
                "-l",
                language,
                "-t",
                &threads.to_string(),
                "-nt",
            ])
            .current_dir(server_exe().parent().unwrap_or(&engine_dir()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("{} ({e})", t("err.dictation_start")))?;
        let mut server = Server { child, port };
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if TcpStream::connect_timeout(&address, Duration::from_millis(300)).is_ok() {
                return Ok(server);
            }
            if server.child.try_wait().ok().flatten().is_some() || Instant::now() > deadline {
                return Err(t("err.dictation_start").to_string());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// Erkennt den Text in 16-kHz-Audio. Läuft über eine direkte Verbindung zu 127.0.0.1,
    /// damit kein Proxy dazwischenkommt.
    pub fn transcribe(&self, samples: &[i16]) -> Result<String, String> {
        let entries = crate::lexicon::entries();
        if !entries.is_empty() && samples.iter().all(|&sample| sample == 0) {
            return Ok(String::new());
        }
        let boundary = "----VorleserDiktat7d3a";
        let body = inference_body(samples, boundary, &spelling_prompt(&entries));
        let mut stream =
            TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)).map_err(|e| e.to_string())?;
        stream
            .set_read_timeout(Some(Duration::from_secs(300)))
            .map_err(|e| e.to_string())?;
        let head = format!(
            "POST /inference HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.port,
            body.len()
        );
        stream
            .write_all(head.as_bytes())
            .and_then(|()| stream.write_all(&body))
            .map_err(|e| e.to_string())?;
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).map_err(|e| e.to_string())?;
        let answer = String::from_utf8_lossy(&answer);
        let json_text = answer.split_once("\r\n\r\n").map_or("", |(_, b)| b);
        // Bei „chunked“ stehen Längenangaben vor dem JSON; das JSON selbst beginnt mit „{“.
        let json_text = &json_text[json_text.find('{').unwrap_or(0)
            ..json_text.rfind('}').map_or(json_text.len(), |i| i + 1)];
        let text = json::parse(json_text)
            .and_then(|v| {
                v.get("text")
                    .and_then(json::Value::as_str)
                    .map(str::to_string)
            })
            .ok_or_else(|| t("err.dictation_answer").to_string())?;
        Ok(replace_variants(&clean_transcript(&text), &entries))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Fügt die Zeilen zusammen und verwirft typische Einbildungen des Modells bei Stille.
pub fn clean_transcript(text: &str) -> String {
    // Typische Sätze, die die Erkennung bei Stille oder Rauschen erfindet. Nur wenn der ganze
    // Text damit beginnt; echte Sätze, die diese Wörter enthalten, bleiben stehen.
    const HALLUCINATIONS: [&str; 11] = [
        "untertitel im auftrag",
        "untertitel der amara",
        "untertitel von",
        "untertitelung",
        "vielen dank fürs zuschauen",
        "danke fürs zuschauen",
        "thanks for watching",
        "[musik]",
        "(musik)",
        "*musik*",
        "[blank_audio]",
    ];
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = joined.to_lowercase();
    let bare = lower.trim_start_matches(|c: char| !c.is_alphanumeric() && !"[(*".contains(c));
    let invented = HALLUCINATIONS.iter().any(|h| bare.starts_with(h))
        || ["[blank_audio]", "[musik]", "(musik)"]
            .iter()
            .any(|h| lower.contains(h))
        // „Copyright WDR 2021“, „© 2020 …“
        || ((bare.starts_with("copyright") || lower.starts_with('©'))
            && lower.chars().any(|c| c.is_ascii_digit()));
    if invented && joined.chars().count() < 80 {
        return String::new();
    }
    joined
}

/// Lässt Füllwörter („äh“, „ähm“, „hm“ …) und versehentlich doppelt gesprochene Wörter weg
/// („ich ich habe“, „ich habe ich habe“). Wörter, die im Deutschen zu Recht doppelt stehen
/// („die die Tür öffnete“), bleiben einmal doppelt; erst ab dem dritten Mal wird gekürzt.
pub fn remove_fillers(text: &str) -> String {
    const FILLERS: [&str; 17] = [
        "äh", "ähm", "äähm", "ääh", "öh", "öhm", "ööhm", "hm", "hmm", "hmmm", "mhm", "ehm", "uh",
        "uhm", "uhh", "erm", "umm",
    ];
    /// Artikel und Pronomen, die zu Recht zweimal hintereinander stehen können.
    const DOUBLE_OK: [&str; 10] = [
        "die", "der", "das", "den", "dem", "des", "sie", "had", "that", "is",
    ];

    fn bare(word: &str) -> String {
        word.trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase()
    }
    fn ends_clause(word: &str) -> bool {
        word.ends_with([',', '.', '!', '?', ';', ':', '…'])
    }
    fn sentence_end(word: &str) -> Option<char> {
        word.chars()
            .last()
            .filter(|c| matches!(c, '.' | '!' | '?' | '…'))
    }

    let mut out: Vec<String> = Vec::new();
    // Stand der Satzanfang groß da, und das Füllwort fiel weg, wird das nächste Wort groß.
    let mut capitalize_next = false;
    for word in text.split_whitespace() {
        let key = bare(word);
        if FILLERS.contains(&key.as_str()) {
            if word.chars().next().is_some_and(char::is_uppercase) {
                capitalize_next = true;
            }
            // „…, äh.“: das Satzende dem vorigen Wort geben.
            if let (Some(end), Some(last)) = (sentence_end(word), out.last_mut()) {
                let trimmed = last.trim_end_matches([',', ';', ':']).to_string();
                *last = format!("{trimmed}{end}");
                capitalize_next = false;
            }
            continue;
        }
        let mut word = word.to_string();
        if std::mem::take(&mut capitalize_next) {
            let mut chars = word.chars();
            if let Some(first) = chars.next() {
                word = first.to_uppercase().chain(chars).collect();
            }
        }
        // Gleiches Wort direkt davor (ohne Satzzeichen dazwischen): das spätere behalten, weil es
        // ein folgendes Satzzeichen trägt.
        if let Some(last) = out.last() {
            // Zahlen („1 1“) bleiben, wie sie sind.
            if !ends_clause(last) && bare(last) == key && key.chars().any(char::is_alphabetic) {
                let doubled = out.len() >= 2
                    && bare(&out[out.len() - 2]) == key
                    && !ends_clause(&out[out.len() - 2]);
                if !DOUBLE_OK.contains(&key.as_str()) || doubled {
                    let keep_upper = last.chars().next().is_some_and(char::is_uppercase);
                    out.pop();
                    // Dreimal „der“: das ist Stottern, nicht „der, der der …“.
                    if doubled {
                        out.pop();
                    }
                    if keep_upper && !word.chars().next().is_some_and(char::is_uppercase) {
                        let mut chars = word.chars();
                        if let Some(first) = chars.next() {
                            word = first.to_uppercase().chain(chars).collect();
                        }
                    }
                }
            }
        }
        out.push(word);
        // Wiederholte Wortpaare: „ich habe ich habe“ → „ich habe“.
        let n = out.len();
        if n >= 4
            && !ends_clause(&out[n - 3])
            && bare(&out[n - 4]) == bare(&out[n - 2])
            && bare(&out[n - 3]) == bare(&out[n - 1])
        {
            // Großschreibung vom ersten Paar, Satzzeichen vom zweiten: A B A' B' → A B'.
            let tail = out.pop().unwrap();
            out.truncate(n - 3);
            out.push(tail);
        }
    }
    out.join(" ")
}

fn wav_bytes(samples: &[i16]) -> Vec<u8> {
    let data = samples.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend(b"RIFF");
    out.extend((36 + data).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(data.to_le_bytes());
    for s in samples {
        out.extend(s.to_le_bytes());
    }
    out
}

/// Schreibt eine ganze Aufnahme ab (16 kHz Mono). `progress` erhält erkannte und gesamte
/// Sekunden und bricht mit `false` ab. Liefert je Abschnitt Anfang (Sekunden) und Text.
pub fn transcribe_recording(
    samples: &[i16],
    model: &Model,
    language: &str,
    mut progress: impl FnMut(f64, f64) -> bool,
) -> Result<Vec<(f64, String)>, String> {
    let server = Server::start(model, language)?;
    let total = samples.len() as f64 / RATE as f64;
    let mut lines = Vec::new();
    for (start, end) in crate::audio::sections(samples) {
        if !progress(start as f64 / RATE as f64, total) {
            return Err(t("err.cancelled").to_string());
        }
        let text = server.transcribe(&samples[start..end])?;
        if !text.is_empty() {
            lines.push((start as f64 / RATE as f64, text));
        }
    }
    progress(total, total);
    Ok(lines)
}

/// Teilt laufendes Audio an Sprechpausen in Abschnitte.
///
/// Damit keine Wörter verloren gehen: Vor dem ersten lauten Rahmen kommt ein halbe Sekunde
/// Vorlauf mit (leise Anlaute), auch kurze Ein-Wort-Abschnitte zählen, und überlange Abschnitte
/// werden ohne Lücke geteilt (der Rest beginnt den nächsten Abschnitt).
#[derive(Default)]
pub struct Splitter {
    frame: Vec<i16>,
    segment: Vec<i16>,
    /// Pegel und „laut“ je Rahmen des laufenden Abschnitts (für den Schnitt an der leisesten Stelle).
    levels: Vec<(f64, bool)>,
    preroll: VecDeque<Vec<i16>>,
    /// Pegel der letzten Rahmen; ihr Minimum ist das Grundrauschen.
    recent: VecDeque<f64>,
    speaking: bool,
    silent_frames: usize,
    speech_frames: usize,
}

/// 20 ms je Rahmen.
const FRAME: usize = (RATE / 50) as usize;
/// So viel Stille beendet einen Abschnitt.
const PAUSE_FRAMES: usize = 40; // 0,8 s
/// Ab dieser Länge endet ein Abschnitt schon an einer kurzen Atempause …
const MAX_FRAMES: usize = 50 * 20; // 20 s
const BREATH_FRAMES: usize = 10; // 0,2 s
/// … und spätestens hier wird an der leisesten Stelle der letzten Sekunde geteilt, damit kein
/// Abschnitt über das 30-s-Fenster der Erkennung hinausgeht.
const HARD_MAX_FRAMES: usize = 50 * 27;
const PREROLL_FRAMES: usize = 25; // 0,5 s vor dem ersten lauten Rahmen
/// Mindestens so viele laute Rahmen braucht ein Abschnitt (ein kurzes „Ja.“ hat etwa 10).
const MIN_SPEECH_FRAMES: usize = 7;
/// Über so viele Rahmen wird das Grundrauschen bestimmt.
const NOISE_FRAMES: usize = 75; // 1,5 s
/// Untergrenze der Sprechschwelle (Effektivwert); darunter ist es Rauschen.
const MIN_THRESHOLD: f64 = 250.0;

impl Splitter {
    /// Nimmt Audio auf; gibt fertige Abschnitte zurück.
    pub fn push(&mut self, samples: &[i16]) -> Vec<Vec<i16>> {
        let mut done = Vec::new();
        for &sample in samples {
            self.frame.push(sample);
            if self.frame.len() == FRAME {
                let frame = std::mem::take(&mut self.frame);
                if let Some(segment) = self.frame_done(frame) {
                    done.push(segment);
                }
            }
        }
        done
    }

    fn frame_done(&mut self, frame: Vec<i16>) -> Option<Vec<i16>> {
        let rms = (frame.iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>()
            / frame.len() as f64)
            .sqrt();
        // Grundrauschen = leisester Rahmen der letzten 1,5 s. Es folgt jeder Pause sofort nach
        // unten, steigt aber nur, wenn es 1,5 s lang nirgends leiser war (Lüfter). Sprache hat
        // zwischen den Wörtern immer leisere Stellen und zieht die Schwelle so nicht hoch.
        // Am Anfang gilt die Untergrenze, damit auch eine leise Stimme gleich erkannt wird.
        let noise = self.recent.iter().copied().fold(f64::MAX, f64::min);
        let threshold = if self.recent.is_empty() {
            MIN_THRESHOLD
        } else {
            (noise * 3.0).max(MIN_THRESHOLD)
        };
        let loud = rms > threshold;
        self.recent.push_back(rms);
        if self.recent.len() > NOISE_FRAMES {
            self.recent.pop_front();
        }
        if !self.speaking {
            self.preroll.push_back(frame);
            if self.preroll.len() > PREROLL_FRAMES {
                self.preroll.pop_front();
            }
            if loud {
                self.speaking = true;
                self.levels = vec![(0.0, false); self.preroll.len()];
                if let Some(last) = self.levels.last_mut() {
                    *last = (rms, true);
                }
                self.segment = self.preroll.drain(..).flatten().collect();
                self.silent_frames = 0;
                self.speech_frames = 1;
            }
            return None;
        }
        self.segment.extend(&frame);
        self.levels.push((rms, loud));
        if loud {
            self.silent_frames = 0;
            self.speech_frames += 1;
        } else {
            self.silent_frames += 1;
        }
        let frames = self.levels.len();
        if self.silent_frames >= PAUSE_FRAMES
            || (frames >= MAX_FRAMES && self.silent_frames >= BREATH_FRAMES)
        {
            return self.finish();
        }
        if frames >= HARD_MAX_FRAMES {
            return self.split_at_quietest();
        }
        None
    }

    /// Teilt einen überlangen Abschnitt an der leisesten Stelle der letzten Sekunde. Was danach
    /// kommt, beginnt sofort den nächsten Abschnitt, damit kein Sample verloren geht.
    fn split_at_quietest(&mut self) -> Option<Vec<i16>> {
        let frames = self.levels.len();
        let cut = (frames - 50..frames)
            .min_by(|&a, &b| self.levels[a].0.total_cmp(&self.levels[b].0))
            .unwrap_or(frames - 1)
            + 1;
        let rest_levels = self.levels.split_off(cut);
        let rest = self.segment.split_off(cut * FRAME);
        let speech = self.levels.iter().filter(|(_, loud)| *loud).count();
        let segment = std::mem::replace(&mut self.segment, rest);
        self.speech_frames = rest_levels.iter().filter(|(_, loud)| *loud).count();
        self.silent_frames = rest_levels.iter().rev().take_while(|(_, l)| !l).count();
        self.levels = rest_levels;
        (speech >= MIN_SPEECH_FRAMES).then_some(segment)
    }

    /// Schließt den laufenden Abschnitt ab (auch beim Beenden des Diktats).
    pub fn finish(&mut self) -> Option<Vec<i16>> {
        self.speaking = false;
        let segment = std::mem::take(&mut self.segment);
        let speech = std::mem::take(&mut self.speech_frames);
        self.levels.clear();
        self.silent_frames = 0;
        (speech >= MIN_SPEECH_FRAMES).then_some(segment)
    }
}

/// Eine laufende Mikrofonaufnahme. Fertige Abschnitte gehen an den Kanal aus [`Recorder::start`].
/// Ein leerer Abschnitt meldet, dass das Mikrofon nach drei Sekunden noch völlig stumm ist
/// (stummgeschaltet oder falsches Gerät).
pub struct Recorder {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    level: Arc<AtomicU32>,
}

/// Namen der Aufnahmegeräte (Mikrofone), wie Windows sie nennt. Der Index ist die Geräte-ID.
pub fn microphones() -> Vec<String> {
    let count = unsafe { waveInGetNumDevs() };
    (0..count)
        .filter_map(|id| unsafe {
            let mut caps = WAVEINCAPSW::default();
            (waveInGetDevCapsW(
                id as usize,
                &mut caps,
                std::mem::size_of::<WAVEINCAPSW>() as u32,
            ) == 0)
                .then(|| {
                    let name = caps.szPname;
                    let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
                    String::from_utf16_lossy(&name[..len])
                })
        })
        .collect()
}

/// Geräte-ID des Mikrofons `name`; unbekannt oder leer: das Standardgerät von Windows.
fn device_id(name: &str) -> u32 {
    if name.is_empty() {
        return WAVE_MAPPER;
    }
    microphones()
        .iter()
        .position(|m| m == name)
        .map_or(WAVE_MAPPER, |i| i as u32)
}

impl Recorder {
    /// Startet die Aufnahme mit dem Mikrofon `microphone` (leer: Windows-Standard).
    pub fn start(segments: mpsc::Sender<Vec<i16>>, microphone: &str) -> Result<Recorder, String> {
        if unsafe { waveInGetNumDevs() } == 0 {
            return Err(t("err.no_microphone").to_string());
        }
        let stop = Arc::new(AtomicBool::new(false));
        let level = Arc::new(AtomicU32::new(0));
        let (ready_tx, ready_rx) = mpsc::channel();
        let (flag, meter) = (stop.clone(), level.clone());
        let device = device_id(microphone);
        // Im Testmodus kann eine WAV-Datei das Mikrofon ersetzen.
        let replay = std::env::var_os("VORLESER_TEST").and(std::env::var_os("VORLESER_DICT_WAV"));
        let thread = match replay {
            Some(path) => {
                std::thread::spawn(move || replay_wav(path.into(), flag, segments, ready_tx, meter))
            }
            None => std::thread::spawn(move || record(flag, segments, ready_tx, device, meter)),
        };
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Recorder {
                stop,
                thread: Some(thread),
                level,
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(t("err.no_microphone").to_string()),
        }
    }

    /// Lautstärke der letzten 100 ms (Effektivwert, 0 bis 32767), für die Pegelanzeige.
    pub fn level_meter(&self) -> Arc<AtomicU32> {
        self.level.clone()
    }
}

fn rms(samples: &[i16]) -> u32 {
    if samples.is_empty() {
        return 0;
    }
    ((samples
        .iter()
        .map(|&s| (s as f64) * (s as f64))
        .sum::<f64>()
        / samples.len() as f64)
        .sqrt()) as u32
}

impl Drop for Recorder {
    /// Hält die Aufnahme an; der letzte Abschnitt wird noch weitergegeben.
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Spielt eine 16-kHz-Mono-WAV in Echtzeit ein, als käme sie vom Mikrofon (nur für Tests).
fn replay_wav(
    path: PathBuf,
    stop: Arc<AtomicBool>,
    segments: mpsc::Sender<Vec<i16>>,
    ready: mpsc::Sender<Result<(), String>>,
    level: Arc<AtomicU32>,
) {
    let Ok(wav) = std::fs::read(path) else {
        let _ = ready.send(Err(t("err.no_microphone").to_string()));
        return;
    };
    let _ = ready.send(Ok(()));
    let samples = read_wav(&wav);
    let chunk = (RATE / 10) as usize;
    let silence = vec![0i16; chunk];
    let mut splitter = Splitter::default();
    let mut chunks = samples.chunks(chunk);
    while !stop.load(Relaxed) {
        let chunk = chunks.next().unwrap_or(&silence);
        level.store(rms(chunk), Relaxed);
        for segment in splitter.push(chunk) {
            let _ = segments.send(segment);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if let Some(segment) = splitter.finish() {
        let _ = segments.send(segment);
    }
}

fn read_wav(wav: &[u8]) -> Vec<i16> {
    wav.get(44..)
        .unwrap_or_default()
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect()
}

fn record(
    stop: Arc<AtomicBool>,
    segments: mpsc::Sender<Vec<i16>>,
    ready: mpsc::Sender<Result<(), String>>,
    id: u32,
    level: Arc<AtomicU32>,
) {
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 1,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    let mut device = HWAVEIN::default();
    if unsafe { waveInOpen(Some(&mut device), id, &format, None, None, CALLBACK_NULL) } != 0 {
        let _ = ready.send(Err(t("err.no_microphone").to_string()));
        return;
    }
    // Acht Puffer zu je 100 ms.
    let size = (RATE / 10) as usize;
    let header_size = std::mem::size_of::<WAVEHDR>() as u32;
    let mut buffers: Vec<(Box<WAVEHDR>, Vec<i16>)> = (0..8)
        .map(|_| (Box::new(WAVEHDR::default()), vec![0i16; size]))
        .collect();
    unsafe {
        for (header, data) in buffers.iter_mut() {
            header.lpData = windows::core::PSTR(data.as_mut_ptr() as *mut u8);
            header.dwBufferLength = (size * 2) as u32;
            waveInPrepareHeader(device, &mut **header, header_size);
            waveInAddBuffer(device, &mut **header, header_size);
        }
        waveInStart(device);
    }
    let _ = ready.send(Ok(()));
    let mut splitter = Splitter::default();
    let mut next = 0;
    let mut heard = 0usize;
    let mut loudest = 0u16;
    while !stop.load(Relaxed) {
        let (header, data) = &mut buffers[next];
        // Der Treiber setzt das Flag aus einem anderen Thread.
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
        if unsafe { std::ptr::addr_of!(header.dwFlags).read_unaligned() } & WHDR_DONE == 0 {
            std::thread::sleep(Duration::from_millis(15));
            continue;
        }
        let recorded = header.dwBytesRecorded as usize / 2;
        level.store(rms(&data[..recorded]), Relaxed);
        if heard < RATE as usize * 3 {
            loudest = data[..recorded]
                .iter()
                .map(|s| s.unsigned_abs())
                .max()
                .unwrap_or(0)
                .max(loudest);
            heard += recorded;
            if heard >= RATE as usize * 3 && loudest < 4 {
                let _ = segments.send(Vec::new());
            }
        }
        for segment in splitter.push(&data[..recorded]) {
            let _ = segments.send(segment);
        }
        unsafe {
            header.dwFlags &= !WHDR_DONE;
            waveInAddBuffer(device, &mut **header, header_size);
        }
        next = (next + 1) % buffers.len();
    }
    unsafe {
        waveInStop(device);
        waveInReset(device);
        // Restliche Puffer in Aufnahmereihenfolge, beginnend beim ältesten.
        let count = buffers.len();
        for i in 0..count {
            let (header, data) = &mut buffers[(next + i) % count];
            if header.dwBytesRecorded > 0 && header.dwFlags & WHDR_DONE != 0 {
                let recorded = header.dwBytesRecorded as usize / 2;
                for segment in splitter.push(&data[..recorded]) {
                    let _ = segments.send(segment);
                }
            }
            waveInUnprepareHeader(device, &mut **header, header_size);
        }
        waveInClose(device);
    }
    if let Some(segment) = splitter.finish() {
        let _ = segments.send(segment);
    }
}

fn inference_body(samples: &[i16], boundary: &str, prompt: &str) -> Vec<u8> {
    let wav = wav_bytes(&padded(samples));

    let mut body = Vec::new();
    body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"diktat.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes());
    body.extend(&wav);
    if !prompt.is_empty() {
        body.extend(format!("\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"prompt\"\r\n\r\n{prompt}").as_bytes());
    }
    body.extend(format!("\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"response_format\"\r\n\r\njson\r\n--{boundary}--\r\n").as_bytes());
    body
}

/// Hängt Stille an: whisper.cpp erkennt unter einer Sekunde gar nichts, und ein Wort, das direkt
/// am Ende abbricht (Diktat mitten im Satz beendet), geht sonst leicht verloren.
fn padded(samples: &[i16]) -> Vec<i16> {
    let tail = RATE as usize / 2;
    let len = (samples.len() + tail).max(RATE as usize * 3 / 2);
    let mut out = samples.to_vec();
    out.resize(len, 0);
    out
}

fn spelling_prompt(entries: &[crate::lexicon::Entry]) -> String {
    let mut prompt = String::new();
    let mut words = 0;
    for entry in entries {
        let name = &entry.schreibweise;
        let separator = if prompt.is_empty() { "" } else { ", " };
        let count = name.split_whitespace().count();
        if words + count > 200
            || prompt.chars().count() + separator.len() + name.chars().count() > 800
        {
            continue;
        }
        words += count;
        prompt.push_str(separator);
        prompt.push_str(name);
    }
    prompt
}

// Längste Variante zuerst. Ein Ersatz wird nicht ein zweites Mal ausgewertet.
fn replace_variants(text: &str, entries: &[crate::lexicon::Entry]) -> String {
    let mut variants = Vec::new();
    for entry in entries {
        for variant in &entry.erkannt_als {
            if !variant.is_empty() {
                variants.push((
                    variant.chars().count(),
                    variant.to_lowercase(),
                    &entry.schreibweise,
                ));
            }
        }
    }
    if variants.is_empty() {
        return text.into();
    }
    variants.sort_by_key(|v| std::cmp::Reverse(v.0));
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut result = String::new();
    let mut rest = text;
    let mut inside = false;
    while let Some(c) = rest.chars().next() {
        if !inside {
            if let Some((end, spelling)) =
                variants.iter().find_map(|(length, variant, spelling)| {
                    let end = rest
                        .char_indices()
                        .nth(*length)
                        .map_or(rest.len(), |(i, _)| i);
                    (!rest[end..].starts_with(word) && rest[..end].to_lowercase() == *variant)
                        .then_some((end, spelling))
                })
            {
                result.push_str(spelling);
                inside = rest[..end].ends_with(word);
                rest = &rest[end..];
                continue;
            }
        }
        result.push(c);
        inside = word(c);
        rest = &rest[c.len_utf8()..];
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(ms: usize, amplitude: f64) -> Vec<i16> {
        (0..RATE as usize * ms / 1000)
            .map(|i| ((i as f64 * 0.12).sin() * amplitude) as i16)
            .collect()
    }

    /// Nimmt fünf Sekunden auf und zeigt die Abschnitte:
    /// `cargo test records_microphone -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn records_microphone() {
        let (tx, rx) = mpsc::channel();
        println!("Mikrofone: {:?}", microphones());
        let recorder =
            Recorder::start(tx, &std::env::var("VORLESER_MIC").unwrap_or_default()).unwrap();
        let meter = recorder.level_meter();
        let mut peak = 0;
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(100));
            peak = peak.max(meter.load(Relaxed));
        }
        println!("höchster Pegel: {peak}");
        drop(recorder);
        for segment in rx {
            let peak = segment.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
            println!(
                "Abschnitt: {:.1} s, Spitze {peak}",
                segment.len() as f64 / RATE as f64
            );
        }
    }

    #[test]
    fn splits_at_pauses() {
        let mut splitter = Splitter::default();
        let mut audio = tone(500, 50.0); // Stille (leises Rauschen)
        audio.extend(tone(1200, 6000.0)); // „Sprechen“
        audio.extend(tone(1000, 50.0)); // Pause → Abschnitt fertig
        audio.extend(tone(900, 6000.0));
        let mut segments = splitter.push(&audio);
        assert_eq!(segments.len(), 1, "nach der Pause genau ein Abschnitt");
        let first = segments.remove(0).len() as f64 / RATE as f64;
        // Vorlauf (bis 0,5 s) + Sprechen + Pause.
        assert!(first > 1.9 && first < 2.6, "Länge {first}");
        let last = splitter.finish().expect("zweiter Abschnitt beim Beenden");
        assert!(last.len() as f64 / RATE as f64 > 0.8);
        // Kurzes Knacken ist kein Abschnitt.
        assert!(splitter.push(&tone(100, 6000.0)).is_empty() && splitter.finish().is_none());
    }

    /// Leises Rauschen wie bei einem Mikrofon im stillen Raum (reproduzierbar).
    fn noise(ms: usize, amplitude: f64, seed: u64) -> Vec<i16> {
        let mut state = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (0..RATE as usize * ms / 1000)
            .map(|_| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (((state >> 33) as f64 / (1u64 << 31) as f64) * 2.0 - 1.0) * amplitude
            })
            .map(|s| s as i16)
            .collect()
    }

    /// „Sprache“: Ton mit Silbenrhythmus (vier Silben je Sekunde, zwischen den Silben kurz
    /// leiser) über leisem Rauschen, damit jede Stelle im Testaudio eindeutig ist.
    fn speech(ms: usize, amplitude: f64, seed: u64) -> Vec<i16> {
        noise(ms, 40.0, seed)
            .iter()
            .enumerate()
            .map(|(i, &n)| {
                let t = i as f64 / RATE as f64;
                let syllable = 0.25 + 0.75 * (t * std::f64::consts::PI * 4.0).sin().abs();
                ((i as f64 * 0.12).sin() * amplitude * syllable) as i16 + n
            })
            .collect()
    }

    /// Schickt Audio in kleinen Stücken (wie vom Mikrofon) durch den Splitter, beendet ihn und
    /// liefert die Abschnitte mit ihrer Lage im Audio (Anfang, Ende in Samples).
    fn split(audio: &[i16]) -> Vec<(usize, usize)> {
        let mut splitter = Splitter::default();
        let mut segments = Vec::new();
        for chunk in audio.chunks(1600) {
            segments.extend(splitter.push(chunk));
        }
        segments.extend(splitter.finish());
        segments
            .iter()
            .map(|segment| {
                let key = &segment[..64.min(segment.len())];
                let start = audio
                    .windows(key.len())
                    .position(|w| w == key)
                    .expect("Abschnitt stammt aus dem Audio");
                assert_eq!(&audio[start..start + segment.len()], &segment[..]);
                (start, start + segment.len())
            })
            .collect()
    }

    fn covered(spans: &[(usize, usize)], from: usize, to: usize) -> bool {
        (from..to).all(|i| spans.iter().any(|&(a, b)| a <= i && i < b))
    }

    fn ms(ms: usize) -> usize {
        RATE as usize * ms / 1000
    }

    #[test]
    fn keeps_soft_onset() {
        // Leiser Anlaut (z. B. „h“ oder „f“), der allein unter der Schwelle bleibt, direkt vor
        // dem lauten Teil des Wortes.
        let mut audio = noise(1000, 60.0, 1);
        audio.extend(speech(450, 300.0, 2));
        audio.extend(speech(1000, 6000.0, 3));
        audio.extend(noise(1200, 60.0, 4));
        let spans = split(&audio);
        assert_eq!(spans.len(), 1, "{spans:?}");
        assert!(
            covered(&spans, ms(1000), ms(2450)),
            "Anlaut fehlt: {spans:?}"
        );
    }

    #[test]
    fn keeps_short_word() {
        // „Ja.“ – ein kurzes Wort mit Pause davor und danach.
        let mut audio = noise(1000, 60.0, 5);
        audio.extend(speech(220, 6000.0, 6));
        audio.extend(noise(1200, 60.0, 7));
        let spans = split(&audio);
        assert_eq!(spans.len(), 1, "kurzes Wort verworfen");
        assert!(covered(&spans, ms(1000), ms(1220)));
    }

    #[test]
    fn hears_quiet_speaker_right_away() {
        // Leise Stimme (Headset weit weg), die gleich nach dem Start zu sprechen beginnt.
        let mut audio = noise(200, 40.0, 8);
        audio.extend(speech(1500, 900.0, 9));
        audio.extend(noise(1200, 40.0, 10));
        let spans = split(&audio);
        assert_eq!(spans.len(), 1, "leise Stimme nicht erkannt");
        assert!(covered(&spans, ms(200), ms(1700)), "{spans:?}");
    }

    #[test]
    fn hears_soft_word_after_long_speech() {
        // Nach langem lautem Sprechen darf die Schwelle nicht so hoch steigen, dass ein leises
        // Wort nach kurzer Pause fehlt.
        let mut audio = noise(500, 60.0, 11);
        audio.extend(speech(8000, 8000.0, 12));
        audio.extend(noise(1000, 60.0, 13));
        audio.extend(speech(600, 700.0, 14));
        audio.extend(noise(1200, 60.0, 15));
        let spans = split(&audio);
        let soft = ms(9500)..ms(10100);
        assert!(covered(&spans, soft.start, soft.end), "{spans:?}");
    }

    #[test]
    fn loses_nothing_at_boundaries() {
        // Sätze mit Pausen von 0,5 bis 1 s, ein Satz von 25 s mit kurzen Atempausen und einer
        // von 32 s ohne jede Pause.
        let mut audio = noise(800, 60.0, 20);
        let mut speech_spans = Vec::new();
        let parts: [(usize, usize); 7] = [
            (2000, 500),
            (300, 700),
            (1500, 1000),
            (25000, 0),
            (0, 900),
            (32000, 1000),
            (800, 1200),
        ];
        for (n, (talk, pause)) in parts.into_iter().enumerate() {
            if talk == 25000 {
                // Atempausen von 0,3 s alle 4 s.
                for k in 0..6 {
                    let start = audio.len();
                    audio.extend(speech(4000, 5000.0, 100 + k));
                    speech_spans.push((start, audio.len()));
                    audio.extend(noise(300, 60.0, 200 + k));
                }
                let start = audio.len();
                audio.extend(speech(200, 5000.0, 300));
                speech_spans.push((start, audio.len()));
            } else if talk > 0 {
                let start = audio.len();
                audio.extend(speech(talk, 5000.0, 30 + n as u64));
                speech_spans.push((start, audio.len()));
            }
            audio.extend(noise(pause, 60.0, 50 + n as u64));
        }
        let spans = split(&audio);
        for &(from, to) in &speech_spans {
            assert!(
                covered(&spans, from, to),
                "Sprache {from}..{to} fehlt: {spans:?}"
            );
        }
        for &(a, b) in &spans {
            assert!(
                b - a <= ms(28_000),
                "Abschnitt zu lang für die Erkennung: {} s",
                (b - a) / RATE as usize
            );
        }
    }

    #[test]
    fn silence_makes_no_segments() {
        let mut audio = noise(5000, 150.0, 40);
        audio.extend(tone(60, 6000.0)); // Knacken
        audio.extend(noise(2000, 150.0, 41));
        assert!(split(&audio).is_empty());
    }

    #[test]
    fn ignores_steady_fan_noise() {
        // Ein Lüfter, lauter als die Schwelle: höchstens der Anfang wird kurz als Sprache
        // genommen, danach gilt er als Grundrauschen.
        let spans = split(&noise(10_000, 700.0, 42));
        assert!(spans.len() <= 1, "{spans:?}");
        assert!(spans.iter().all(|&(a, b)| b - a < ms(3000)), "{spans:?}");
    }

    #[test]
    fn delivers_last_segment_on_stop() {
        // Das Diktat wird mitten im Satz beendet: der Rest kommt trotzdem an.
        let path = std::env::temp_dir().join("vorleser-diktat-test.wav");
        let mut audio = noise(300, 60.0, 60);
        audio.extend(speech(3000, 5000.0, 61));
        std::fs::write(&path, wav_bytes(&audio)).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let (segments, received) = mpsc::channel();
        let (ready, _) = mpsc::channel();
        let replay = {
            let stop = stop.clone();
            let path = path.clone();
            std::thread::spawn(move || {
                replay_wav(path, stop, segments, ready, Arc::new(AtomicU32::new(0)))
            })
        };
        std::thread::sleep(Duration::from_millis(2000));
        stop.store(true, Relaxed);
        replay.join().unwrap();
        let _ = std::fs::remove_file(&path);
        let all: Vec<Vec<i16>> = received.iter().collect();
        assert_eq!(all.len(), 1);
        assert!(all[0].len() >= ms(1500), "{}", all[0].len());
    }

    #[test]
    fn pads_short_segments_for_whisper() {
        // whisper.cpp erkennt unter einer Sekunde gar nichts.
        let body = inference_body(&speech(300, 5000.0, 70), "abc", "");
        let wav_len = body.len() - 200; // Kopf und Formularteile grob abziehen
        assert!(wav_len > 2 * ms(1000), "{wav_len}");
    }

    #[test]
    fn dictionary_variants() {
        let entries =
            [crate::lexicon::Entry::new("Beubl", "", "Beutel; Bübel; Bei Bel; Bei").unwrap()];
        assert_eq!(
            replace_variants("Herr Beutel kommt", &entries),
            "Herr Beubl kommt"
        );
        assert_eq!(
            replace_variants("Beutelsbach, Geldbeutel: BÜBEL! „bei Bel“.", &entries),
            "Beutelsbach, Geldbeutel: Beubl! „Beubl“."
        );
        assert_eq!(replace_variants("Beutel", &[]), "Beutel");
    }

    #[test]
    fn dictionary_form() {
        let entry = |name| crate::lexicon::Entry::new(name, "", "").unwrap();
        let prompt = spelling_prompt(&[entry("Beubl"), entry("Müller"), entry(&"a".repeat(800))]);
        let body = inference_body(&[1], "abc", &prompt);
        assert!(String::from_utf8_lossy(&body)
            .contains("name=\"prompt\"\r\n\r\nBeubl, Müller\r\n--abc"));
        assert!(
            !String::from_utf8_lossy(&inference_body(&[1], "abc", &spelling_prompt(&[])))
                .contains("prompt")
        );
    }

    #[test]
    fn drops_silence_hallucinations() {
        assert_eq!(
            clean_transcript(" Untertitel im Auftrag des ZDF, 2021\n"),
            ""
        );
        assert_eq!(
            clean_transcript(" Guten Morgen,\n wie geht es? "),
            "Guten Morgen, wie geht es?"
        );
        assert_eq!(clean_transcript("Untertitel der Amara.org-Community"), "");
        assert_eq!(clean_transcript("Copyright WDR 2020"), "");
        assert_eq!(clean_transcript("Vielen Dank fürs Zuschauen!"), "");
        // Echte Sätze mit diesen Wörtern bleiben.
        for text in [
            "Das Copyright liegt beim Verlag.",
            "Bitte die Untertitel einschalten.",
            "Ich sage vielen Dank fürs Zuschauen beim Probelesen.",
        ] {
            assert_eq!(clean_transcript(text), text);
        }
    }

    #[test]
    fn removes_fillers_and_repetitions() {
        let cases = [
            (
                "Ich wollte, äh, noch was sagen.",
                "Ich wollte, noch was sagen.",
            ),
            ("Äh, ich denke schon.", "Ich denke schon."),
            ("Ähm ja, das passt.", "Ja, das passt."),
            ("Das ist gut, ähm.", "Das ist gut."),
            ("Wir treffen uns hm morgen", "Wir treffen uns morgen"),
            ("Ich ich habe das gemacht.", "Ich habe das gemacht."),
            ("ich ich ich weiß nicht", "ich weiß nicht"),
            ("Ich habe ich habe keine Zeit.", "Ich habe keine Zeit."),
            (
                "die Frau, die die Tür öffnete",
                "die Frau, die die Tür öffnete",
            ),
            ("der der der Mann", "der Mann"),
            ("Bitte, bitte nicht.", "Bitte, bitte nicht."),
            ("um 10 Uhr", "um 10 Uhr"),
            ("Seite 1 1 und 2", "Seite 1 1 und 2"),
            ("Das war das war gut.", "Das war gut."),
            ("Das war das war's.", "Das war das war's."),
            ("", ""),
        ];
        for (input, expected) in cases {
            assert_eq!(remove_fillers(input), expected, "{input}");
        }
    }

    #[test]
    fn writes_wav() {
        let wav = wav_bytes(&[0, 1000, -1000]);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(wav.len(), 44 + 6);
    }

    /// Probe von Hand mit installiertem whisper.cpp (Testordner über LOCALAPPDATA):
    /// `VORLESER_WAV=<16-kHz-WAV>`, dann `cargo test whisper_server -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn whisper_server() {
        if best_installed().is_none() {
            let start = Instant::now();
            install(&MODELS[0], |_, _, _| true).unwrap();
            println!("installiert in {:?}", start.elapsed());
        }
        let model = best_installed().expect("kein Modell installiert");
        let start = Instant::now();
        let server = Server::start(model, "de").unwrap();
        println!("Server bereit nach {:?}", start.elapsed());
        let samples = read_wav(&std::fs::read(std::env::var("VORLESER_WAV").unwrap()).unwrap());
        let start = Instant::now();
        let text = server.transcribe(&samples).unwrap();
        println!("erkannt in {:?}: {text}", start.elapsed());
        assert!(!text.is_empty());
    }
}
