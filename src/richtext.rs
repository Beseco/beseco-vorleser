//! Lesedarstellung im Textblatt: baut aus dem Text ein RTF mit hervorgehobenen Überschriften,
//! Absatzabständen und 1,5-fachem Zeilenabstand, und rechnet Positionen zwischen den beiden
//! Zählweisen um.
//!
//! Das Textblatt ist ein RichEdit-Feld. Es speichert einen Zeilenumbruch als ein Zeichen (CR),
//! der Rest von Hedgie zählt ihn als zwei (CR LF, wie im einfachen Textfeld und nach `to_crlf`).
//! Am Text selbst ändert die Darstellung nichts: jeder Absatz im RTF ist genau eine Zeile.

/// Überschrift im Textfeld: Anfang, Ende (UTF-16, CR LF zählt 2) und Ebene 1–3.
pub type Heading = (u32, u32, u8);

/// Schrift des Fließtexts und der Überschriften.
pub const BODY_FONT: &str = "Georgia";
pub const HEADING_FONT: &str = "Segoe UI";
/// Größe des Fließtexts in halben Punkt (12 pt, bei 100 % wie bisher 16 Pixel).
pub const BODY_SIZE: u32 = 24;

/// Längere Zeilen gelten nicht als Überschrift, auch wenn dort ein Kapitel beginnt.
const HEADING_MAX: usize = 300;

/// Abstände in Twips (1/20 Punkt).
struct Spacing {
    /// Halbe Punkt.
    size: u32,
    before: u32,
    after: u32,
}

fn heading_spacing(level: u8) -> Spacing {
    match level {
        1 => Spacing {
            size: 40,
            before: 560,
            after: 240,
        },
        2 => Spacing {
            size: 32,
            before: 440,
            after: 200,
        },
        _ => Spacing {
            size: 28,
            before: 360,
            after: 160,
        },
    }
}

/// Abstand nach einem Absatz: rund zwei Drittel der Schriftgröße.
const PARAGRAPH_AFTER: u32 = 160;

/// RTF für das Textblatt. `text` mit CR LF als Zeilenumbruch, `headings` aufsteigend,
/// `color` die Schriftfarbe (0xRRGGBB).
pub fn document(text: &str, headings: &[Heading], color: u32) -> String {
    let lines: Vec<&str> = text.split("\r\n").collect();
    let blank = lines.iter().filter(|l| l.trim().is_empty()).count();
    let filled = lines.len() - blank;
    // Trennt das Dokument Absätze durch Leerzeilen, kommt kein Abstand dazu; sonst bekommt
    // jeder Absatz Luft nach unten und Leerzeilen werden kleiner.
    let blank_separated = blank * 4 > filled;

    let mut rtf = String::with_capacity(text.len() + text.len() / 8 + 512);
    rtf.push_str(&format!(
        "{{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1{{\\fonttbl{{\\f0\\froman {BODY_FONT};}}{{\\f1\\fswiss {HEADING_FONT};}}}}\
         {{\\colortbl;\\red{}\\green{}\\blue{};}}\\viewkind4\n",
        (color >> 16) & 0xFF,
        (color >> 8) & 0xFF,
        color & 0xFF
    ));
    let mut start = 0u32;
    let mut next_heading = 0;
    for (i, line) in lines.iter().enumerate() {
        let units = line.encode_utf16().count() as u32;
        let end = start + units;
        // Überschriften, die vor dieser Zeile beginnen, sind erledigt.
        while headings.get(next_heading).is_some_and(|h| h.0 < start) {
            next_heading += 1;
        }
        let level = headings
            .get(next_heading)
            .filter(|h| h.0 < end.max(start + 1) && (units as usize) <= HEADING_MAX)
            .map(|h| h.2);
        let next_blank = lines.get(i + 1).is_none_or(|l| l.trim().is_empty());
        if let Some(level) = level {
            let s = heading_spacing(level);
            rtf.push_str(&format!(
                "\\pard\\li0\\ri0\\fi0\\keepn\\sb{}\\sa{}\\sl276\\slmult1\\f1\\fs{}\\cf1\\b ",
                s.before, s.after, s.size
            ));
        } else if line.trim().is_empty() && !blank_separated {
            rtf.push_str("\\pard\\li0\\ri0\\fi0\\sa0\\sl0\\f0\\fs12\\cf1\\b0 ");
        } else {
            let after = if blank_separated || next_blank {
                0
            } else {
                PARAGRAPH_AFTER
            };
            rtf.push_str(&format!(
                "\\pard\\li0\\ri0\\fi0\\sa{after}\\sl360\\slmult1\\f0\\fs{BODY_SIZE}\\cf1\\b0 "
            ));
        }
        escape(line, &mut rtf);
        if i + 1 < lines.len() {
            rtf.push_str("\\par\n");
        }
        start = end + 2;
    }
    rtf.push('}');
    rtf
}

/// Text als RTF: Sonderzeichen als `\uN?`, damit das RTF reines ASCII bleibt.
fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '\t' => out.push_str("\\tab "),
            ' '..='~' => out.push(c),
            c => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{}?", *unit as i16));
                }
            }
        }
    }
}

/// Positionen (UTF-16) der CR jedes CR-LF-Paars in `content`, aufsteigend.
pub fn breaks(content: &[u16]) -> Vec<u32> {
    content
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair == &[13, 10])
        .map(|(i, _)| i as u32)
        .collect()
}

/// Position im Text mit CR LF → Position im RichEdit-Feld (CR allein). Eine Position auf dem
/// LF landet hinter dem Umbruch.
pub fn to_rich(breaks: &[u32], pos: u32) -> u32 {
    let before = breaks.partition_point(|b| b + 1 < pos) as u32;
    pos - before
}

/// Position im RichEdit-Feld → Position im Text mit CR LF.
pub fn from_rich(breaks: &[u32], pos: u32) -> u32 {
    // Im RichEdit-Feld steht der j-te Umbruch an `breaks[j] - j`; das steigt streng.
    let (mut low, mut high) = (0usize, breaks.len());
    while low < high {
        let mid = (low + high) / 2;
        if breaks[mid] - (mid as u32) < pos {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    pos + low as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn maps_positions_both_ways() {
        let text = "a\r\nb\r\n\r\nÄ𝄞c";
        let content = wide(text);
        let b = breaks(&content);
        assert_eq!(b, vec![1, 4, 6]);
        // Im RichEdit-Feld: a CR b CR CR Ä 𝄞(2) c
        let rich: Vec<u16> = wide(&text.replace("\r\n", "\r"));
        for (c, unit) in content.iter().enumerate() {
            if *unit == 10 {
                continue;
            }
            let r = to_rich(&b, c as u32);
            assert_eq!(rich[r as usize], *unit, "Position {c}");
            assert_eq!(from_rich(&b, r), c as u32);
        }
        // Auf dem LF: hinter dem Umbruch.
        assert_eq!(to_rich(&b, 2), 2);
        // Ende des Textes.
        assert_eq!(to_rich(&b, content.len() as u32), rich.len() as u32);
        assert_eq!(from_rich(&b, rich.len() as u32), content.len() as u32);
        assert_eq!(to_rich(&[], 5), 5);
        assert_eq!(from_rich(&[], 5), 5);
    }

    /// Absätze im RTF (ohne Kopf), je mit Formatierung und Text.
    fn paragraphs(rtf: &str) -> Vec<String> {
        let body = &rtf[rtf.find("\\viewkind4\n").unwrap() + 11..rtf.len() - 1];
        body.split("\\par\n").map(str::to_string).collect()
    }

    #[test]
    fn keeps_one_paragraph_per_line() {
        let text = "Kapitel eins\r\nLila\r\nErster Absatz.\r\nZweiter {mit} \\ Klammern.\r\n\r\nNach der Leerzeile";
        let content = wide(text);
        let at = |s: &str| text.find(s).map(|i| wide(&text[..i]).len() as u32).unwrap();
        let headings = [
            (at("Kapitel"), at("Kapitel") + 12, 1),
            (at("Lila"), at("Lila") + 4, 2),
        ];
        let rtf = document(text, &headings, 0x1B1F24);
        assert!(rtf.contains("\\red27\\green31\\blue36"));
        assert!(rtf.is_ascii());
        let paras = paragraphs(&rtf);
        assert_eq!(paras.len(), breaks(&content).len() + 1);
        assert!(
            paras[0].contains("\\fs40")
                && paras[0].contains("\\b ")
                && paras[0].ends_with("Kapitel eins")
        );
        assert!(paras[1].contains("\\fs32") && paras[1].ends_with("Lila"));
        assert!(
            paras[2].contains("\\b0")
                && paras[2].contains("\\sa160")
                && paras[2].contains("\\sl360")
        );
        assert!(paras[3].ends_with("Zweiter \\{mit\\} \\\\ Klammern."));
        // Vor einer Leerzeile kein Abstand, die Leerzeile selbst klein.
        assert!(paras[3].contains("\\sa0"));
        assert!(paras[4].contains("\\fs12"));
    }

    #[test]
    fn writes_special_characters_as_unicode() {
        let rtf = document("Grüße 𝄞\tEnde", &[], 0);
        assert!(rtf.ends_with("Gr\\u252?\\u223?e \\u-10188?\\u-8930?\\tab Ende}"));
    }

    #[test]
    fn long_lines_are_no_headings() {
        let long = "Wort ".repeat(80);
        let text = format!("{long}\r\nText");
        let rtf = document(&text, &[(0, 400, 1)], 0);
        assert!(!paragraphs(&rtf)[0].contains("\\fs40"));
    }

    #[test]
    fn blank_line_documents_get_no_extra_space() {
        let rtf = document("Eins\r\n\r\nZwei\r\n\r\nDrei", &[], 0);
        for para in paragraphs(&rtf) {
            assert!(para.contains("\\sa0"), "{para}");
            assert!(!para.contains("\\fs12"));
        }
    }
}
