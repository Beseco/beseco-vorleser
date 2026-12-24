//! KI-Stimmen mit Piper (https://github.com/rhasspy/piper, MIT). Programm und Stimmen werden
//! erst auf Wunsch geladen, per SHA-256 geprüft und unter `%LOCALAPPDATA%\Vorleser\piper`
//! abgelegt. Danach läuft alles ohne Internet.
//!
//! Beim Vorlesen läuft `piper.exe` als eigener Prozess: Vorleser schickt ihm Satz für Satz,
//! Piper schreibt je Satz eine WAV in eine eigene Named Pipe, und ein Hintergrund-Thread spielt
//! sie nacheinander über `waveOut` ab. So kann der nächste Satz entstehen, während der aktuelle
//! läuft, und das Fenster markiert beim Mitlesen den gerade gesprochenen Satz.
//!
//! Bis 0.6 schrieb Piper je Satz eine Datei in den Temp-Ordner, die gleich wieder gelöscht wurde.
//! Dieses Muster (viele Dateien anlegen, beschreiben, löschen) hielten Virenscanner wie Trend Micro
//! Apex One für Ransomware und beendeten Vorleser. Über die Pipe bleibt alles im Speicher.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_CONNECTED, ERROR_PIPE_LISTENING,
    HANDLE, HWND, LPARAM, WPARAM,
};
use windows::Win32::Media::Audio::{
    waveOutClose, waveOutOpen, waveOutPause, waveOutPrepareHeader, waveOutReset, waveOutRestart,
    waveOutSetVolume, waveOutUnprepareHeader, waveOutWrite, CALLBACK_NULL, HWAVEOUT, WAVEFORMATEX,
    WAVEHDR, WAVE_FORMAT_PCM, WAVE_MAPPER, WHDR_DONE,
};
use windows::Win32::Security::Cryptography::{
    BCryptCloseAlgorithmProvider, BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash,
    BCryptHashData, BCryptOpenAlgorithmProvider, BCRYPT_ALG_HANDLE, BCRYPT_HASH_HANDLE,
    BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS, BCRYPT_SHA256_ALGORITHM,
};
use windows::Win32::Storage::FileSystem::{
    ReadFile, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_NOWAIT, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::http;
use crate::i18n::t;
use crate::textprep::{split_sentences, Sentence};

/// Piper für Windows, letzte Ausgabe des Projekts (2023, MIT-Lizenz).
const ENGINE_URL: &str =
    "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_windows_amd64.zip";
const ENGINE_SHA256: &str = "f3c58906402b24f3a96d92145f58acba6d86c9b5db896d207f78dc80811efcea";
pub const ENGINE_SIZE: u64 = 22_477_236;

/// Stimmen-Archiv auf Hugging Face, auf einen festen Stand gepinnt.
const VOICES_URL: &str =
    "https://huggingface.co/rhasspy/piper-voices/resolve/5041a7a49ae5b3a0f30e6837769eb03fdbb231bd/";

/// Startet Prozesse ohne Konsolenfenster.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct CatalogVoice {
    /// Dateiname ohne Endung, z. B. "de_DE-thorsten-medium".
    pub key: &'static str,
    /// Pfad im Stimmen-Archiv ohne Endung.
    path: &'static str,
    pub name: &'static str,
    /// Englische Beschreibung; übersetzt steht sie in den Sprachdateien unter `ai.desc.<key>`.
    pub description_en: &'static str,
    pub lang_id: u16,
    sha256: &'static str,
    pub size: u64,
    pub license: &'static str,
}

/// Nur Stimmen, deren Trainingsdaten frei nutzbar sind (gemeinfrei bzw. CC0).
pub const CATALOG: [CatalogVoice; 5] = [
    CatalogVoice {
        key: "de_DE-thorsten-medium",
        path: "de/de_DE/thorsten/medium/de_DE-thorsten-medium",
        name: "Thorsten",
        description_en: "German, male",
        lang_id: 0x0407,
        sha256: "7e64762d8e5118bb578f2eea6207e1a35a8e0c30595010b666f983fc87bb7819",
        size: 63_201_294,
        license: "CC0",
    },
    CatalogVoice {
        key: "de_DE-thorsten-high",
        path: "de/de_DE/thorsten/high/de_DE-thorsten-high",
        name: "Thorsten HD",
        description_en: "German, male, highest quality",
        lang_id: 0x0407,
        sha256: "9df1c43c61149ef9b39e618e2b861fbe41e1fcea9390b2dac62e8761573ea4f1",
        size: 113_895_201,
        license: "CC0",
    },
    CatalogVoice {
        key: "de_DE-kerstin-low",
        path: "de/de_DE/kerstin/low/de_DE-kerstin-low",
        name: "Kerstin",
        description_en: "German, female",
        lang_id: 0x0407,
        sha256: "d352a7641892cebf2903859af94e9ba81a141110215fe3943bcda7f7da401b7a",
        size: 63_104_526,
        license: "CC0",
    },
    CatalogVoice {
        key: "en_US-ljspeech-high",
        path: "en/en_US/ljspeech/high/en_US-ljspeech-high",
        name: "Linda",
        description_en: "English, female, highest quality",
        lang_id: 0x0409,
        sha256: "5d4f08ba6a2a48c44592eed3ce56bf85e9de3dd4e20df90541ae68a8310c029a",
        size: 114_199_011,
        license: "Public Domain (LJ Speech)",
    },
    CatalogVoice {
        key: "en_US-kristin-medium",
        path: "en/en_US/kristin/medium/en_US-kristin-medium",
        name: "Kristin",
        description_en: "English, female",
        lang_id: 0x0409,
        sha256: "5849957f929cbf720c258f8458692d6103fff2f0e3d3b19c8259474bb06a18d4",
        size: 63_531_379,
        license: "Public Domain (LibriVox)",
    },
];

pub fn find(key: &str) -> Option<&'static CatalogVoice> {
    CATALOG.iter().find(|v| v.key == key)
}

fn base_dir() -> PathBuf {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    local.join("Vorleser").join("piper")
}

/// Ordner, den die Deinstallation entfernt (siehe Installer).
fn engine_dir() -> PathBuf {
    base_dir().join("engine")
}

fn engine_exe() -> PathBuf {
    engine_dir().join("piper").join("piper.exe")
}

fn model_path(key: &str) -> PathBuf {
    base_dir().join("voices").join(format!("{key}.onnx"))
}

fn config_path(key: &str) -> PathBuf {
    base_dir().join("voices").join(format!("{key}.onnx.json"))
}

pub fn engine_installed() -> bool {
    engine_exe().is_file()
}

pub fn is_installed(key: &str) -> bool {
    engine_installed() && model_path(key).is_file() && config_path(key).is_file()
}

pub fn installed() -> impl Iterator<Item = &'static CatalogVoice> {
    CATALOG.iter().filter(|v| is_installed(v.key))
}

/// Abtastrate aus der Modellbeschreibung, z. B. `"sample_rate": 22050`.
fn sample_rate(key: &str) -> u32 {
    let json = std::fs::read_to_string(config_path(key)).unwrap_or_default();
    json.find("\"sample_rate\"")
        .and_then(|i| {
            let rest = json[i + 13..].trim_start().strip_prefix(':')?.trim_start();
            rest[..rest.find(|c: char| !c.is_ascii_digit())?]
                .parse()
                .ok()
        })
        .unwrap_or(22_050)
}

/// Was [`install`] gerade lädt.
#[derive(Clone, Copy, PartialEq)]
pub enum Stage {
    Engine,
    Voice,
}

/// Lädt Piper (falls noch nicht vorhanden) und die Stimme. `progress` erhält Abschnitt,
/// geladene und erwartete Bytes und bricht mit `false` ab.
pub fn install(
    voice: &CatalogVoice,
    mut progress: impl FnMut(Stage, u64, u64) -> bool,
) -> Result<(), String> {
    let voices = base_dir().join("voices");
    std::fs::create_dir_all(&voices).map_err(|e| e.to_string())?;
    if !engine_installed() {
        let zip = base_dir().join("piper.zip.part");
        http::download(ENGINE_URL, &zip, |done, total| {
            progress(Stage::Engine, done, total)
        })?;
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

    let part = voices.join(format!("{}.onnx.part", voice.key));
    let url = format!("{VOICES_URL}{}.onnx", voice.path);
    http::download(&url, &part, |done, total| {
        progress(Stage::Voice, done, total)
    })?;
    if let Err(e) = verify(&part, voice.sha256) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    let config = http::get_text(&format!("{VOICES_URL}{}.onnx.json", voice.path), None)
        .filter(|json| json.contains("\"sample_rate\""))
        .ok_or_else(|| t("err.model_config").to_string())?;
    std::fs::write(config_path(voice.key), config).map_err(|e| e.to_string())?;
    std::fs::rename(&part, model_path(voice.key)).map_err(|e| e.to_string())?;
    Ok(())
}

/// Löscht eine Stimme. Piper selbst bleibt, bis keine Stimme mehr übrig ist.
pub fn remove(key: &str) {
    let _ = std::fs::remove_file(model_path(key));
    let _ = std::fs::remove_file(config_path(key));
    if installed().next().is_none() {
        let _ = std::fs::remove_dir_all(engine_dir());
    }
}

/// Entpackt ein ZIP-Archiv mit dem tar.exe von Windows (seit Windows 10, Version 1803).
pub(crate) fn unpack(zip: &Path, target: &Path) -> bool {
    let tar = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
        .join("System32")
        .join("tar.exe");
    Command::new(tar)
        .arg("-xf")
        .arg(zip)
        .arg("-C")
        .arg(target)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|status| status.success())
}

pub(crate) fn verify(path: &Path, expected: &str) -> Result<(), String> {
    match sha256_file(path) {
        Some(hash) if hash == expected => Ok(()),
        _ => {
            let _ = std::fs::remove_file(path);
            Err(t("err.checksum").to_string())
        }
    }
}

fn sha256_file(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    unsafe {
        let mut algorithm = BCRYPT_ALG_HANDLE::default();
        BCryptOpenAlgorithmProvider(
            &mut algorithm,
            BCRYPT_SHA256_ALGORITHM,
            PCWSTR::null(),
            BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
        )
        .ok()
        .ok()?;
        let mut hash = BCRYPT_HASH_HANDLE::default();
        let created = BCryptCreateHash(algorithm, &mut hash, None, None, 0).is_ok();
        let mut digest = [0u8; 32];
        let mut ok = created;
        let mut buffer = vec![0u8; 1 << 20];
        while ok {
            match file.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => ok = BCryptHashData(hash, &buffer[..n], 0).is_ok(),
                Err(_) => ok = false,
            }
        }
        ok = ok && BCryptFinishHash(hash, &mut digest, 0).is_ok();
        if created {
            let _ = BCryptDestroyHash(hash);
        }
        let _ = BCryptCloseAlgorithmProvider(algorithm, 0);
        ok.then(|| digest.iter().map(|b| format!("{b:02x}")).collect())
    }
}

/// SAPI-Geschwindigkeit (-10 bis 10) als Piper-Lautlänge: 10 entspricht etwa dreifachem Tempo.
fn length_scale(rate: i32) -> f32 {
    3f32.powf(-(rate.clamp(-10, 10) as f32) / 10.0)
}

#[derive(Default)]
struct Status {
    /// Gerade gesprochener Satz (Anfang, Länge) und ob er seit der letzten Abfrage neu ist.
    current: Option<(u32, u32)>,
    changed: bool,
    finished: Option<Result<(), String>>,
}

struct Shared {
    cancel: AtomicBool,
    paused: AtomicBool,
    device: AtomicIsize,
    /// Aktuelle Wünsche; Tempo gilt ab dem nächsten Satz, Lautstärke sofort.
    rate: AtomicI32,
    volume: AtomicU32,
    status: Mutex<Status>,
}

/// Eine laufende Ausgabe mit einer KI-Stimme.
pub struct Session {
    shared: Arc<Shared>,
}

/// Was seit der letzten Abfrage passiert ist.
pub struct Progress {
    pub sentence: Option<(u32, u32)>,
    pub finished: Option<Result<(), String>>,
}

impl Session {
    /// Beginnt mit dem Vorlesen. `hwnd` erhält `msg`, sobald ein neuer Satz beginnt und am Ende.
    pub fn start(key: &str, text: &str, rate: i32, volume: u32, hwnd: HWND, msg: u32) -> Session {
        let shared = Arc::new(Shared {
            cancel: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            device: AtomicIsize::new(0),
            rate: AtomicI32::new(rate),
            volume: AtomicU32::new(volume),
            status: Mutex::new(Status::default()),
        });
        let worker = shared.clone();
        let key = key.to_string();
        let sentences = spoken_sentences(text);
        let target = hwnd.0 as isize;
        std::thread::spawn(move || {
            let notify = || unsafe {
                let _ = PostMessageW(Some(HWND(target as *mut _)), msg, WPARAM(0), LPARAM(0));
            };
            let result = play(&worker, &key, &sentences, rate, volume, &notify);
            worker.status.lock().unwrap().finished = Some(result);
            notify();
        });
        Session { shared }
    }

    /// Neues Tempo (-10 bis 10): Piper wird dafür vor dem nächsten Satz neu gestartet.
    pub fn set_rate(&self, rate: i32) {
        self.shared.rate.store(rate.clamp(-10, 10), Relaxed);
    }

    /// Neue Lautstärke in Prozent, hörbar sofort.
    pub fn set_volume(&self, volume: u32) {
        let volume = volume.min(100);
        self.shared.volume.store(volume, Relaxed);
        if let Some(device) = self.device() {
            unsafe {
                waveOutSetVolume(Some(device), wave_level(volume));
            }
        }
    }

    pub fn pause(&self) {
        self.shared.paused.store(true, Relaxed);
        if let Some(device) = self.device() {
            unsafe {
                waveOutPause(device);
            }
        }
    }

    pub fn resume(&self) {
        self.shared.paused.store(false, Relaxed);
        if let Some(device) = self.device() {
            unsafe {
                waveOutRestart(device);
            }
        }
    }

    pub fn poll(&self) -> Progress {
        let mut status = self.shared.status.lock().unwrap();
        let sentence = if std::mem::take(&mut status.changed) {
            status.current
        } else {
            None
        };
        Progress {
            sentence,
            finished: status.finished.take(),
        }
    }

    fn device(&self) -> Option<HWAVEOUT> {
        let raw = self.shared.device.load(Relaxed);
        (raw != 0).then_some(HWAVEOUT(raw as _))
    }
}

impl Drop for Session {
    /// Beendet die Ausgabe; der Thread räumt danach selbst auf.
    fn drop(&mut self) {
        self.shared.cancel.store(true, Relaxed);
        if let Some(device) = self.device() {
            unsafe {
                waveOutReset(device);
            }
        }
    }
}

/// Startet Piper so, dass jede Eingabezeile JSON mit Text und Ziel (`output_file`) ist.
fn start_engine(key: &str, rate: i32) -> std::io::Result<Child> {
    Command::new(engine_exe())
        .arg("--model")
        .arg(model_path(key))
        .arg("--json-input")
        .arg("--length_scale")
        .arg(format!("{:.3}", length_scale(rate)))
        .arg("-q")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
}

/// Eingabezeile für `--json-input`: Piper schreibt die WAV dieses Satzes nach `target`.
fn json_line(text: &str, target: &str) -> String {
    format!(
        "{{\"text\": {}, \"output_file\": {}}}\n",
        crate::json::string(text),
        crate::json::string(target)
    )
}

/// Eine Named Pipe, in die Piper die WAV eines Satzes schreibt. Nur lokal, nur ein Gegenüber,
/// und der Name ist je Satz neu; ein fremdes Programm kann sich nicht vorher dazwischenschieben.
struct AudioPipe {
    handle: HANDLE,
    name: String,
}

impl AudioPipe {
    fn create() -> Option<AudioPipe> {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            r"\\.\pipe\hedgie-piper-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Relaxed)
        );
        // Nicht blockierend, damit das Warten auf Piper abbrechbar bleibt (siehe `receive`).
        let handle = unsafe {
            CreateNamedPipeW(
                &HSTRING::from(name.as_str()),
                PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                0,
                1 << 16,
                0,
                None,
            )
        };
        (!handle.is_invalid()).then_some(AudioPipe { handle, name })
    }

    /// Wartet, bis Piper die Pipe öffnet, und liest sie bis zum Ende. Piper öffnet sie schon vor
    /// dem Berechnen des Satzes; deshalb wird auch beim Lesen nicht blockiert, sondern in kurzen
    /// Abständen nachgesehen. `None`, wenn Piper vorher beendet ist, `cancel` gesetzt wird oder
    /// nach 60 Sekunden kein Ende kam.
    fn receive(&self, cancel: &AtomicBool, engine: &mut Child) -> Option<Vec<u8>> {
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut wait = || {
            if cancel.load(Relaxed)
                || Instant::now() > deadline
                || !matches!(engine.try_wait(), Ok(None))
            {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
            true
        };
        loop {
            match unsafe { ConnectNamedPipe(self.handle, None) } {
                Ok(()) => break,
                // ERROR_NO_DATA: Piper war schneller und hat schon geschrieben und geschlossen.
                Err(e)
                    if e.code() == ERROR_PIPE_CONNECTED.to_hresult()
                        || e.code() == ERROR_NO_DATA.to_hresult() =>
                {
                    break
                }
                Err(e) if e.code() == ERROR_PIPE_LISTENING.to_hresult() => {
                    if !wait() {
                        return None;
                    }
                }
                Err(_) => return None,
            }
        }
        let mut data = Vec::new();
        let mut chunk = vec![0u8; 1 << 16];
        loop {
            let mut read = 0;
            match unsafe { ReadFile(self.handle, Some(&mut chunk), Some(&mut read), None) } {
                Ok(()) => data.extend_from_slice(&chunk[..read as usize]),
                // Piper hat die Pipe geschlossen: Der Satz ist vollständig.
                Err(e) if e.code() == ERROR_BROKEN_PIPE.to_hresult() => return Some(data),
                // Noch nichts da, Piper rechnet noch.
                Err(e) if e.code() == ERROR_NO_DATA.to_hresult() => {
                    if !wait() {
                        return None;
                    }
                }
                Err(_) => return None,
            }
        }
    }
}

impl Drop for AudioPipe {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

/// Liest die Audiodaten (16 Bit, mono) aus einer WAV von Piper.
fn read_pcm(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut pos = 12;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().ok()?) as usize;
        if id == b"data" {
            let end = (pos + 8 + size).min(bytes.len());
            return Some(bytes[pos + 8..end].to_vec());
        }
        pos += 8 + size + (size & 1);
    }
    None
}

/// Ein an `waveOut` übergebener Puffer. Kopf und Daten müssen bis zum Ende der Wiedergabe an
/// derselben Stelle im Speicher bleiben, daher `Box` und ein unverändertes `Vec`.
struct Buffer {
    header: Box<WAVEHDR>,
    _data: Vec<u8>,
    range: (u32, u32),
}

/// Lautstärke in Prozent als Wert für `waveOutSetVolume` (links und rechts).
fn wave_level(volume: u32) -> u32 {
    let level = volume.min(100) * 0xFFFF / 100;
    level | (level << 16)
}

fn play(
    shared: &Shared,
    key: &str,
    sentences: &[Sentence],
    rate: i32,
    volume: u32,
    notify: &dyn Fn(),
) -> Result<(), String> {
    let mut engine_rate = rate;
    let mut engine = start_engine(key, rate).map_err(|e| e.to_string())?;
    let mut stdin = engine
        .stdin
        .take()
        .ok_or_else(|| t("err.piper_failed").to_string())?;
    let mut stdout = BufReader::new(
        engine
            .stdout
            .take()
            .ok_or_else(|| t("err.piper_failed").to_string())?,
    );

    let rate_hz = sample_rate(key);
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 1,
        nSamplesPerSec: rate_hz,
        nAvgBytesPerSec: rate_hz * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    let mut device = HWAVEOUT::default();
    if unsafe {
        waveOutOpen(
            Some(&mut device),
            WAVE_MAPPER,
            &format,
            None,
            None,
            CALLBACK_NULL,
        )
    } != 0
    {
        let _ = engine.kill();
        return Err(t("err.no_audio_device").to_string());
    }
    unsafe {
        waveOutSetVolume(Some(device), wave_level(volume));
        if shared.paused.load(Relaxed) {
            waveOutPause(device);
        }
    }
    shared.device.store(device.0 as isize, Relaxed);

    let header_size = std::mem::size_of::<WAVEHDR>() as u32;
    let mut queue: VecDeque<Buffer> = VecDeque::new();
    let mut next = 0;
    let mut playing = None;
    let mut result = Ok(());
    while !shared.cancel.load(Relaxed) {
        // Zuerst melden, welcher Satz gerade läuft: Das Berechnen der nächsten Sätze dauert mit
        // großen Stimmen länger als ein kurzer Satz, der sonst unmarkiert vorbeiginge.
        while queue
            .front()
            .is_some_and(|b| b.header.dwFlags & WHDR_DONE != 0)
        {
            let mut done = queue.pop_front().unwrap();
            unsafe {
                waveOutUnprepareHeader(device, &mut *done.header, header_size);
            }
        }
        let now = queue.front().map(|b| b.range);
        if now.is_some() && now != playing {
            playing = now;
            let mut status = shared.status.lock().unwrap();
            status.current = now;
            status.changed = true;
            drop(status);
            notify();
        }
        // Höchstens drei Sätze im Voraus, damit Pausen und Stopp sofort greifen.
        if queue.len() < 3 && next < sentences.len() {
            // Tempo geändert: Piper mit neuer Lautlänge neu starten (gilt ab diesem Satz).
            let wanted = shared.rate.load(Relaxed);
            if wanted != engine_rate {
                let _ = engine.kill();
                let _ = engine.wait();
                engine = match start_engine(key, wanted) {
                    Ok(engine) => engine,
                    Err(e) => {
                        result = Err(e.to_string());
                        break;
                    }
                };
                engine_rate = wanted;
                let (Some(new_in), Some(new_out)) = (engine.stdin.take(), engine.stdout.take())
                else {
                    result = Err(t("err.piper_failed").to_string());
                    break;
                };
                stdin = new_in;
                stdout = BufReader::new(new_out);
            }
            let sentence = &sentences[next];
            next += 1;
            let Some(pipe) = AudioPipe::create() else {
                result = Err(t("err.piper_failed").to_string());
                break;
            };
            let line = json_line(&sentence.text, &pipe.name);
            if stdin
                .write_all(line.as_bytes())
                .and_then(|()| stdin.flush())
                .is_err()
            {
                result = Err(t("err.piper_stopped").to_string());
                break;
            }
            let Some(wav) = pipe.receive(&shared.cancel, &mut engine) else {
                if !shared.cancel.load(Relaxed) {
                    result = Err(t("err.piper_stopped").to_string());
                }
                break;
            };
            // Danach meldet Piper das Ziel noch auf stdout; mitlesen, damit dessen Puffer nicht volläuft.
            let mut echo = String::new();
            if stdout.read_line(&mut echo).unwrap_or(0) == 0 {
                result = Err(t("err.piper_stopped").to_string());
                break;
            }
            let data = read_pcm(&wav).unwrap_or_default();
            if !data.is_empty() && !shared.cancel.load(Relaxed) {
                let mut header = Box::new(WAVEHDR {
                    lpData: windows::core::PSTR(data.as_ptr() as *mut u8),
                    dwBufferLength: data.len() as u32,
                    ..Default::default()
                });
                unsafe {
                    waveOutPrepareHeader(device, &mut *header, header_size);
                    waveOutWrite(device, &mut *header, header_size);
                }
                queue.push_back(Buffer {
                    header,
                    _data: data,
                    range: (sentence.start, sentence.len),
                });
            }
            continue;
        }
        if queue.is_empty() && next >= sentences.len() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }

    shared.device.store(0, Relaxed);
    unsafe {
        waveOutReset(device);
        for mut buffer in queue {
            waveOutUnprepareHeader(device, &mut *buffer.header, header_size);
        }
        waveOutClose(device);
    }
    drop(stdin);
    let _ = engine.kill();
    let _ = engine.wait();
    result
}

/// Zerlegt den Text in Sätze und setzt dabei die Aussprache aus dem Wörterbuch ein. Der Text der
/// Sätze ist der gesprochene; Start und Länge bleiben Positionen im Originaltext.
fn spoken_sentences(text: &str) -> Vec<Sentence> {
    let spoken = crate::lexicon::pronounce(text);
    let mut sentences = split_sentences(&spoken.text);
    for s in &mut sentences {
        (s.start, s.len) = spoken.original_range(s.start, s.len);
    }
    sentences
}

/// Schreibt `text` als WAV-Datei. Läuft synchron, gedacht für einen Hintergrund-Thread.
pub fn save_wav(key: &str, rate: i32, text: &str, path: &str) -> Result<(), String> {
    let lines: Vec<String> = spoken_sentences(text).into_iter().map(|s| s.text).collect();
    let mut child = Command::new(engine_exe())
        .arg("--model")
        .arg(model_path(key))
        .arg("--output_file")
        .arg(path)
        .arg("--length_scale")
        .arg(format!("{:.3}", length_scale(rate)))
        .arg("-q")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all((lines.join("\n") + "\n").as_bytes())
            .map_err(|e| e.to_string())?;
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(t("err.piper_failed").to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_rate_to_length_scale() {
        assert!((length_scale(0) - 1.0).abs() < 1e-6);
        assert!(length_scale(10) < 0.34 && length_scale(-10) > 2.9);
    }

    /// Probe von Hand mit echtem Download (rund 85 MB) in einen Testordner, stumm:
    /// `cargo test installs_and_speaks -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn installs_and_speaks() {
        let dir = std::env::temp_dir().join("vorleser-piper-test");
        std::env::set_var("LOCALAPPDATA", &dir);
        let voice = find("de_DE-thorsten-medium").unwrap();
        let start = std::time::Instant::now();
        let mut last = (Stage::Engine, 0u64);
        install(voice, |stage, done, total| {
            if stage != last.0 || done - last.1 > 20_000_000 || done == total {
                println!("{:?} {done}/{total}", stage == Stage::Engine);
                last = (stage, done);
            }
            true
        })
        .unwrap();
        println!("installiert in {:?}", start.elapsed());
        assert!(is_installed(voice.key));
        assert_eq!(sample_rate(voice.key), 22_050);

        let text = "Guten Tag. Das ist ein Test der KI-Stimme. Und ein dritter Satz.";
        let session = Session::start(voice.key, text, 2, 0, HWND::default(), 0);
        let start = std::time::Instant::now();
        let mut seen = Vec::new();
        let result = loop {
            std::thread::sleep(Duration::from_millis(50));
            let progress = session.poll();
            seen.extend(progress.sentence);
            if let Some(result) = progress.finished {
                break result;
            }
            assert!(start.elapsed().as_secs() < 60, "hängt");
        };
        println!("gesprochen in {:?}: {seen:?} {result:?}", start.elapsed());
        assert!(result.is_ok());
        assert_eq!(seen, vec![(0, 10), (11, 31), (43, 21)]);

        let wav = dir.join("test.wav");
        save_wav(voice.key, 0, text, wav.to_str().unwrap()).unwrap();
        assert!(std::fs::metadata(&wav).unwrap().len() > 100_000);
    }

    #[test]
    fn builds_json_lines() {
        assert_eq!(
            json_line("Er sagte \"Hallo\".", r"\\.\pipe\hedgie-piper-1-2"),
            "{\"text\": \"Er sagte \\\"Hallo\\\".\", \"output_file\": \"\\\\\\\\.\\\\pipe\\\\hedgie-piper-1-2\"}\n"
        );
    }

    #[test]
    fn reads_pcm_from_wav() {
        let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0".to_vec();
        wav.extend_from_slice(&[0; 16]);
        wav.extend_from_slice(b"data\x04\0\0\0\x01\x02\x03\x04");
        assert_eq!(read_pcm(&wav), Some(vec![1, 2, 3, 4]));
        assert_eq!(read_pcm(b"RIFF\0\0\0\0WAVE"), None);
    }

    /// Mit einer schon installierten KI-Stimme, stumm; prüft, dass kein Temp-Ordner entsteht.
    /// `cargo test speaks_through_pipe -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn speaks_through_pipe() {
        let voice = installed().next().expect("keine KI-Stimme installiert");
        let temp = std::env::temp_dir().join(format!("vorleser-piper-{}", std::process::id()));
        let text = "Guten Tag. Das ist ein Test der KI-Stimme. Und ein dritter Satz.";
        let session = Session::start(voice.key, text, 2, 0, HWND::default(), 0);
        let start = Instant::now();
        let mut seen = Vec::new();
        let result = loop {
            std::thread::sleep(Duration::from_millis(50));
            let progress = session.poll();
            seen.extend(progress.sentence);
            if let Some(result) = progress.finished {
                break result;
            }
            assert!(start.elapsed().as_secs() < 60, "hängt");
        };
        println!(
            "{} in {:?}: {seen:?} {result:?}",
            voice.key,
            start.elapsed()
        );
        assert!(result.is_ok());
        assert_eq!(seen, vec![(0, 10), (11, 31), (43, 21)]);
        assert!(!temp.exists(), "Temp-Ordner angelegt");

        // Abbrechen mitten im Text: Der Thread muss schnell fertig werden.
        let long = "Ein Satz zum Abbrechen. ".repeat(30);
        let session = Session::start(voice.key, &long, 0, 0, HWND::default(), 0);
        std::thread::sleep(Duration::from_millis(1500));
        let shared = session.shared.clone();
        drop(session);
        let start = Instant::now();
        while shared.status.lock().unwrap().finished.is_none() {
            assert!(start.elapsed().as_secs() < 5, "Abbruch hängt");
            std::thread::sleep(Duration::from_millis(20));
        }
        println!("abgebrochen in {:?}", start.elapsed());
    }

    #[test]
    fn catalog_is_consistent() {
        for voice in &CATALOG {
            assert!(voice.path.ends_with(voice.key));
            assert_eq!(voice.sha256.len(), 64);
        }
    }
}
