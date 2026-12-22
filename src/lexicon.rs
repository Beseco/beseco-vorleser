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
