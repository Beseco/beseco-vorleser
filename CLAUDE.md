# Hinweise für die Entwicklung

Hedgie (Beseco-Vorleser) ist ein Windows-Programm in Rust (GNU-Toolchain). Vor jedem Commit:
`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
`cargo test -- --skip tts:: --skip mp3:: --skip ocr::` (so läuft auch die CI).

## Aufbau des Codes

`src/main.rs` enthält nur die Modulliste, die Konstanten (Nachrichten, Befehls- und Tastennummern),
`wndproc`, `main()` und `file_argument`. Alles Übrige liegt in `src/app_*.rs`; die Dateien hängen
per `use super::*;` an `main.rs` und ergänzen `impl App` (mehrere Blöcke sind in Rust erlaubt).

| Datei | Aufgabe |
|---|---|
| `app_state.rs` | `struct App`, `State`, `Follow`, gemeinsame Schalter (Statics), `with_app`, Start (`App::new`), Einstellungen übernehmen, Mini-Pille |
| `app_reading.rs` | Vorlesen und Mitlesen: Stimme/Tempo/Lautstärke, `speak*`, `start`, `on_word`, Pause, Stopp |
| `app_docs.rs` | Dokument im Fenster: Lesestand, Kapitel, Lesezeichen, Anleitung |
| `app_menu.rs` | Menüleiste, Kontextmenü, Stimmen- und Tempo-Menüs, Menü anzeigen |
| `app_input.rs` | Menübefehle (`command`), Tastenkombinationen (`on_hotkey`), Fenster-, Pillen- und Player-Aktionen, Texterkennung |
| `app_ai.rs` | KI: Zusammenfassen, Korrigieren, Aufnahmen abschreiben |
| `app_dictate.rs` | Diktieren ins eigene Fenster und in andere Programme |
| `app_system.rs` | Einstellungen öffnen, Autostart, Updates, Über-Dialog |
| `docload.rs`, `export.rs` | Dateien laden; Audio und Hörbuch-Kapitel speichern |

Übrige Module (`window`, `settings`, `tts`, `ai`, `pdf`, …) sind eigenständige Bausteine ohne `App`.
Neue Funktionen von `impl App` immer als `pub(super) fn` in die Datei der passenden Aufgabe legen
und in `main.rs` nur dann importieren, wenn `main.rs` selbst sie braucht.

## Testen unter Linux (Klaus-VM)

Bauen und Testen läuft im Docker-Image `test-beseco-vorleser-gui` mit Ziel `x86_64-pc-windows-gnu`
und `wine64` als Runner (`CARGO_BUILD_TARGET`, `CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine64`,
`RUSTUP_TOOLCHAIN=1.100.1-x86_64-unknown-linux-gnu`, `WINEPATH` auf den Ordner mit
`bcryptprimitives.dll` unter `target/…/debug`). Zwei Tests scheitern unter Wine ohne Anzeige
(`protects_keys_with_the_windows_account`, `opens_and_closes_dictation_bar_without_recording`).
