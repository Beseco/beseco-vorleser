//! Diktieren im eigenen Fenster und in anderen Programmen.

use super::*;

/// Wohin ein Diktat schreibt.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum DictTarget {
    /// Ins Textfeld des Vorleser-Fensters.
    Window,
    /// In ein anderes Programm (Fenster als Zahl), per Tastatureingabe.
    Program(isize),
}

/// Klick in der Diktier-Pille.
pub(super) fn on_dictbar_action(action: dictbar::Action) {
    let needs_setup = with_app(|app| match action {
        dictbar::Action::Finish => {
            if app.dictation.is_some() {
                app.dict_skip_correct = true;
                app.toggle_dictation_to(app.dict_target);
            }
            false
        }
        dictbar::Action::Correct => {
            app.correct_dictation();
            false
        }
        dictbar::Action::ReadBack => {
            app.read_back_dictation();
            false
        }
        dictbar::Action::Close => {
            if app.dictation.is_some() {
                app.toggle_dictation_to(app.dict_target);
            }
            app.dict_waiting.clear();
            dictbar::hide();
            app.update_pill();
            false
        }
        dictbar::Action::Poll => {
            if app.flush_dictation() {
                let state = if app.dictation.is_some() {
                    dictbar::State::Listening
                } else {
                    dictbar::State::Finished
                };
                dictbar::set_state(state);
            }
            false
        }
    });
    if needs_setup == Some(true) {
        open_dict_setup();
    }
}

/// Strg+Alt+D: diktiert in das Programm im Vordergrund (oder ins Vorleser-Fenster).
pub(super) fn dictate_anywhere() {
    let foreground = typing::foreground();
    if window::visible() != Some(foreground)
        && with_app(|app| app.dictation.is_none()) == Some(true)
        && typing::foreground_is_elevated()
    {
        // Windows lässt Tastatureingaben in Fenster mit höheren Rechten nicht durch.
        with_app(|app| tray::balloon(app.hwnd, APP_NAME_TEXT, t("app.elevated_window")));
        return;
    }
    let target = if window::visible() == Some(foreground) {
        DictTarget::Window
    } else {
        DictTarget::Program(foreground.0 as isize)
    };
    let needs_setup = with_app(|app| {
        let target = if app.dictation.is_some() {
            app.dict_target
        } else {
            target
        };
        !app.toggle_dictation_to(target)
    });
    if needs_setup == Some(true) {
        open_dict_setup();
    }
}

pub(super) fn open_dict_setup() {
    dictsetup::open(window::visible(), |_| {
        settings::refresh_dictation();
        with_app(|app| app.show_assistant());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_and_closes_dictation_bar_without_recording() {
        dictbar::show(APP_NAME_TEXT, false, None, on_dictbar_action);
        assert!(dictbar::visible());
        dictbar::hide();
        assert!(!dictbar::visible());
    }
}
