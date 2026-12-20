//! Liest den Text aus Dateien: TXT, Word (DOCX), OpenDocument (ODT), RTF, EPUB, HTML,
//! PDF und Bilder. PDF und Bilder laufen über die Texterkennung von Windows ([`crate::ocr`]),
//! dadurch gehen auch gescannte Dokumente.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::i18n::t;
use crate::pdf::{Line, OutlineItem};

/// Kopf- und Fußzeilen (wiederkehrende Zeilen, Seitenzahlen) in PDFs weglassen.
pub static SKIP_PAGE_EDGES: AtomicBool = AtomicBool::new(true);
use crate::zip::Zip;

/// Kapitelanfang im Text.
#[derive(Clone, Debug, PartialEq)]
pub struct Chapter {
    pub title: String,
    /// 1 = oberste Ebene (Überschrift 1, h1, …), höchstens 3.
    pub level: u8,
    /// Byte-Position im Text: das erste Zeichen der Überschrift.
    pub at: usize,
}

/// Überschrift im Text, nur für die Darstellung im Lesefenster (größer und fett).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heading {
    /// Byte-Positionen im Text: erstes Zeichen und Ende der Überschrift.
    pub at: usize,
    pub end: usize,
    /// 1–3 wie bei [`Chapter`].
    pub level: u8,
}

/// Text einer Datei mit ihren Kapitelanfängen (leer, wenn die Datei keine erkennen lässt).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extracted {
    pub text: String,
    pub chapters: Vec<Chapter>,
    /// Überschriften für die Darstellung, aufsteigend.
    pub headings: Vec<Heading>,
}

impl Extracted {
    fn plain(text: String) -> Extracted {
        Extracted {
            text,
            ..Default::default()
        }
    }
}

// Beim Umwandeln stehen Kapitelanfänge zunächst als Zeichen aus dem privaten Bereich von
// Unicode im Text: `MARK` am Anfang, `END` am Ende der Überschrift. [`finish`] nimmt sie wieder
// heraus und merkt sich die Stellen; so stimmen die Positionen auch nach dem Aufräumen des Textes.
const MARK: char = '\u{E000}';
const END: char = '\u{E001}';
const MARK_STR: &str = "\u{E000}";
const END_LINE: &str = "\u{E001}\n";
// Überschriften, die kein Kapitel sind (in E-Books mit Inhaltsverzeichnis), nur für die
// Darstellung: `HEAD[0..3]` am Anfang je nach Ebene, `HEAD_END` am Ende.
const HEAD: [char; 3] = ['\u{E002}', '\u{E003}', '\u{E004}'];
const HEAD_END: char = '\u{E005}';
const HEAD_STR: [&str; 3] = ["\u{E002}", "\u{E003}", "\u{E004}"];
const MARK_HEAD_STR: [&str; 3] = ["\u{E000}\u{E002}", "\u{E000}\u{E003}", "\u{E000}\u{E004}"];
const HEAD_END_LINE: &str = "\u{E005}\n";

/// Zu jedem `MARK` im Text, in derselben Reihenfolge: Titel (sonst der Text bis `END` bzw. bis
/// zum Zeilenende) und Ebene.
#[derive(Clone, Debug)]
struct Head {
    title: Option<String>,
    level: u8,
}

impl Head {
    fn level(level: u8) -> Head {
        Head { title: None, level }
    }
}

/// Dateiendungen, die Vorleser öffnen kann.
pub const EXTENSIONS: [&str; 17] = [
    "txt", "md", "csv", "docx", "odt", "rtf", "epub", "html", "htm", "xhtml", "pdf", "png", "jpg",
    "jpeg", "bmp", "tif", "tiff",
];
const IMAGES: [&str; 7] = ["png", "jpg", "jpeg", "bmp", "tif", "tiff", "gif"];

pub fn is_supported(path: &str) -> bool {
    let ext = extension(path);
    EXTENSIONS.contains(&ext.as_str()) || IMAGES.contains(&ext.as_str())
}

fn extension(path: &str) -> String {
    Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Liest den Text einer Datei und erkennt Kapitel (EPUB: Inhaltsverzeichnis, DOCX/ODT:
/// Überschriften, HTML: h1–h3, PDF: Lesezeichen). `progress` erhält bei PDFs Seite und
/// Seitenzahl und bricht mit `false` ab. Blockiert; für einen Hintergrund-Thread mit
/// [`crate::ocr::init_thread`].
pub fn extract(path: &str, progress: impl FnMut(u32, u32) -> bool) -> Result<Extracted, String> {
    let ext = extension(path);
    let read = || std::fs::read(path).map_err(|_| t("app.file_unreadable").to_string());
    let document = match ext.as_str() {
        "pdf" => {
            let (mut pages, outline) = pdf_pages(path, progress)?;
            if SKIP_PAGE_EDGES.load(Ordering::Relaxed) {
                strip_edges(&mut pages);
            }
            pdf_document(pages, &outline)
        }
        e if IMAGES.contains(&e) => Extracted::plain(tidy(&crate::ocr::image_file(path)?)),
        "docx" => docx(&read()?)?,
        "odt" => odt(&read()?)?,
        "epub" => epub(&read()?)?,
        "rtf" => Extracted::plain(rtf(&decode(&read()?))),
        "html" | "htm" | "xhtml" => html_document(&decode(&read()?)),
        "doc" => return Err(t("err.old_word").to_string()),
        _ => Extracted::plain(decode(&read()?)),
    };
    if document.text.trim().is_empty() {
        return Err(t("err.no_text_in_file").to_string());
    }
    Ok(document)
}

/// Text aus Bytes: UTF-8 oder UTF-16 mit Kennung, sonst UTF-8, sonst Windows-1252.
pub fn decode(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => bytes.iter().map(|&b| windows_1252(b)).collect(),
    }
}

/// Seiten einer PDF als Zeilen: aus der Textebene, wo es eine gibt, sonst per Texterkennung
/// (Scans). Dazu das Inhaltsverzeichnis der Datei. `progress` erhält Seite und Seitenzahl der
/// Texterkennung.
pub fn pdf_pages(
    path: &str,
    progress: impl FnMut(u32, u32) -> bool,
) -> Result<(Vec<Vec<Line>>, Vec<OutlineItem>), String> {
    let data = std::fs::read(path).map_err(|_| t("app.file_unreadable").to_string())?;
    let (parsed, outline) = match crate::pdf::extract_with_outline(&data) {
        Some((pages, outline)) => (Some(pages), outline),
        None => (None, Vec::new()),
    };
    let missing: Option<Vec<u32>> = parsed.as_ref().map(|pages| {
        pages
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.readable)
            .map(|(i, _)| i as u32)
            .collect()
    });
    let mut pages: Vec<Vec<Line>> = parsed
        .map(|pages| pages.into_iter().map(|p| p.lines).collect())
        .unwrap_or_default();
    if missing.as_ref().is_some_and(|m| m.is_empty()) {
        return Ok((pages, outline));
    }
    let recognized = crate::ocr::pdf_pages(path, missing.as_deref(), progress)?;
    for (index, text) in recognized {
        // Ohne Lage auf der Seite: die Reihenfolge der Zeilen steht für die Höhe.
        let rows: Vec<&str> = text.lines().collect();
        let lines = rows
            .iter()
            .enumerate()
            .map(|(i, row)| Line {
                text: row.trim().to_string(),
                top: i as f32 / rows.len().max(2).saturating_sub(1) as f32,
            })
            .collect();
        let index = index as usize;
        if index < pages.len() {
            pages[index] = lines;
        } else {
            pages.push(lines);
        }
    }
    Ok((pages, outline))
}

/// Vergleichsform einer Zeile: klein, Ziffern als „#“, Leerraum zusammengefasst.
fn edge_key(text: &str) -> String {
    let mut out = String::new();
    let mut last_digit = false;
    for ch in text.trim().to_lowercase().chars() {
        if ch.is_ascii_digit() {
            if !last_digit {
                out.push('#');
            }
            last_digit = true;
            continue;
        }
        last_digit = false;
        if ch.is_whitespace() {
            if !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(ch);
        }
    }
    out.trim().to_string()
}

/// Eine Seitenzahl wie „7“, „- 7 -“, „Seite 7 von 12“, „Page 7 of 12“, „7/12“.
fn is_page_number(text: &str) -> bool {
    let key = edge_key(text);
    let core: String = key
        .chars()
        .filter(|c| {
            !matches!(
                c,
                '-' | '–' | '—' | '|' | '·' | '.' | '(' | ')' | '[' | ']' | ' '
            )
        })
        .collect();
    matches!(
        core.as_str(),
        "#" | "seite#" | "seite#von#" | "page#" | "page#of#" | "#/#" | "s#" | "#von#" | "#of#"
    )
}

/// Lässt Kopf- und Fußzeilen weg: Zeilen ganz oben oder unten, die auf vielen Seiten (bis auf
/// Ziffern) gleich wiederkehren, und Seitenzahlen. Liefert die Zahl der entfernten Zeilen.
pub fn strip_edges(pages: &mut [Vec<Line>]) -> usize {
    let in_edge = |line: &Line| !line.text.is_empty() && (line.top < 0.12 || line.top > 0.9);
    // Echte Kopf- und Fußzeilen stehen auf jeder Seite an derselben Stelle.
    let key = |line: &Line| format!("{}@{}", edge_key(&line.text), (line.top * 50.0).round());
    let mut seen: HashMap<String, usize> = HashMap::new();
    for page in pages.iter() {
        let mut keys: Vec<String> = page.iter().filter(|l| in_edge(l)).map(key).collect();
        keys.sort();
        keys.dedup();
        for key in keys {
            *seen.entry(key).or_default() += 1;
        }
    }
    let needed = match pages.len() {
        0 | 1 => usize::MAX,
        2 => 2,
        n => (n * 2 / 5).max(2),
    };
    let mut removed = 0;
    for page in pages.iter_mut() {
        let before = page.len();
        page.retain(|line| {
            !(in_edge(line)
                && (seen.get(&key(line)).is_some_and(|n| *n >= needed)
                    || is_page_number(&line.text)))
        });
        removed += before - page.len();
        // Leere Zeilen am Rand der Seite fallen mit weg.
        while page.first().is_some_and(|l| l.text.is_empty()) {
            page.remove(0);
        }
        while page.last().is_some_and(|l| l.text.is_empty()) {
            page.pop();
        }
    }
    removed
}

/// Ränder jeder Seite für die KI: die ersten und letzten `count` Zeilen.
pub fn page_edges(pages: &[Vec<Line>], count: usize) -> Vec<(Vec<String>, Vec<String>)> {
    pages
        .iter()
        .map(|page| {
            // Nach der Lage auf der Seite, nicht nach der Reihenfolge im Inhalt (manche Programme
            // schreiben Kopf- und Fußzeilen zuletzt).
            let mut filled: Vec<&Line> = page.iter().filter(|l| !l.text.is_empty()).collect();
            filled.sort_by(|a, b| a.top.total_cmp(&b.top));
            let head = filled.iter().take(count).map(|l| l.text.clone()).collect();
            let tail = filled
                .iter()
                .rev()
                .take(count)
                .rev()
                .map(|l| l.text.clone())
                .collect();
            (head, tail)
        })
        .collect()
}

/// Entfernt Zeilen, die die KI als Kopf- oder Fußzeile erkannt hat. Zur Sicherheit nur am Rand
/// der Seiten und nur, wenn die Zeile ganz außen steht oder sich auf mehreren Seiten
/// wiederholt (so bleiben Titel und Kapitelüberschriften erhalten, die die KI verwechselt).
pub fn remove_lines(pages: &mut [Vec<Line>], lines: &[String], count: usize) -> usize {
    let keys: Vec<String> = lines
        .iter()
        .map(|l| edge_key(l))
        .filter(|k| !k.is_empty())
        .collect();
    // Ränder einer Seite (nach der Lage) und die beiden äußersten Zeilen.
    let edges_of = |page: &Vec<Line>| -> (Vec<usize>, [Option<usize>; 2]) {
        let mut filled: Vec<usize> = page
            .iter()
            .enumerate()
            .filter(|(_, l)| !l.text.is_empty())
            .map(|(i, _)| i)
            .collect();
        filled.sort_by(|a, b| page[*a].top.total_cmp(&page[*b].top));
        let edge = filled
            .iter()
            .take(count)
            .chain(filled.iter().rev().take(count))
            .copied()
            .collect();
        (edge, [filled.first().copied(), filled.last().copied()])
    };
    let mut repeats: HashMap<String, usize> = HashMap::new();
    for page in pages.iter() {
        let mut seen: Vec<String> = edges_of(page)
            .0
            .iter()
            .map(|i| edge_key(&page[*i].text))
            .collect();
        seen.sort();
        seen.dedup();
        for key in seen {
            *repeats.entry(key).or_default() += 1;
        }
    }
    let mut removed = 0;
    for page in pages.iter_mut() {
        let (edge, outermost) = edges_of(page);
        let mut drop: Vec<usize> = edge
            .iter()
            .copied()
            .filter(|i| {
                let key = edge_key(&page[*i].text);
                keys.contains(&key)
                    && (outermost.contains(&Some(*i)) || repeats.get(&key).is_some_and(|n| *n >= 2))
            })
            .collect();
        drop.sort_unstable();
        drop.dedup();
        for i in drop.into_iter().rev() {
            page.remove(i);
            removed += 1;
        }
    }
    removed
}

/// Setzt die Seiten zu Text zusammen.
#[cfg_attr(not(test), allow(dead_code))]
pub fn join_pages(pages: &[Vec<Line>]) -> String {
    tidy(&join_raw(pages))
}

fn join_raw(pages: &[Vec<Line>]) -> String {
    let mut text = String::new();
    for page in pages {
        for line in page {
            text.push_str(&line.text);
            text.push('\n');
        }
        // Absätze gehen oft über die Seite weiter; die Bereinigung fügt Zeilen ohnehin zusammen.
        text.push('\n');
    }
    text
}

/// Vergleichsform für Überschriften: nur Buchstaben und Ziffern, klein.
fn heading_key(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Setzt die Seiten einer PDF zu Text zusammen; die Einträge des Inhaltsverzeichnisses werden
/// zu Kapiteln. Ein Kapitel beginnt an der Zeile seiner Seite, die mit dem Titel beginnt, sonst
/// am Anfang der Seite.
pub fn pdf_document(mut pages: Vec<Vec<Line>>, outline: &[OutlineItem]) -> Extracted {
    for line in pages.iter_mut().flatten() {
        if line.text.contains(is_marker) {
            line.text = line.text.replace(is_marker, "");
        }
    }
    let mut heads = Vec::new();
    // Je Seite die Zeilen, vor die eine Marke kommt (in der Reihenfolge des Verzeichnisses).
    let mut marks: Vec<(usize, usize, Head)> = Vec::new();
    for item in outline {
        let Some(page) = item.page.and_then(|p| pages.get(p).map(|lines| (p, lines))) else {
            continue;
        };
        let (index, lines) = page;
        let title = heading_key(&item.title);
        let matching = lines.iter().position(|line| {
            let key = heading_key(&line.text);
            !key.is_empty()
                && !title.is_empty()
                && (key.starts_with(&title)
                    || (title.starts_with(&key) && key.len() * 2 >= title.len()))
        });
        let Some(line) = matching.or_else(|| lines.iter().position(|l| !l.text.trim().is_empty()))
        else {
            continue;
        };
        marks.push((
            index,
            line,
            Head {
                title: Some(item.title.clone()),
                level: item.level,
            },
        ));
    }
    // Im Text stehen die Marken nach Seite und Zeile; die Titel müssen in derselben Reihenfolge stehen.
    marks.sort_by_key(|(page, line, _)| (*page, *line));
    for (page, line, head) in marks {
        pages[page][line].text.insert(0, MARK);
        heads.push(head);
    }
    finish(&join_raw(&pages), &heads)
}

pub(crate) fn windows_1252(byte: u8) -> char {
    // 0x80–0x9F weichen von Latin-1 ab (u. a. €, Anführungszeichen, Gedankenstrich).
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    match byte {
        0x80..=0x9F => HIGH[(byte - 0x80) as usize],
        _ => byte as char,
    }
}

/// Ersetzt die Zeichen-Entitäten von XML und HTML.
fn entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // Byteweise suchen: Die Grenze von 12 Bytes kann mitten in einem Zeichen wie „»“ liegen.
        let Some(end) = rest.as_bytes()[..rest.len().min(12)]
            .iter()
            .position(|&b| b == b';')
        else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let decoded = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            "shy" => Some('\u{ad}'),
            "ndash" => Some('–'),
            "mdash" => Some('—'),
            "hellip" => Some('…'),
            "auml" => Some('ä'),
            "ouml" => Some('ö'),
            "uuml" => Some('ü'),
            "Auml" => Some('Ä'),
            "Ouml" => Some('Ö'),
            "Uuml" => Some('Ü'),
            "szlig" => Some('ß'),
            "euro" => Some('€'),
            "bdquo" => Some('„'),
            "ldquo" => Some('“'),
            "rdquo" => Some('”'),
            "lsquo" => Some('‘'),
            "rsquo" => Some('’'),
            "laquo" => Some('«'),
            "raquo" => Some('»'),
            _ => name
                .strip_prefix("#x")
                .or_else(|| name.strip_prefix("#X"))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| name.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn is_marker(c: char) -> bool {
    ('\u{E000}'..='\u{E005}').contains(&c)
}

/// Geht die Tags eines XML-Dokuments durch. `on_tag` erhält den Namen (mit `/` vorn bei
/// schließenden Tags) und den ganzen Tag mit Attributen und gibt zurück, was an dieser Stelle in
/// den Text kommt.
fn walk_xml(
    xml: &str,
    mut on_tag: impl FnMut(&str, &str) -> Option<&'static str>,
    text_inside: impl Fn(&[String]) -> bool,
) -> String {
    let mut out = String::new();
    let mut stack: Vec<String> = Vec::new();
    let mut rest = xml;
    while let Some(open) = rest.find('<') {
        if text_inside(&stack) {
            let piece = entities(&rest[..open]);
            // Die Zeichen für Kapitelanfänge dürfen nur von hier kommen.
            if piece.contains(is_marker) {
                out.push_str(&piece.replace(is_marker, ""));
            } else {
                out.push_str(&piece);
            }
        }
        rest = &rest[open..];
        let Some(close) = rest.find('>') else { break };
        let tag = &rest[1..close];
        rest = &rest[close + 1..];
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        let self_closing = tag.ends_with('/');
        let name = tag
            .trim_end_matches('/')
            .split_whitespace()
            .next()
            .unwrap_or("");
        if let Some(name) = name.strip_prefix('/') {
            if let Some(i) = stack.iter().rposition(|n| n == name) {
                stack.truncate(i);
            }
            if let Some(insert) = on_tag(&format!("/{name}"), tag) {
                out.push_str(insert);
            }
        } else {
            if let Some(insert) = on_tag(name, tag) {
                out.push_str(insert);
            }
            if !self_closing {
                stack.push(name.to_string());
            }
        }
    }
    out
}

/// Fasst mehr als eine Leerzeile zusammen und entfernt Leerraum am Zeilenende.
fn tidy(text: &str) -> String {
    tidy_mapped(text, &mut [])
}

/// Wie [`tidy`]; rechnet dabei Byte-Positionen um, die jeweils auf einem sichtbaren Zeichen
/// stehen.
fn tidy_mapped(text: &str, positions: &mut [usize]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    // Je übernommener Zeile: Anfang in `text`, Anfang in `out`, Länge.
    let mut map: Vec<(usize, usize, usize)> = Vec::new();
    let mut start = 0;
    for raw in text.split('\n') {
        let line_start = start;
        start += raw.len() + 1;
        let line = raw.trim_end();
        if line.trim().is_empty() {
            blank += 1;
            // Leerzeilen am Anfang fallen weg, sonst höchstens eine hintereinander.
            if blank > 1 || out.is_empty() {
                continue;
            }
            out.push('\n');
            continue;
        }
        blank = 0;
        let skip = if out.is_empty() {
            line.len() - line.trim_start().len()
        } else {
            0
        };
        map.push((line_start + skip, out.len(), line.len() - skip));
        out.push_str(&line[skip..]);
        out.push('\n');
    }
    out.truncate(out.trim_end().len());
    for pos in positions.iter_mut() {
        *pos = match map.iter().rev().find(|(input, _, _)| *input <= *pos) {
            Some((input, output, len)) => output + (*pos - input).min(*len),
            None => 0,
        };
    }
    out
}

/// Nimmt die Kapitelmarken aus dem Text, räumt ihn auf wie [`tidy`] und liefert die Kapitel.
/// `heads` gehört der Reihe nach zu den `MARK`-Zeichen im Text.
fn finish(text: &str, heads: &[Head]) -> Extracted {
    let mut clean = String::with_capacity(text.len());
    // Je Marke: Anfang im bereinigten Text und, falls es ein `END` gibt, das Ende der Überschrift.
    let mut found: Vec<(usize, Option<usize>)> = Vec::new();
    let mut open: Option<usize> = None;
    // Überschriften nur für die Darstellung: Anfang, Ende, Ebene.
    let mut shown: Vec<(usize, usize, u8)> = Vec::new();
    let mut open_head: Option<(usize, u8)> = None;
    for ch in text.chars() {
        match ch {
            MARK => {
                found.push((clean.len(), None));
                open = Some(found.len() - 1);
            }
            END => {
                if let Some(i) = open.take() {
                    found[i].1 = Some(clean.len());
                }
            }
            HEAD_END => {
                if let Some((start, level)) = open_head.take() {
                    shown.push((start, clean.len(), level));
                }
            }
            c if HEAD.contains(&c) => {
                let level = HEAD.iter().position(|h| *h == c).unwrap_or(0) as u8 + 1;
                open_head = Some((clean.len(), level));
            }
            c => clean.push(c),
        }
    }
    let mut chapters = Vec::new();
    let mut positions = Vec::new();
    for ((start, end), head) in found.into_iter().zip(heads) {
        // Das Kapitel beginnt beim ersten sichtbaren Zeichen nach der Marke.
        let Some(at) = clean[start..]
            .find(|c: char| !c.is_whitespace())
            .map(|i| start + i)
        else {
            continue;
        };
        let line_end = clean[at..].find('\n').map_or(clean.len(), |i| at + i);
        let title = match &head.title {
            Some(title) => title.clone(),
            None => clean[at..end.unwrap_or(line_end).max(at)].to_string(),
        };
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if title.is_empty() {
            continue;
        }
        // Als Überschrift dargestellt wird ein Kapitel mit Ende (Überschrift im Dokument) oder
        // eines, dessen Zeile nur aus dem Titel besteht.
        let line = &clean[at..line_end];
        let heading_end = match end {
            Some(end) => Some(end.max(at)),
            None => {
                (line.len() <= 200 && heading_key(line) == heading_key(&title)).then_some(line_end)
            }
        };
        if let Some(end) = heading_end {
            shown.push((at, end, head.level.clamp(1, 3)));
        }
        chapters.push(Chapter {
            title,
            level: head.level.clamp(1, 3),
            at,
        });
        positions.push(at);
    }
    // Leerraum am Rand der Überschriften gehört nicht dazu; leere fallen weg.
    let mut headings: Vec<(usize, usize, u8)> = shown
        .into_iter()
        .filter_map(|(start, end, level)| {
            let part = &clean[start..end];
            let at = start + part.find(|c: char| !c.is_whitespace())?;
            let end = start + part.trim_end().len();
            Some((at, end, level))
        })
        .collect();
    headings.sort_by_key(|h| h.0);
    headings.dedup_by(|later, earlier| later.0 < earlier.1.max(earlier.0 + 1));
    let count = positions.len();
    positions.extend(headings.iter().flat_map(|h| [h.0, h.1]));
    let text = tidy_mapped(&clean, &mut positions);
    for (chapter, at) in chapters.iter_mut().zip(&positions) {
        chapter.at = *at;
    }
    let headings = headings
        .iter()
        .zip(positions[count..].chunks(2))
        .map(|(h, pos)| Heading {
            at: pos[0],
            end: pos[1].max(pos[0]),
            level: h.2,
        })
        .collect();
    // Mehrere Kapitel an derselben Stelle (Inhaltsverzeichnis und Überschrift): das erste gilt.
    chapters.dedup_by(|later, earlier| later.at == earlier.at);
    Extracted {
        text,
        chapters,
        headings,
    }
}

/// Ebene einer Überschrift (1–3) aus dem Namen oder der Kennung einer Word-Formatvorlage:
/// „heading 1“, „Heading1“, „Überschrift 1“ („berschrift1“ in deutschen Dateien).
fn heading_style_level(name: &str) -> Option<u8> {
    let key: String = name
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    let digits = key
        .strip_prefix("heading")
        .or_else(|| key.strip_prefix("überschrift"))
        .or_else(|| key.strip_prefix("berschrift"))?;
    match digits.parse::<u8>() {
        Ok(level @ 1..=3) => Some(level),
        _ => None,
    }
}

/// Formatvorlagen einer DOCX, die Überschriften der Ebenen 1–3 sind (Kennung → Ebene): nach dem
/// Namen („heading 1“) oder der Gliederungsebene der Vorlage.
fn docx_heading_styles(styles: &str) -> HashMap<String, u8> {
    let mut out = HashMap::new();
    for block in styles.split("<w:style ").skip(1) {
        let block = &block[..block.find("</w:style>").unwrap_or(block.len())];
        let head = &block[..block.find('>').unwrap_or(block.len())];
        let Some(id) = attribute(head, "w:styleId") else {
            continue;
        };
        let name = block
            .find("<w:name ")
            .and_then(|i| attribute(&block[i..], "w:val"));
        let outline = block
            .find("<w:outlineLvl ")
            .and_then(|i| attribute(&block[i..], "w:val"))
            .and_then(|v| v.parse::<u8>().ok());
        let level = name
            .and_then(heading_style_level)
            .or_else(|| outline.filter(|l| *l < 3).map(|l| l + 1));
        if let Some(level) = level {
            out.insert(id.to_string(), level);
        }
    }
    out
}

fn docx(data: &[u8]) -> Result<Extracted, String> {
    let zip = Zip::open(data).ok_or_else(|| t("app.file_unreadable").to_string())?;
    let xml = zip
        .read_text("word/document.xml")
        .ok_or_else(|| t("app.file_unreadable").to_string())?;
    let styles = zip
        .read_text("word/styles.xml")
        .map(|s| docx_heading_styles(&s))
        .unwrap_or_default();
    let mut heads = Vec::new();
    // Ist der laufende Absatz eine Überschrift (Marke schon gesetzt)?
    let mut heading = false;
    let text = walk_xml(
        &xml,
        |tag, full| match tag {
            "w:p" => {
                heading = false;
                None
            }
            "/w:p" => Some(if std::mem::take(&mut heading) {
                END_LINE
            } else {
                "\n"
            }),
            "w:pStyle" | "w:outlineLvl" if !heading => {
                let value = attribute(full, "w:val")?;
                let level = if tag == "w:pStyle" {
                    styles
                        .get(value)
                        .copied()
                        .or_else(|| heading_style_level(value))?
                } else {
                    value.parse::<u8>().ok().filter(|l| *l < 3)? + 1
                };
                heading = true;
                heads.push(Head::level(level));
                Some(MARK_STR)
            }
            "w:tab" => Some("\t"),
            "w:br" | "w:cr" => Some("\n"),
            _ => None,
        },
        |stack| stack.last().is_some_and(|t| t == "w:t"),
    );
    Ok(finish(&text, &heads))
}

fn odt(data: &[u8]) -> Result<Extracted, String> {
    let zip = Zip::open(data).ok_or_else(|| t("app.file_unreadable").to_string())?;
    let xml = zip
        .read_text("content.xml")
        .ok_or_else(|| t("app.file_unreadable").to_string())?;
    let mut heads = Vec::new();
    let mut heading = false;
    let text = walk_xml(
        &xml,
        |tag, full| match tag {
            "text:h" => {
                let level = attribute(full, "text:outline-level")
                    .and_then(|l| l.parse::<u8>().ok())
                    .unwrap_or(1);
                heading = (1..=3).contains(&level);
                if heading {
                    heads.push(Head::level(level));
                    Some(MARK_STR)
                } else {
                    None
                }
            }
            "/text:h" => Some(if std::mem::take(&mut heading) {
                END_LINE
            } else {
                "\n"
            }),
            "/text:p" => Some("\n"),
            "text:s" => Some(" "),
            "text:tab" => Some("\t"),
            "text:line-break" => Some("\n"),
            _ => None,
        },
        |stack| stack.iter().any(|t| t == "text:p" || t == "text:h"),
    );
    Ok(finish(&text, &heads))
}

fn attribute<'x>(tag: &'x str, name: &str) -> Option<&'x str> {
    let at = tag.find(&format!("{name}=\""))? + name.len() + 2;
    Some(&tag[at..at + tag[at..].find('"')?])
}

/// Löst einen Pfad relativ zum Ordner der OPF-Datei auf (ohne `..`-Tricks über das Archiv hinaus).
fn join(base: &str, href: &str) -> String {
    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for part in href.split('#').next().unwrap_or("").split('/') {
        match part {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            p => parts.push(p),
        }
    }
    parts.join("/")
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        // Byteweise: Nach dem `%` kann ein Zeichen aus mehreren Bytes stehen.
        if bytes[i] == b'%' {
            let digits = bytes
                .get(i + 1..i + 3)
                .and_then(|d| std::str::from_utf8(d).ok());
            if let Some(value) = digits.and_then(|d| u8::from_str_radix(d, 16).ok()) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn epub(data: &[u8]) -> Result<Extracted, String> {
    let unreadable = || t("app.file_unreadable").to_string();
    let zip = Zip::open(data).ok_or_else(unreadable)?;
    let container = zip
        .read_text("META-INF/container.xml")
        .ok_or_else(unreadable)?;
    let rootfile = container
        .find("<rootfile ")
        .map(|i| &container[i..])
        .ok_or_else(unreadable)?;
    let opf_path = attribute(
        &rootfile[..rootfile.find('>').unwrap_or(rootfile.len())],
        "full-path",
    )
    .ok_or_else(unreadable)?;
    let opf = zip.read_text(opf_path).ok_or_else(unreadable)?;
    let base = opf_path.rsplit_once('/').map_or("", |(dir, _)| dir);

    // manifest: id → Pfad, spine: Reihenfolge der Kapitel.
    let mut manifest = Vec::new();
    let mut spine = Vec::new();
    for piece in opf.split('<').skip(1) {
        let tag = &piece[..piece.find('>').unwrap_or(piece.len())];
        if tag.starts_with("item ") || tag.starts_with("opf:item ") {
            if let (Some(id), Some(href)) = (attribute(tag, "id"), attribute(tag, "href")) {
                manifest.push((id.to_string(), join(base, &percent_decode(href))));
            }
        } else if tag.starts_with("itemref ") || tag.starts_with("opf:itemref ") {
            if let Some(id) = attribute(tag, "idref") {
                spine.push(id.to_string());
            }
        }
    }
    let toc = epub_toc(&zip, &opf, base);
    let mut text = String::new();
    let mut heads = Vec::new();
    for id in spine {
        let Some((_, path)) = manifest.iter().find(|(i, _)| *i == id) else {
            continue;
        };
        let Some(chapter) = zip.read_text(path) else {
            continue;
        };
        let marks = if toc.is_empty() {
            Marks::Headings
        } else {
            // Einträge, die auf diese Datei zeigen: ohne Sprungmarke an den Anfang, sonst an das
            // Element mit dieser Kennung.
            let mut start = None;
            let mut anchors: Vec<(String, Head)> = Vec::new();
            for entry in toc.iter().filter(|e| e.path == *path) {
                let head = Head {
                    title: Some(entry.title.clone()),
                    level: entry.level,
                };
                match &entry.fragment {
                    Some(fragment) if !anchors.iter().any(|(f, _)| f == fragment) => {
                        anchors.push((fragment.clone(), head))
                    }
                    Some(_) => {}
                    None if start.is_none() => start = Some(head),
                    None => {}
                }
            }
            if let Some(head) = start {
                text.push(MARK);
                heads.push(head);
            }
            Marks::Anchors(anchors)
        };
        text.push_str(&html_raw(&chapter, marks, &mut heads));
        text.push_str("\n\n");
    }
    Ok(finish(&text, &heads))
}

/// Eintrag im Inhaltsverzeichnis einer EPUB.
#[derive(Debug)]
struct TocEntry {
    title: String,
    level: u8,
    /// Datei im Archiv und Sprungmarke darin.
    path: String,
    fragment: Option<String>,
}

/// Das Inhaltsverzeichnis einer EPUB bis Ebene 3: aus dem Navigationsdokument (EPUB 3), sonst
/// aus der NCX-Datei (EPUB 2).
fn epub_toc(zip: &Zip, opf: &str, base: &str) -> Vec<TocEntry> {
    let mut nav = None;
    let mut ncx = None;
    let spine_toc = opf.find("<spine").and_then(|i| {
        attribute(
            &opf[i..i + opf[i..].find('>').unwrap_or(opf.len() - i)],
            "toc",
        )
    });
    for piece in opf.split('<').skip(1) {
        let tag = &piece[..piece.find('>').unwrap_or(piece.len())];
        if !(tag.starts_with("item ") || tag.starts_with("opf:item ")) {
            continue;
        }
        let Some(href) = attribute(tag, "href") else {
            continue;
        };
        let path = join(base, &percent_decode(href));
        if attribute(tag, "properties").is_some_and(|p| p.split_whitespace().any(|p| p == "nav")) {
            nav = Some(path);
        } else if attribute(tag, "media-type") == Some("application/x-dtbncx+xml")
            || (spine_toc.is_some() && attribute(tag, "id") == spine_toc)
        {
            ncx.get_or_insert(path);
        }
    }
    let entries = nav
        .and_then(|path| zip.read_text(&path).map(|xml| nav_toc(&xml, &path)))
        .unwrap_or_default();
    if !entries.is_empty() {
        return entries;
    }
    ncx.and_then(|path| zip.read_text(&path).map(|xml| ncx_toc(&xml, &path)))
        .unwrap_or_default()
}

/// Ziel eines Verweises relativ zur Datei `from`: Pfad im Archiv und Sprungmarke.
fn toc_target(from: &str, href: &str) -> (String, Option<String>) {
    let dir = from.rsplit_once('/').map_or("", |(dir, _)| dir);
    let href = percent_decode(href);
    let fragment = href
        .split_once('#')
        .map(|(_, f)| f.to_string())
        .filter(|f| !f.is_empty());
    let path = if href.starts_with('#') {
        from.to_string()
    } else {
        join(dir, &href)
    };
    (path, fragment)
}

fn toc_entry(title: &str, level: usize, href: &str, from: &str) -> Option<TocEntry> {
    let title = entities(title)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if title.is_empty() || href.is_empty() || !(1..=3).contains(&level) {
        return None;
    }
    let (path, fragment) = toc_target(from, href);
    Some(TocEntry {
        title,
        level: level as u8,
        path,
        fragment,
    })
}

/// Navigationsdokument (EPUB 3): `<nav epub:type="toc">` mit verschachtelten Listen.
fn nav_toc(xml: &str, from: &str) -> Vec<TocEntry> {
    // Das Inhaltsverzeichnis, nicht die Seitenliste oder Orientierungspunkte.
    let start = xml
        .match_indices("<nav")
        .map(|(i, _)| i)
        .find(|i| {
            xml[*i..]
                .split('>')
                .next()
                .is_some_and(|tag| tag.contains("toc"))
        })
        .or_else(|| xml.find("<nav"));
    let Some(start) = start else {
        return Vec::new();
    };
    let xml = &xml[start..];
    let xml = &xml[..xml.find("</nav>").unwrap_or(xml.len())];
    let mut out = Vec::new();
    let mut depth = 0usize;
    // Laufender Verweis: Ziel und gesammelter Text.
    let mut link: Option<(String, String)> = None;
    for piece in xml.split('<').skip(1) {
        let (tag, after) = piece.split_once('>').unwrap_or((piece, ""));
        let name = tag
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match name.as_str() {
            "ol" => depth += 1,
            "/ol" => depth = depth.saturating_sub(1),
            "a" => {
                link = Some((
                    attribute(tag, "href").unwrap_or("").to_string(),
                    String::new(),
                ))
            }
            "/a" => {
                if let Some((href, title)) = link.take() {
                    out.extend(toc_entry(&title, depth, &href, from));
                }
            }
            _ => {}
        }
        if let Some((_, title)) = link.as_mut() {
            title.push_str(after);
            title.push(' ');
        }
    }
    out
}

/// NCX-Datei (EPUB 2): verschachtelte `navPoint` mit `navLabel` und `content src`.
fn ncx_toc(xml: &str, from: &str) -> Vec<TocEntry> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut label = String::new();
    let mut in_text = false;
    for piece in xml.split('<').skip(1) {
        let (tag, after) = piece.split_once('>').unwrap_or((piece, ""));
        let name = tag
            .trim_end_matches('/')
            .split_whitespace()
            .next()
            .unwrap_or("");
        match name {
            "navPoint" => {
                depth += 1;
                label.clear();
            }
            "/navPoint" => depth = depth.saturating_sub(1),
            "text" => {
                in_text = true;
                label.clear();
            }
            "/text" => in_text = false,
            "content" => {
                if let Some(src) = attribute(tag, "src") {
                    out.extend(toc_entry(&label, depth, src, from));
                }
            }
            _ => {}
        }
        if in_text {
            label.push_str(after);
        }
    }
    out
}

/// Wo in HTML Kapitelmarken hinkommen.
enum Marks {
    /// Keine.
    None,
    /// An Überschriften h1–h3.
    Headings,
    /// An Elementen mit diesen Kennungen (`id` oder `name`), mit Titel aus dem Inhaltsverzeichnis.
    Anchors(Vec<(String, Head)>),
}

/// HTML ohne Tags; Blöcke werden zu Absätzen, Skripte und Stile fallen weg.
#[cfg_attr(not(test), allow(dead_code))]
pub fn html_to_text(html: &str) -> String {
    let mut heads = Vec::new();
    finish(&html_raw(html, Marks::None, &mut heads), &heads).text
}

/// HTML als Text mit Kapiteln an den Überschriften h1–h3.
fn html_document(html: &str) -> Extracted {
    let mut heads = Vec::new();
    let raw = html_raw(html, Marks::Headings, &mut heads);
    finish(&raw, &heads)
}

/// HTML als Text mit Kapitelmarken, noch nicht aufgeräumt; die Köpfe zu den Marken kommen in
/// `heads` dazu.
fn html_raw(html: &str, mut marks: Marks, heads: &mut Vec<Head>) -> String {
    const BLOCKS: [&str; 22] = [
        "p",
        "div",
        "br",
        "li",
        "tr",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "section",
        "article",
        "header",
        "footer",
        "blockquote",
        "pre",
        "ul",
        "ol",
        "table",
        "dd",
        "dt",
    ];
    // Ist gerade eine Überschrift mit Marke offen? Bzw. eine nur für die Darstellung?
    let mut heading = false;
    let mut display = false;
    let text = walk_xml(
        html,
        |tag, full| {
            // Zeilenumbruch am Ende eines Blocks (und bei <br>), nicht zusätzlich am Anfang.
            let closing = tag.starts_with('/');
            let name = tag.trim_start_matches('/').to_ascii_lowercase();
            let level = name
                .strip_prefix('h')
                .and_then(|l| l.parse::<u8>().ok())
                .filter(|l| (1..=3).contains(l));
            if !closing {
                match &mut marks {
                    Marks::None => {}
                    Marks::Headings => {
                        if let Some(level) = level {
                            if !heading {
                                heading = true;
                                heads.push(Head::level(level));
                                return Some(MARK_STR);
                            }
                        }
                    }
                    Marks::Anchors(anchors) => {
                        let id = attribute(full, "id").or_else(|| attribute(full, "name"));
                        let anchor = id.and_then(|id| anchors.iter().position(|(f, _)| f == id));
                        if let Some(i) = anchor {
                            heads.push(anchors.remove(i).1);
                        }
                        if let Some(level) = level.filter(|_| !display) {
                            display = true;
                            let i = level as usize - 1;
                            return Some(if anchor.is_some() {
                                MARK_HEAD_STR[i]
                            } else {
                                HEAD_STR[i]
                            });
                        }
                        if anchor.is_some() {
                            return Some(MARK_STR);
                        }
                    }
                }
            }
            if closing && level.is_some() && heading {
                heading = false;
                Some(END_LINE)
            } else if closing && level.is_some() && display {
                display = false;
                Some(HEAD_END_LINE)
            } else if name == "br" || (closing && BLOCKS.contains(&name.as_str())) {
                Some("\n")
            } else if closing && (name == "td" || name == "th") {
                Some("\t")
            } else {
                None
            }
        },
        |stack| {
            !stack.iter().any(|t| {
                let t = t.to_ascii_lowercase();
                t == "script" || t == "style" || t == "head" || t == "noscript"
            })
        },
    );
    // HTML fasst Leerraum innerhalb einer Zeile zusammen; an den Marken fällt er ganz weg.
    let lines: Vec<String> = text
        .split('\n')
        .map(|l| {
            let line = l.split_whitespace().collect::<Vec<_>>().join(" ");
            if line.contains(is_marker) {
                line.replace("\u{E000} ", MARK_STR)
                    .replace(" \u{E001}", "\u{E001}")
            } else {
                line
            }
        })
        .collect();
    lines.join("\n")
}

/// Rechnet Byte-Positionen in `text` (aufsteigend) in Positionen im Textfeld um: UTF-16, jeder
/// Zeilenumbruch als CR LF (wie nach `to_crlf`).
pub fn utf16_crlf_positions(text: &str, positions: &[usize]) -> Vec<u32> {
    let mut out = Vec::with_capacity(positions.len());
    let mut done = 0usize;
    let mut units = 0u32;
    for &pos in positions {
        let pos = pos.min(text.len());
        if pos > done {
            let mut prev = text[..done].chars().next_back();
            for c in text[done..pos].chars() {
                // Ein einzelnes CR oder LF wird zu CR LF, ein vorhandenes CR LF bleibt.
                units += match c {
                    '\n' if prev == Some('\r') => 0,
                    '\n' | '\r' => 2,
                    c => c.len_utf16() as u32,
                };
                prev = Some(c);
            }
            done = pos;
        }
        out.push(units);
    }
    out
}

/// Text aus RTF: Steuerwörter für Absätze, Tabulatoren und Sonderzeichen werden umgesetzt,
/// Kopfbereiche wie Schrift- und Farbtabellen übersprungen.
pub fn rtf(source: &str) -> String {
    const SKIP: [&str; 12] = [
        "fonttbl",
        "colortbl",
        "stylesheet",
        "info",
        "pict",
        "object",
        "header",
        "footer",
        "listtable",
        "listoverridetable",
        "themedata",
        "datastore",
    ];
    let mut out = String::new();
    // Je Gruppe: wird sie übersprungen, und wie viele Ersatzzeichen folgen nach \uN.
    let mut skip_stack: Vec<bool> = vec![false];
    let mut uc_stack: Vec<usize> = vec![1];
    let mut pending_skip = 0usize;
    let bytes: Vec<char> = source.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        let skipping = *skip_stack.last().unwrap_or(&false);
        match c {
            '{' => {
                skip_stack.push(skipping);
                uc_stack.push(*uc_stack.last().unwrap_or(&1));
                i += 1;
            }
            '}' => {
                if skip_stack.len() > 1 {
                    skip_stack.pop();
                    uc_stack.pop();
                }
                i += 1;
            }
            '\\' => {
                i += 1;
                let Some(&next) = bytes.get(i) else { break };
                if next.is_ascii_alphabetic() {
                    let start = i;
                    while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                    let word: String = bytes[start..i].iter().collect();
                    let num_start = i;
                    if i < bytes.len() && (bytes[i] == '-' || bytes[i].is_ascii_digit()) {
                        i += 1;
                        while i < bytes.len() && bytes[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                    let number: Option<i32> =
                        bytes[num_start..i].iter().collect::<String>().parse().ok();
                    if i < bytes.len() && bytes[i] == ' ' {
                        i += 1;
                    }
                    if SKIP.contains(&word.as_str()) {
                        if let Some(top) = skip_stack.last_mut() {
                            *top = true;
                        }
                        continue;
                    }
                    if skipping {
                        continue;
                    }
                    match word.as_str() {
                        "par" | "line" | "sect" | "page" => out.push('\n'),
                        "tab" | "cell" => out.push('\t'),
                        "row" => out.push('\n'),
                        "emdash" => out.push('—'),
                        "endash" => out.push('–'),
                        "lquote" => out.push('‘'),
                        "rquote" => out.push('’'),
                        "ldblquote" => out.push('“'),
                        "rdblquote" => out.push('”'),
                        "bullet" => out.push('•'),
                        "uc" => {
                            if let (Some(top), Some(n)) = (uc_stack.last_mut(), number) {
                                *top = n.max(0) as usize;
                            }
                        }
                        "u" => {
                            if let Some(n) = number {
                                let code = if n < 0 { (n + 65_536) as u32 } else { n as u32 };
                                if let Some(ch) = char::from_u32(code) {
                                    out.push(ch);
                                }
                                pending_skip = *uc_stack.last().unwrap_or(&1);
                            }
                        }
                        _ => {}
                    }
                } else {
                    i += 1;
                    match next {
                        '*' => {
                            // \* kennzeichnet eine Erweiterung, die man überspringen darf.
                            if let Some(top) = skip_stack.last_mut() {
                                *top = true;
                            }
                        }
                        '\'' => {
                            let hex: String = bytes
                                .get(i..i + 2)
                                .map(|h| h.iter().collect())
                                .unwrap_or_default();
                            i += 2;
                            if pending_skip > 0 {
                                pending_skip -= 1;
                            } else if !skipping {
                                if let Ok(byte) = u8::from_str_radix(&hex, 16) {
                                    out.push(windows_1252(byte));
                                }
                            }
                        }
                        '\\' | '{' | '}' if !skipping => out.push(next),
                        '~' if !skipping => out.push(' '),
                        '-' | '_' => {}
                        '\n' | '\r' if !skipping => out.push('\n'),
                        _ => {}
                    }
                }
            }
            '\r' | '\n' => i += 1,
            _ => {
                if pending_skip > 0 {
                    pending_skip -= 1;
                } else if !skipping {
                    out.push(c);
                }
                i += 1;
            }
        }
    }
    tidy(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Die lokale KI sucht Kopf- und Fußzeilen: `VORLESER_PDF=<Datei>`, Ollama mit qwen3.5:4b,
    /// dann `cargo test ai_finds_page_edges -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn ai_finds_page_edges() {
        let data = std::fs::read(std::env::var("VORLESER_PDF").unwrap()).unwrap();
        let mut pages: Vec<Vec<Line>> = crate::pdf::extract(&data)
            .unwrap()
            .into_iter()
            .map(|p| p.lines)
            .collect();
        let provider = crate::ai::Provider {
            kind: crate::ai::Kind::Ollama,
            url: "http://localhost:11434".into(),
            key: String::new(),
            model: "qwen3.5:4b".into(),
        };
        let start = std::time::Instant::now();
        let lines = provider.page_edges(&page_edges(&pages, 3)).unwrap();
        println!("KI nach {:?}: {lines:?}", start.elapsed());
        let removed = remove_lines(&mut pages, &lines, 3);
        let text = join_pages(&pages);
        println!(
            "{removed} Zeilen entfernt, Datum noch drin: {}, Adresse noch drin: {}",
            text.contains("22.10.26"),
            text.contains("file:///")
        );
        println!(
            "Absätze \"Zuständig ist das Team\": {}",
            text.matches("Zuständig ist das Team").count()
        );
    }

    #[test]
    fn strips_headers_footers_and_page_numbers() {
        let pdf = crate::pdf::tests::sample_pdf(&[
            vec![
                "Beseco GmbH – Angebot 2026",
                "Erster Absatz der ersten Seite.",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "Seite 1 von 3",
            ],
            vec![
                "Beseco GmbH – Angebot 2026",
                "Mitte der Arbeit auf Seite zwei.",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "Seite 2 von 3",
            ],
            vec![
                "Beseco GmbH – Angebot 2026",
                "Schluss auf der letzten Seite.",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "",
                "Seite 3 von 3",
            ],
        ]);
        let mut pages: Vec<Vec<Line>> = crate::pdf::extract(&pdf)
            .unwrap()
            .into_iter()
            .map(|p| p.lines)
            .collect();
        assert_eq!(strip_edges(&mut pages), 6);
        let text = join_pages(&pages);
        assert!(
            text.contains("Erster Absatz") && text.contains("Schluss auf"),
            "{text}"
        );
        assert!(
            !text.contains("Beseco GmbH") && !text.contains("Seite 1 von 3"),
            "{text}"
        );
        assert!(
            is_page_number("- 12 -") && is_page_number("Page 3 of 10") && is_page_number("7/12")
        );
        assert!(!is_page_number("12 Monate Garantie"));
    }
    use crate::zip::build;

    #[test]
    fn entities_next_to_multibyte_characters() {
        // Die Suche nach dem `;` endete früher bei Byte 12 – mitten im „»“ (Absturz).
        assert_eq!(entities("&#x00A0;Wo »ja«"), "\u{a0}Wo »ja«");
        assert_eq!(entities("&Wo bist d»"), "&Wo bist d»");
        assert_eq!(entities("&amp;😀😀😀"), "&😀😀😀");
        assert_eq!(percent_decode("a%ä%41b%4"), "a%äAb%4");
        assert_eq!(
            percent_decode("Kapitel%20eins.xhtml%"),
            "Kapitel eins.xhtml%"
        );
    }

    /// Aufbau wie bei E-Books von Bookwire/Rowohlt: EPUB 3 mit Navigationsdokument und NCX,
    /// Seite in einem Unterordner, Sprungmarke im Inhaltsverzeichnis, geschützte Leerzeichen als
    /// `&#x00A0;` direkt vor Anführungszeichen und Emojis im Text.
    #[test]
    fn reads_epub_like_bookwire_export() {
        let container = r#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
        let opf = r#"<?xml version="1.0" encoding="UTF-8"?><package version="3.0"><manifest><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/><item id="nav" href="toc.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="chapter1" href="chapter1.xhtml" media-type="application/xhtml+xml"/><item id="chapter2" href="chapter2.xhtml" media-type="application/xhtml+xml"/><item id="inbook-page-1" href="BookwireInBookPromotion/inbook-page-1.xhtml" media-type="application/xhtml+xml"/>
</manifest><spine toc="ncx">
	<itemref idref="chapter1"/>
	<itemref idref="chapter2"/>
	<itemref idref="inbook-page-1" />
</spine></package>"#;
        let nav = r##"<html><body><nav id="toc" epub:type="toc"><ol class="lvl_1"><li><a href="chapter1.xhtml">«Louisa. Wo ist ...</a></li><li><a href="chapter2.xhtml">Kapitel eins</a><ol class="lvl_2"><li><a href="chapter2.xhtml#k_1">Lila</a></li></ol></li></ol></nav><nav epub:type="landmarks"><ol><li><a href="chapter1.xhtml">Textanfang</a></li></ol></nav></body></html>"##;
        let ncx = r#"<ncx><navMap><navPoint id="n1"><navLabel><text>Falsch</text></navLabel><content src="chapter1.xhtml"/></navPoint></navMap></ncx>"#;
        let data = build(&[
            ("mimetype", "application/epub+zip"),
            ("META-INF/container.xml", container),
            ("META-INF/com.apple.ibooks.display-options.xml", "<display_options/>"),
            ("OEBPS/content.opf", opf),
            ("OEBPS/toc.xhtml", nav),
            ("OEBPS/toc.ncx", ncx),
            ("OEBPS/chapter1.xhtml", "<html><body><p>«Louisa.&#x00A0;Wo »ist« das?» 🙂</p></body></html>"),
            ("OEBPS/chapter2.xhtml", "<html><body><h2>Kapitel eins</h2><p>Erst.</p><h3 id=\"k_1\">Lila</h3><p>Dann&#x00A0;»Lila«.</p></body></html>"),
            ("OEBPS/BookwireInBookPromotion/inbook-page-1.xhtml", "<html><body><p>Mehr&#x00A0;Bücher&#x00A0;» <img src=\"9783644010000.jpg\"/></p></body></html>"),
        ]);
        let document = epub(&data).unwrap();
        let text = &document.text;
        assert_eq!(
            *text,
            "«Louisa. Wo »ist« das?» 🙂\n\nKapitel eins\nErst.\nLila\nDann »Lila«.\n\nMehr Bücher »"
        );
        assert_eq!(
            document.chapters,
            vec![
                Chapter {
                    title: "«Louisa. Wo ist ...".into(),
                    level: 1,
                    at: 0
                },
                chapter("Kapitel eins", 1, text),
                chapter("Lila", 2, text),
            ]
        );
        // Überschriften für die Darstellung: h2 und h3, nicht der lange erste Absatz.
        assert_eq!(shown(&document), vec![("Kapitel eins", 2), ("Lila", 3)]);
    }

    /// Text und Ebene der Überschriften für die Darstellung.
    fn shown(document: &Extracted) -> Vec<(&str, u8)> {
        document
            .headings
            .iter()
            .map(|h| (&document.text[h.at..h.end], h.level))
            .collect()
    }

    #[test]
    fn marks_headings_for_display() {
        // HTML, DOCX und ODT: die Überschriften der Kapitel.
        let html =
            html_document("<p>Vor</p><h1> Erster  Teil </h1><p>Text</p><h3>Drei</h3><h4>Vier</h4>");
        assert_eq!(shown(&html), vec![("Erster Teil", 1), ("Drei", 3)]);
        let xml = r#"<office:document-content><office:body><office:text><text:h text:outline-level="2">Teil</text:h><text:p>Mehr.</text:p></office:text></office:body></office:document-content>"#;
        let document = odt(&build(&[("content.xml", xml)])).unwrap();
        assert_eq!(shown(&document), vec![("Teil", 2)]);
        // Ohne Überschriften keine.
        assert!(html_document("<p>Nur Text</p>").headings.is_empty());
    }

    #[test]
    fn marks_epub_headings_outside_the_toc() {
        let container =
            r#"<container><rootfiles><rootfile full-path="content.opf"/></rootfiles></container>"#;
        let opf = r#"<package><manifest><item id="a" href="a.xhtml" media-type="x"/><item id="b" href="b.xhtml" media-type="x"/><item id="nav" href="nav.xhtml" media-type="x" properties="nav"/></manifest><spine><itemref idref="a"/><itemref idref="b"/></spine></package>"#;
        let nav = r#"<nav epub:type="toc"><ol><li><a href="a.xhtml">Erstes Kapitel</a></li><li><a href="b.xhtml">Zwei</a></li></ol></nav>"#;
        let data = build(&[
            ("META-INF/container.xml", container),
            ("content.opf", opf),
            ("nav.xhtml", nav),
            // Kapitelüberschrift als Absatz, darin eine Überschrift ohne Eintrag im Verzeichnis.
            ("a.xhtml", "<body><p class=\"title\">Erstes  Kapitel</p><p>Text.</p><h2>Zwischentitel</h2><p>Mehr.</p></body>"),
            // Eintrag zeigt auf einen langen Absatz: keine Überschrift.
            ("b.xhtml", "<body><p>Zwei Wörter und noch viel mehr Text im Absatz.</p></body>"),
        ]);
        let document = epub(&data).unwrap();
        assert_eq!(
            shown(&document),
            vec![("Erstes Kapitel", 1), ("Zwischentitel", 2)]
        );
        assert_eq!(document.chapters.len(), 2);
    }

    #[test]
    fn reads_docx() {
        let xml = r#"<?xml version="1.0"?><w:document><w:body><w:p><w:r><w:t>Erster</w:t></w:r><w:r><w:t xml:space="preserve"> Absatz &amp; mehr</w:t></w:r></w:p><w:p><w:r><w:t>Zweiter</w:t><w:tab/><w:t>mit Tab</w:t></w:r></w:p><w:p><w:r><w:instrText>FELD</w:instrText></w:r></w:p></w:body></w:document>"#;
        let data = build(&[("[Content_Types].xml", "<x/>"), ("word/document.xml", xml)]);
        let document = docx(&data).unwrap();
        assert_eq!(document.text, "Erster Absatz & mehr\nZweiter\tmit Tab");
        assert!(document.chapters.is_empty());
    }

    fn chapter(title: &str, level: u8, text: &str) -> Chapter {
        Chapter {
            title: title.into(),
            level,
            at: 0,
        }
        .located(text)
    }

    impl Chapter {
        /// Position nach dem Titel im Text bestimmen (für die Erwartung im Test).
        fn located(mut self, text: &str) -> Chapter {
            self.at = text.find(&self.title).unwrap_or(usize::MAX);
            self
        }
    }

    #[test]
    fn finds_docx_headings() {
        let styles = r#"<w:styles><w:style w:type="paragraph" w:styleId="berschrift1"><w:name w:val="heading 1"/></w:style><w:style w:type="paragraph" w:styleId="Eigene"><w:name w:val="Meine Überschrift"/><w:pPr><w:outlineLvl w:val="1"/></w:pPr></w:style><w:style w:type="paragraph" w:styleId="Standard"><w:name w:val="Normal"/></w:style></w:styles>"#;
        let xml = r#"<w:document><w:body><w:p><w:r><w:t>Vorwort ohne Kapitel.</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="berschrift1"/></w:pPr><w:r><w:t>Erstes</w:t></w:r><w:r><w:t xml:space="preserve"> Kapitel</w:t></w:r></w:p><w:p><w:r><w:t>Text eins.</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="Eigene"/></w:pPr><w:r><w:t>Unterkapitel</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="Heading3"/></w:pPr><w:r><w:t>Ohne Vorlage</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="Standard"/><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Direkt gegliedert</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="Heading4"/></w:pPr><w:r><w:t>Zu tief</w:t></w:r></w:p></w:body></w:document>"#;
        let data = build(&[("word/document.xml", xml), ("word/styles.xml", styles)]);
        let document = docx(&data).unwrap();
        assert_eq!(document.text, "Vorwort ohne Kapitel.\nErstes Kapitel\nText eins.\nUnterkapitel\nOhne Vorlage\nDirekt gegliedert\nZu tief");
        let text = &document.text;
        assert_eq!(
            document.chapters,
            vec![
                chapter("Erstes Kapitel", 1, text),
                chapter("Unterkapitel", 2, text),
                chapter("Ohne Vorlage", 3, text),
                chapter("Direkt gegliedert", 1, text)
            ]
        );
    }

    #[test]
    fn finds_odt_headings() {
        let xml = r#"<office:document-content><office:body><office:text><text:h text:outline-level="1">Titel</text:h><text:p>Ein Satz.</text:p><text:h text:outline-level="2">Teil &amp; Rest</text:h><text:p>Mehr.</text:p><text:h text:outline-level="5">Klein</text:h></office:text></office:body></office:document-content>"#;
        let document = odt(&build(&[("content.xml", xml)])).unwrap();
        assert_eq!(document.text, "Titel\nEin Satz.\nTeil & Rest\nMehr.\nKlein");
        let text = &document.text;
        assert_eq!(
            document.chapters,
            vec![chapter("Titel", 1, text), chapter("Teil & Rest", 2, text)]
        );
    }

    #[test]
    fn finds_html_headings() {
        let html = "<html><head><title>T</title></head><body><p>Einleitung</p><H1 class=\"x\">  Erster   Teil </H1><p>Text</p><h3>Drei</h3><h4>Vier</h4><p>Ende</p></body></html>";
        let document = html_document(html);
        assert_eq!(
            document.text,
            "Einleitung\nErster Teil\nText\nDrei\nVier\nEnde"
        );
        let text = &document.text;
        assert_eq!(
            document.chapters,
            vec![chapter("Erster Teil", 1, text), chapter("Drei", 3, text)]
        );
        // Ohne Überschriften: keine Kapitel, Text wie bisher.
        let plain = html_document("<p>Nur   ein Absatz</p>");
        assert_eq!(
            plain,
            Extracted {
                text: "Nur ein Absatz".into(),
                ..Default::default()
            }
        );
    }

    #[test]
    fn finds_epub3_chapters_from_nav() {
        let container = r#"<container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#;
        let opf = r#"<package><manifest><item id="nav" href="nav.xhtml" properties="nav" media-type="application/xhtml+xml"/><item id="a" href="Text/eins.xhtml"/><item id="b" href="Text/zwei.xhtml"/></manifest><spine><itemref idref="a"/><itemref idref="b"/></spine></package>"#;
        let nav = r##"<html><body><nav epub:type="landmarks"><ol><li><a href="Text/zwei.xhtml">Falsch</a></li></ol></nav><nav epub:type="toc"><h1>Inhalt</h1><ol><li><a href="Text/eins.xhtml">Kapitel <span>Eins</span></a><ol><li><a href="Text/eins.xhtml#teil">Ein Teil</a></li></ol></li><li><a href="Text/zwei%20.xhtml">Nicht da</a></li><li><a href="Text/zwei.xhtml">Kapitel Zwei</a></li></ol></nav></body></html>"##;
        let data = build(&[
            ("META-INF/container.xml", container),
            ("OEBPS/content.opf", opf),
            ("OEBPS/nav.xhtml", nav),
            ("OEBPS/Text/eins.xhtml", "<html><body><h1>Überschrift Eins</h1><p>Anfang.</p><p id=\"teil\">Hier beginnt der Teil.</p></body></html>"),
            ("OEBPS/Text/zwei.xhtml", "<html><body><p>Text zwei.</p></body></html>"),
        ]);
        let document = epub(&data).unwrap();
        assert_eq!(
            document.text,
            "Überschrift Eins\nAnfang.\nHier beginnt der Teil.\n\nText zwei."
        );
        let text = &document.text;
        assert_eq!(
            document.chapters,
            vec![
                Chapter {
                    title: "Kapitel Eins".into(),
                    level: 1,
                    at: 0
                },
                Chapter {
                    title: "Ein Teil".into(),
                    level: 2,
                    at: text.find("Hier beginnt").unwrap()
                },
                Chapter {
                    title: "Kapitel Zwei".into(),
                    level: 1,
                    at: text.find("Text zwei").unwrap()
                },
            ]
        );
    }

    #[test]
    fn finds_epub2_chapters_from_ncx() {
        let container =
            r#"<container><rootfiles><rootfile full-path="content.opf"/></rootfiles></container>"#;
        let opf = r#"<package><manifest><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/><item id="a" href="eins.html"/><item id="b" href="zwei.html"/></manifest><spine toc="ncx"><itemref idref="a"/><itemref idref="b"/></spine></package>"#;
        let ncx = r#"<ncx><docTitle><text>Buch</text></docTitle><navMap><navPoint id="p1"><navLabel><text>Erstes</text></navLabel><content src="eins.html"/><navPoint id="p2"><navLabel><text>Zweites</text></navLabel><content src="zwei.html#start"/></navPoint></navPoint></navMap></ncx>"#;
        let data = build(&[
            ("META-INF/container.xml", container),
            ("content.opf", opf),
            ("toc.ncx", ncx),
            ("eins.html", "<html><body><p>Eins.</p></body></html>"),
            (
                "zwei.html",
                "<html><body><p>Vorspann.</p><h2 id=\"start\">Zwei</h2><p>Text.</p></body></html>",
            ),
        ]);
        let document = epub(&data).unwrap();
        let text = &document.text;
        assert_eq!(
            document.chapters,
            vec![
                Chapter {
                    title: "Erstes".into(),
                    level: 1,
                    at: 0
                },
                Chapter {
                    title: "Zweites".into(),
                    level: 2,
                    at: text.find("Zwei\n").unwrap()
                }
            ]
        );
    }

    #[test]
    fn finds_pdf_chapters_from_outline() {
        let pages = vec![
            vec![
                Line {
                    text: "Inhalt".into(),
                    top: 0.1,
                },
                Line {
                    text: "Vorwort".into(),
                    top: 0.2,
                },
            ],
            vec![
                Line {
                    text: "Kopfzeile".into(),
                    top: 0.05,
                },
                Line {
                    text: "1. Einleitung".into(),
                    top: 0.1,
                },
                Line {
                    text: "Text der Einleitung.".into(),
                    top: 0.2,
                },
            ],
            vec![Line {
                text: "Weiter ohne Überschrift.".into(),
                top: 0.1,
            }],
        ];
        let outline = vec![
            OutlineItem {
                title: "1 Einleitung".into(),
                level: 1,
                page: Some(1),
            },
            OutlineItem {
                title: "Anhang".into(),
                level: 2,
                page: Some(2),
            },
            OutlineItem {
                title: "Kaputt".into(),
                level: 1,
                page: None,
            },
        ];
        let document = pdf_document(pages.clone(), &outline);
        let text = &document.text;
        assert_eq!(
            document.chapters,
            vec![
                Chapter {
                    title: "1 Einleitung".into(),
                    level: 1,
                    at: text.find("1. Einleitung").unwrap()
                },
                Chapter {
                    title: "Anhang".into(),
                    level: 2,
                    at: text.find("Weiter ohne").unwrap()
                },
            ]
        );
        // Ohne Inhaltsverzeichnis derselbe Text wie bisher.
        assert_eq!(
            pdf_document(pages.clone(), &[]),
            Extracted {
                text: join_pages(&pages),
                ..Default::default()
            }
        );
    }

    #[test]
    fn maps_chapters_to_text_field_positions() {
        let text = "Ä\nKapitel\n\n𝄞 Zwei";
        let ats = [
            text.find("Kapitel").unwrap(),
            text.find("𝄞").unwrap(),
            text.find("Zwei").unwrap(),
        ];
        // Im Textfeld: UTF-16 mit CRLF.
        assert_eq!(utf16_crlf_positions(text, &ats), vec![3, 14, 17]);
    }

    #[test]
    fn reads_odt() {
        let xml = r#"<office:document-content><office:body><office:text><text:h>Titel</text:h><text:p>Ein<text:s/>Satz<text:line-break/>neue Zeile</text:p></office:text></office:body></office:document-content>"#;
        let data = build(&[("content.xml", xml)]);
        assert_eq!(odt(&data).unwrap().text, "Titel\nEin Satz\nneue Zeile");
    }

    #[test]
    fn reads_epub_in_spine_order() {
        let container = r#"<container><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
        let opf = r#"<package><manifest><item id="b" href="Text/zwei.xhtml" media-type="x"/><item id="a" href="Text/eins.xhtml" media-type="x"/></manifest><spine><itemref idref="a"/><itemref idref="b"/></spine></package>"#;
        let data = build(&[
            ("META-INF/container.xml", container),
            ("OEBPS/content.opf", opf),
            ("OEBPS/Text/eins.xhtml", "<html><head><title>X</title></head><body><h1>Kapitel 1</h1><p>Text eins.</p></body></html>"),
            ("OEBPS/Text/zwei.xhtml", "<html><body><p>Text zwei.</p></body></html>"),
        ]);
        assert_eq!(
            epub(&data).unwrap().text,
            "Kapitel 1\nText eins.\n\nText zwei."
        );
    }

    #[test]
    fn converts_html() {
        let html = "<html><head><style>p{}</style><script>var x=1;</script></head><body><p>Hallo   <b>Welt</b> &auml;&#246;&#xFC;</p><ul><li>eins</li><li>zwei</li></ul></body></html>";
        assert_eq!(html_to_text(html), "Hallo Welt äöü\neins\nzwei");
    }

    #[test]
    fn converts_rtf() {
        let source = r"{\rtf1\ansi\deff0{\fonttbl{\f0 Arial;}}{\colortbl;\red0\green0\blue0;}{\*\generator Word;}\f0 Gr\'fc\'dfe aus \b Freising\b0.\par Zweite Zeile mit \u8364? Euro\tab Ende\par}";
        assert_eq!(
            rtf(source),
            "Grüße aus Freising.\nZweite Zeile mit € Euro\tEnde"
        );
    }

    #[test]
    fn decodes_text_files() {
        assert_eq!(decode(&[0xEF, 0xBB, 0xBF, b'a']), "a");
        assert_eq!(decode(&[0x47, 0x72, 0xFC, 0xDF, 0x80]), "Grüß€");
        assert_eq!(decode("Grüße".as_bytes()), "Grüße");
    }
}
