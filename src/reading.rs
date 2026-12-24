//! Lesestand und Lesezeichen je Datei, damit es beim erneuten Öffnen dort weitergeht, wo man
//! aufgehört hat. Gespeichert für die letzten 50 Dateien in `%APPDATA%\Vorleser\lesestand.json`,
//! also nur auf diesem PC und nur für diesen Benutzer. Eine Datei erkennt Hedgie an Pfad, Größe
//! und einer Prüfsumme über Anfang und Ende; ändert sich der Inhalt, beginnt sie wieder vorn.

use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::Mutex;

use crate::json::{self, Value};

/// So viele Dateien merkt sich Hedgie.
pub const LIMIT: usize = 50;
/// So viele Lesezeichen je Datei.
pub const BOOKMARK_LIMIT: usize = 20;

/// Eine Stelle im Text: Position (UTF-16-Einheiten im Textfeld) und der Text, der dort steht.
/// Mit dem Ausschnitt findet Hedgie die Stelle wieder, wenn sich der Text verschoben hat (etwa
/// nach dem Bereinigen).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mark {
    pub pos: u32,
    pub snippet: String,
}

/// Was Hedgie sich zu einer Datei merkt.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub path: String,
    pub hidden: bool,
    /// Größe und Prüfsumme, z. B. „52311-9f3c…“.
    pub key: String,
    pub position: Mark,
    pub bookmarks: Vec<Mark>,
}

/// Neueste zuerst; `None`, solange die Datei noch nicht gelesen wurde.
static ENTRIES: Mutex<Option<Vec<Entry>>> = Mutex::new(None);

fn path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(
        PathBuf::from(appdata)
            .join("Vorleser")
            .join("lesestand.json"),
    )
}

/// Kennung einer Datei aus Größe und einer Prüfsumme (FNV-1a) über die ersten und letzten
/// 64 KiB. Das ist schnell, auch bei großen PDFs, und erkennt geänderte Dateien.
pub fn file_key(path: &str) -> Option<String> {
    const PART: u64 = 64 * 1024;
    let mut file = std::fs::File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let mut data = Vec::new();
    file.by_ref().take(PART).read_to_end(&mut data).ok()?;
    if size > 2 * PART {
        file.seek(SeekFrom::Start(size - PART)).ok()?;
        file.take(PART).read_to_end(&mut data).ok()?;
    } else if size > PART {
        file.take(PART).read_to_end(&mut data).ok()?;
    }
    Some(format!("{size}-{:016x}", fnv1a(&data)))
}

fn fnv1a(data: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in data {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Kurzer Ausschnitt ab `pos` (bis zum Zeilenende, höchstens 40 Zeichen).
pub fn snippet(content: &[u16], pos: u32) -> String {
    let start = (pos as usize).min(content.len());
    let end = (start + 40).min(content.len());
    let text = String::from_utf16_lossy(&content[start..end]);
    text.lines().next().unwrap_or("").trim_end().to_string()
}

/// Wo `needle` heute steht: an `pos`, sonst an der nächstgelegenen Fundstelle, sonst bleibt es
/// bei `pos` (höchstens am Ende des Textes). Zu kurze Ausschnitte werden nicht gesucht.
pub fn locate(content: &[u16], pos: u32, needle: &str) -> u32 {
    let len = content.len() as u32;
    let needle: Vec<u16> = needle.encode_utf16().collect();
    if needle.len() < 4 {
        return pos.min(len);
    }
    let at = pos as usize;
    if content.get(at..at + needle.len()) == Some(&needle[..]) {
        return pos;
    }
    content
        .windows(needle.len())
        .enumerate()
        .filter(|(_, window)| *window == &needle[..])
        .map(|(i, _)| i as u32)
        .min_by_key(|i| i.abs_diff(pos))
        .unwrap_or(pos.min(len))
}

/// Wie [`locate`] für eine gemerkte Stelle.
pub fn find_mark(content: &[u16], mark: &Mark) -> u32 {
    locate(content, mark.pos, &mark.snippet)
}

fn load() -> Vec<Entry> {
    let Some(text) = path().and_then(|p| std::fs::read_to_string(p).ok()) else {
        return Vec::new();
    };
    parse(&text)
}

fn number(value: Option<&Value>) -> u32 {
    match value {
        Some(Value::Number(n)) if *n >= 0.0 => *n as u32,
        _ => 0,
    }
}

fn text(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn parse_mark(value: &Value) -> Mark {
    Mark {
        pos: number(value.get("pos")),
        snippet: text(value.get("snippet")),
    }
}

fn parse(source: &str) -> Vec<Entry> {
    let Some(value) = json::parse(source) else {
        return Vec::new();
    };
    let items = value.as_array().unwrap_or_default();
    items
        .iter()
        .map(|item| Entry {
            hidden: matches!(item.get("hidden"), Some(Value::Bool(true))),
            path: text(item.get("path")),
            key: text(item.get("key")),
            position: parse_mark(item),
            bookmarks: item
                .get("bookmarks")
                .and_then(Value::as_array)
                .unwrap_or_default()
                .iter()
                .map(parse_mark)
                .take(BOOKMARK_LIMIT)
                .collect(),
        })
        .filter(|e| !e.key.is_empty())
        .take(LIMIT)
        .collect()
}

fn mark_json(mark: &Mark) -> String {
    format!(
        "\"pos\": {}, \"snippet\": {}",
        mark.pos,
        json::string(&mark.snippet)
    )
}

fn serialize(entries: &[Entry]) -> String {
    let items: Vec<String> = entries
        .iter()
        .map(|e| {
            let bookmarks: Vec<String> = e
                .bookmarks
                .iter()
                .map(|b| format!("{{{}}}", mark_json(b)))
                .collect();
            format!(
                "{{\"hidden\": {}, \"path\": {}, \"key\": {}, {}, \"bookmarks\": [{}]}}",
                e.hidden,
                json::string(&e.path),
                json::string(&e.key),
                mark_json(&e.position),
                bookmarks.join(", ")
            )
        })
        .collect();
    format!("[\n  {}\n]\n", items.join(",\n  "))
}

fn save(entries: &[Entry]) {
    if crate::config::is_read_only() {
        return;
    }
    let Some(path) = path() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, serialize(entries));
}

fn with<R>(f: impl FnOnce(&mut Vec<Entry>) -> R) -> R {
    let mut guard = ENTRIES.lock().unwrap();
    f(guard.get_or_insert_with(load))
}

fn same_path(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Was Hedgie sich zu dieser Datei gemerkt hat: zuerst nach Pfad und Kennung, sonst nach der
/// Kennung allein (die Datei wurde verschoben oder umbenannt).
pub fn find(path: &str, key: &str) -> Option<Entry> {
    with(|entries| lookup(entries, path, key).cloned())
}

fn lookup<'e>(entries: &'e [Entry], path: &str, key: &str) -> Option<&'e Entry> {
    entries
        .iter()
        .find(|e| e.key == key && same_path(&e.path, path))
        .or_else(|| entries.iter().find(|e| e.key == key))
}

/// Merkt sich den Stand einer Datei; sie rückt in der Liste nach vorn.
pub fn store(entry: Entry) {
    with(|entries| {
        insert(entries, entry);
        save(entries);
    });
}

fn insert(entries: &mut Vec<Entry>, entry: Entry) {
    entries.retain(|e| e.key != entry.key && !same_path(&e.path, &entry.path));
    entries.insert(0, entry);
    entries.truncate(LIMIT);
}

pub const RECENT_LIMIT: usize = 10;

fn paths(entries: &[Entry]) -> Vec<String> {
    entries
        .iter()
        .filter(|e| !e.hidden && !e.path.is_empty())
        .take(RECENT_LIMIT)
        .map(|e| e.path.clone())
        .collect()
}

pub fn recent() -> Vec<String> {
    with(|entries| paths(entries))
}

// Nur aus dem Menü entfernen, damit Lesestand und Lesezeichen erhalten bleiben.
fn hide(entries: &mut [Entry], path: Option<&str>) {
    for entry in entries {
        if path.is_none_or(|p| same_path(&entry.path, p)) {
            entry.hidden = true;
        }
    }
}

pub fn forget_recent(path: Option<&str>) {
    with(|entries| {
        hide(entries, path);
        save(entries);
    });
}

/// Vergisst alle Dateien (wenn „merken“ ausgeschaltet wird).
pub fn clear() {
    with(Vec::clear);
    if let Some(path) = path() {
        if !crate::config::is_read_only() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Fügt ein Lesezeichen hinzu (neueste zuletzt). Eines an derselben Stelle wird ersetzt; sind
/// es mehr als [`BOOKMARK_LIMIT`], fällt das älteste weg.
pub fn add_bookmark(bookmarks: &mut Vec<Mark>, mark: Mark) {
    bookmarks.retain(|b| b.pos != mark.pos);
    bookmarks.push(mark);
    if bookmarks.len() > BOOKMARK_LIMIT {
        bookmarks.remove(0);
    }
}

/// Reihenfolge der Lesezeichen im Text (Nummern in `bookmarks`).
pub fn bookmark_order(bookmarks: &[Mark]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..bookmarks.len()).collect();
    order.sort_by_key(|&i| bookmarks[i].pos);
    order
}

/// Menüeintrag für ein Lesezeichen: der Text an der Stelle, `&` verdoppelt.
pub fn label(mark: &Mark) -> String {
    let text = mark
        .snippet
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let text = if text.is_empty() {
        format!("#{}", mark.pos)
    } else {
        format!("{text} …")
    };
    text.replace('&', "&&")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn entry(path: &str, key: &str, pos: u32) -> Entry {
        Entry {
            hidden: false,
            path: path.into(),
            key: key.into(),
            position: Mark {
                pos,
                snippet: String::new(),
            },
            bookmarks: Vec::new(),
        }
    }

    #[test]
    fn recent_paths_are_unique_newest_first_and_limited() {
        let mut entries = Vec::new();
        for i in 0..12 {
            insert(&mut entries, entry(&format!("book{i}"), &i.to_string(), i));
        }
        insert(&mut entries, entry("BOOK5", "5", 5));
        assert_eq!(
            paths(&entries),
            [
                "BOOK5", "book11", "book10", "book9", "book8", "book7", "book6", "book4", "book3",
                "book2"
            ]
        );
    }

    #[test]
    fn remove_one_or_all_recent_paths_preserves_progress() {
        let mut entries = vec![entry("A", "1", 42), entry("B", "2", 3)];
        hide(&mut entries, Some("a"));
        assert_eq!(paths(&parse(&serialize(&entries))), ["B"]);
        hide(&mut entries, None);
        assert!(paths(&entries).is_empty());
        assert_eq!(lookup(&entries, "A", "1").unwrap().position.pos, 42);
        insert(&mut entries, entry("A", "1", 42));
        assert_eq!(paths(&entries), ["A"]);
    }

    #[test]
    fn keeps_fifty_newest_files() {
        let mut entries = Vec::new();
        for i in 0..60 {
            insert(
                &mut entries,
                entry(&format!("C:\\Buch{i}.epub"), &format!("{i}-a"), i),
            );
        }
        assert_eq!(entries.len(), LIMIT);
        assert_eq!(entries[0].key, "59-a");
        // Dieselbe Datei rückt nach vorn statt doppelt zu stehen.
        insert(&mut entries, entry("c:\\buch20.EPUB", "20-a", 7));
        assert_eq!(entries[0].position.pos, 7);
        assert_eq!(entries.iter().filter(|e| e.key == "20-a").count(), 1);
    }

    #[test]
    fn finds_by_path_and_key_or_key_alone() {
        let entries = vec![
            entry("C:\\a.pdf", "1-x", 1),
            entry("C:\\b.pdf", "2-y", 2),
            entry("D:\\kopie\\b.pdf", "2-y", 3),
        ];
        assert_eq!(
            lookup(&entries, "d:\\KOPIE\\b.pdf", "2-y")
                .unwrap()
                .position
                .pos,
            3
        );
        assert_eq!(
            lookup(&entries, "E:\\verschoben.pdf", "2-y")
                .unwrap()
                .position
                .pos,
            2
        );
        // Geänderter Inhalt: neue Kennung, nichts gemerkt.
        assert!(lookup(&entries, "C:\\a.pdf", "1-z").is_none());
    }

    #[test]
    fn round_trips_json() {
        let entries = vec![
            Entry {
                path: "C:\\Daten\\\"Roman\".epub".into(),
                hidden: true,
                key: "123-00ff".into(),
                position: Mark {
                    pos: 42,
                    snippet: "Es war einmal".into(),
                },
                bookmarks: vec![
                    Mark {
                        pos: 7,
                        snippet: "Kapitel 2".into(),
                    },
                    Mark {
                        pos: 99,
                        snippet: String::new(),
                    },
                ],
            },
            entry("C:\\b.txt", "5-1", 0),
        ];
        assert_eq!(parse(&serialize(&entries)), entries);
        assert!(parse("kaputt").is_empty());
    }

    #[test]
    fn finds_shifted_places_again() {
        let before = wide("Titel\r\n\r\nErster Absatz.\r\nZweiter Absatz beginnt hier.");
        let pos = 25;
        let mark = Mark {
            pos,
            snippet: snippet(&before, pos),
        };
        assert_eq!(mark.snippet, "Zweiter Absatz beginnt hier.");
        assert_eq!(find_mark(&before, &mark), pos);
        // Nach dem Bereinigen steht der Absatz woanders.
        let after = wide("Titel\r\n\r\nErster Absatz. Zweiter Absatz beginnt hier.");
        assert_eq!(find_mark(&after, &mark), 24);
        // Nicht mehr da: die alte Position, höchstens das Textende.
        assert_eq!(locate(&wide("kurz"), 24, "Zweiter Absatz"), 4);
    }

    #[test]
    fn keys_change_with_content() {
        let dir = std::env::temp_dir();
        let file = dir.join("vorleser_lesestand_test.txt");
        std::fs::write(&file, "Inhalt eins").unwrap();
        let first = file_key(&file.to_string_lossy()).unwrap();
        assert_eq!(file_key(&file.to_string_lossy()).unwrap(), first);
        std::fs::write(&file, "Inhalt zwei").unwrap();
        let second = file_key(&file.to_string_lossy()).unwrap();
        let _ = std::fs::remove_file(&file);
        assert_ne!(first, second);
        assert!(first.starts_with("11-"));
    }

    #[test]
    fn adds_bookmarks() {
        let mark = |pos| Mark {
            pos,
            snippet: format!("Stelle {pos}"),
        };
        let mut bookmarks = Vec::new();
        for pos in [30, 10, 20] {
            add_bookmark(&mut bookmarks, mark(pos));
        }
        assert_eq!(bookmark_order(&bookmarks), vec![1, 2, 0]);
        // Dieselbe Stelle noch einmal: kein doppeltes Lesezeichen.
        add_bookmark(&mut bookmarks, mark(10));
        assert_eq!(
            bookmarks.iter().map(|b| b.pos).collect::<Vec<_>>(),
            vec![30, 20, 10]
        );
        for pos in 100..100 + BOOKMARK_LIMIT as u32 {
            add_bookmark(&mut bookmarks, mark(pos));
        }
        assert_eq!(bookmarks.len(), BOOKMARK_LIMIT);
        assert_eq!(bookmarks[0].pos, 100);
    }

    #[test]
    fn labels_bookmarks() {
        assert_eq!(
            label(&Mark {
                pos: 3,
                snippet: "Tom &  Jerry".into()
            }),
            "Tom && Jerry …"
        );
        assert_eq!(
            label(&Mark {
                pos: 3,
                snippet: String::new()
            }),
            "#3"
        );
    }
}
