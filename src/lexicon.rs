//! Gemeinsames Wörterbuch für Vorlesen und Diktat.
use crate::json::{self, Value};
use std::{
    io,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub schreibweise: String,
    pub aussprache: String,
    pub erkannt_als: Vec<String>,
}

impl Entry {
    pub fn new(word: &str, pronunciation: &str, variants: &str) -> Option<Self> {
        let word = word.trim();
        if word.is_empty() {
            return None;
        }
        Some(Self {
            schreibweise: word.into(),
            aussprache: pronunciation.trim().into(),
            erkannt_als: variants
                .split(';')
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(String::from)
                .collect(),
        })
    }
}

static WORDS: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

fn path() -> io::Result<PathBuf> {
    let base = std::env::var_os("APPDATA").ok_or_else(|| io::Error::other("APPDATA"))?;
    Ok(PathBuf::from(base)
        .join("Vorleser")
        .join("woerterbuch.json"))
}

fn parse(source: &str) -> Option<Vec<Entry>> {
    let Value::Array(items) = json::parse(source)? else {
        return None;
    };
    items
        .iter()
        .map(|item| {
            let word = item.get("schreibweise")?.as_str()?;
            let pronunciation = match item.get("aussprache") {
                None => "",
                Some(v) => v.as_str()?,
            };
            let variants = match item.get("erkannt_als") {
                None => String::new(),
                Some(v) => v
                    .as_array()?
                    .iter()
                    .map(Value::as_str)
                    .collect::<Option<Vec<_>>>()?
                    .join(";"),
            };
            Entry::new(word, pronunciation, &variants)
        })
        .collect()
}

fn read(file: &Path) -> Vec<Entry> {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|s| parse(&s))
        .unwrap_or_default()
}

fn write(file: &Path, words: &[Entry]) -> io::Result<()> {
    let rows = words
        .iter()
        .map(|e| {
            let variants = e
                .erkannt_als
                .iter()
                .map(|s| json::string(s))
                .collect::<Vec<_>>()
                .join(",");
            format!(
                r#"{{"schreibweise":{},"aussprache":{},"erkannt_als":[{}]}}"#,
                json::string(&e.schreibweise),
                json::string(&e.aussprache),
                variants
            )
        })
        .collect::<Vec<_>>()
        .join(",\n");
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temp = file.with_extension("json.tmp");
    std::fs::write(&temp, format!("[{rows}]"))?;
    std::fs::rename(temp, file)
}

pub fn load() {
    *WORDS.lock().unwrap() = path().map(|p| read(&p)).unwrap_or_default();
}

pub fn entries() -> Vec<Entry> {
    WORDS.lock().unwrap().clone()
}
pub fn spellings() -> Vec<String> {
    WORDS
        .lock()
        .unwrap()
        .iter()
        .map(|e| e.schreibweise.clone())
        .collect()
}

pub fn save(words: Vec<Entry>) -> io::Result<()> {
    if !crate::config::is_read_only() {
        write(&path()?, &words)?;
    }
    *WORDS.lock().unwrap() = words;
    Ok(())
}

/// Ein ersetzter Abschnitt: Position im gesprochenen Text und im Original (UTF-16-Einheiten).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Span {
    out_start: u32,
    out_end: u32,
    in_start: u32,
    in_end: u32,
}

/// Text für die Stimme: Schreibweisen aus dem Wörterbuch sind durch ihre Aussprache ersetzt.
/// Positionen im gesprochenen Text lassen sich auf den Originaltext zurückrechnen, damit die
/// Markierung beim Mitlesen nicht verrutscht.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Spoken {
    pub text: String,
    spans: Vec<Span>,
}

impl Spoken {
    /// Rechnet einen Bereich (Start, Länge) im gesprochenen Text auf den Originaltext um.
    /// Ein Bereich, der einen ersetzten Abschnitt berührt, umfasst im Original das ganze Wort.
    pub fn original_range(&self, start: u32, len: u32) -> (u32, u32) {
        if self.spans.is_empty() {
            return (start, len);
        }
        let first = self.map_start(start);
        let last = self.map_end(start.saturating_add(len)).max(first);
        (first, last - first)
    }

    fn map_start(&self, pos: u32) -> u32 {
        let mut delta = 0i64;
        for span in &self.spans {
            if pos < span.out_start {
                break;
            }
            if pos < span.out_end {
                return span.in_start;
            }
            delta = i64::from(span.in_end) - i64::from(span.out_end);
        }
        (i64::from(pos) + delta).max(0) as u32
    }

    fn map_end(&self, pos: u32) -> u32 {
        let mut delta = 0i64;
        for span in &self.spans {
            if pos <= span.out_start {
                break;
            }
            if pos <= span.out_end {
                return span.in_end;
            }
            delta = i64::from(span.in_end) - i64::from(span.out_end);
        }
        (i64::from(pos) + delta).max(0) as u32
    }
}

/// Ersetzt Schreibweisen mit Aussprache aus `entries` im Text, nur als ganze Wörter und mit
/// Beachtung der Groß-/Kleinschreibung; der längste Eintrag gewinnt.
pub fn pronounce_with(text: &str, entries: &[Entry]) -> Spoken {
    let mut rules: Vec<(Vec<char>, &str)> = entries
        .iter()
        .filter(|e| !e.aussprache.is_empty() && e.aussprache != e.schreibweise)
        .map(|e| (e.schreibweise.chars().collect(), e.aussprache.as_str()))
        .collect();
    if rules.is_empty() {
        return Spoken {
            text: text.to_string(),
            spans: Vec::new(),
        };
    }
    rules.sort_by_key(|(word, _)| std::cmp::Reverse(word.len()));
    let chars: Vec<char> = text.chars().collect();
    let word_char = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::with_capacity(text.len());
    let mut spans = Vec::new();
    let (mut in_pos, mut out_pos) = (0u32, 0u32);
    let mut i = 0;
    while i < chars.len() {
        let hit = rules.iter().find(|(word, _)| {
            let end = i + word.len();
            end <= chars.len()
                && chars[i..end] == word[..]
                && !(word_char(word[0]) && i > 0 && word_char(chars[i - 1]))
                && !(word_char(word[word.len() - 1])
                    && chars.get(end).is_some_and(|c| word_char(*c)))
        });
        if let Some((word, sound)) = hit {
            let in_len: u32 = word.iter().map(|c| c.len_utf16() as u32).sum();
            let out_len = sound.encode_utf16().count() as u32;
            spans.push(Span {
                out_start: out_pos,
                out_end: out_pos + out_len,
                in_start: in_pos,
                in_end: in_pos + in_len,
            });
            out.push_str(sound);
            in_pos += in_len;
            out_pos += out_len;
            i += word.len();
        } else {
            out.push(chars[i]);
            in_pos += chars[i].len_utf16() as u32;
            out_pos += chars[i].len_utf16() as u32;
            i += 1;
        }
    }
    Spoken { text: out, spans }
}

/// Wie `pronounce_with`, mit dem gespeicherten Wörterbuch.
pub fn pronounce(text: &str) -> Spoken {
    pronounce_with(text, &entries())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fields() {
        assert_eq!(Entry::new("   ", "x", "y"), None);
        let e = Entry::new(" Beubl ", " ", " Beutel; ; Bäubl;").unwrap();
        assert_eq!(e.schreibweise, "Beubl");
        assert!(e.aussprache.is_empty());
        assert_eq!(e.erkannt_als, ["Beutel", "Bäubl"]);
        assert!(parse(r#"[{"schreibweise":"Name"}]"#).unwrap()[0]
            .erkannt_als
            .is_empty());
    }
    fn sound(word: &str, sound: &str) -> Entry {
        Entry::new(word, sound, "").unwrap()
    }
    #[test]
    fn whole_words_only() {
        let e = [sound("GPO", "Ge Pe O"), sound("z. B.", "zum Beispiel")];
        let s = pronounce_with("Die GPO, GPOs und xGPO; z. B. heute", &e);
        assert_eq!(s.text, "Die Ge Pe O, GPOs und xGPO; zum Beispiel heute");
        assert_eq!(pronounce_with("gpo", &e).text, "gpo");
        assert_eq!(pronounce_with("Text", &[]).text, "Text");
        // Eintrag ohne Aussprache bleibt unberührt.
        assert_eq!(pronounce_with("GPO", &[sound("GPO", "")]).text, "GPO");
    }
    #[test]
    fn longest_entry_wins() {
        let e = [
            sound("Fürstenfeldbruck", "A"),
            sound("Fürstenfeldbruck Land", "B"),
        ];
        assert_eq!(pronounce_with("Fürstenfeldbruck Land!", &e).text, "B!");
    }
    #[test]
    fn marking_maps_back() {
        let e = [sound("GPO", "Ge Pe O"), sound("Beubl", "Boi")];
        let original = "Ä GPO 😀 Beubl ok";
        let s = pronounce_with(original, &e);
        assert_eq!(s.text, "Ä Ge Pe O 😀 Boi ok");
        let units = |t: &str| t.encode_utf16().collect::<Vec<u16>>();
        let (o, sp) = (units(original), units(&s.text));
        let word_at = |text: &Vec<u16>, (a, l): (u32, u32)| {
            String::from_utf16(&text[a as usize..(a + l) as usize]).unwrap()
        };
        // Jedes gesprochene Wort ergibt im Original dasselbe Wort bzw. das ersetzte Wort.
        for (spoken, expected) in [
            ((0, 1), "Ä"),
            ((2, 7), "GPO"),
            ((2, 2), "GPO"),
            ((7, 2), "GPO"),
            ((10, 2), "😀"),
            ((13, 3), "Beubl"),
            ((17, 2), "ok"),
        ] {
            assert_eq!(
                word_at(&o, s.original_range(spoken.0, spoken.1)),
                expected,
                "{spoken:?} in {:?}",
                word_at(&sp, spoken)
            );
        }
    }
    #[test]
    fn file_roundtrip() {
        let file = std::env::temp_dir().join(format!("hedgie-lexicon-{}.json", std::process::id()));
        std::fs::write(&file, "[{").unwrap();
        assert!(read(&file).is_empty());
        let mut words = vec![
            Entry::new("Beubl", "Boi bl", "Beutel; Bäubl").unwrap(),
            Entry::new("A", "B", "").unwrap(),
        ];
        write(&file, &words).unwrap();
        assert_eq!(read(&file), words);
        words[0].aussprache = "au \"ß\"".into();
        words.remove(1);
        write(&file, &words).unwrap();
        assert_eq!(read(&file), words);
        write(&file, &[]).unwrap();
        assert!(read(&file).is_empty());
        std::fs::remove_file(file).unwrap();
    }
}
