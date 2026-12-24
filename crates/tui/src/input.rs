//! What the user types, clicks and pastes, read from the terminal.
//!
//! A Windows console says less of it than other terminals do: a paste arrives as the keys
//! that would type it, and a character typed with AltGr as one typed with Ctrl and Alt. Both
//! are made here what they are elsewhere, so the line breaks of a paste are not Enter and
//! the character is text.

use std::io;
use std::thread;
use std::time::Duration;

use ratatui::crossterm::event::{self, Event as Input, KeyCode, KeyEvent, KeyModifiers};
use smol::channel::{Receiver, unbounded};

/// The most time between two keys of a paste: nobody types two that fast.
const PASTED_WITHIN: Duration = Duration::from_millis(2);

/// The most time between two parts of a long paste.
const PASTE_RESUMES_WITHIN: Duration = Duration::from_millis(20);

/// The fewest characters, that fast after one another, that are a paste.
const LEAST_PASTED: usize = 3;

/// What AltGr is on Windows.
const ALT_GR: KeyModifiers = KeyModifiers::CONTROL.union(KeyModifiers::ALT);

/// Read the terminal's input on a thread of its own; it ends once the terminal is gone.
pub fn read() -> Receiver<Input> {
    let (inputs, incoming) = unbounded();
    thread::spawn(move || {
        while let Ok(read) = next() {
            for input in read {
                if inputs.send_blocking(input).is_err() {
                    return;
                }
            }
        }
    });
    incoming
}

/// Wait for what the user does next.
fn next() -> io::Result<Vec<Input>> {
    if cfg!(windows) {
        return next_of_console(event_within);
    }
    Ok(vec![event::read()?])
}

/// The terminal's next event; `None` when none comes `within` the time given.
fn event_within(within: Option<Duration>) -> io::Result<Option<Input>> {
    if let Some(within) = within
        && !event::poll(within)?
    {
        return Ok(None);
    }
    event::read().map(Some)
}

/// What the user does next in a Windows console, whose events `event_within` gives: a paste,
/// and what ended it, or what was typed or clicked.
fn next_of_console(mut event_within: impl FnMut(Option<Duration>) -> io::Result<Option<Input>>) -> io::Result<Vec<Input>> {
    let (mut typed, mut text) = (Vec::new(), String::new());
    loop {
        let within = match typed.len() {
            0 => None,
            1..LEAST_PASTED => Some(PASTED_WITHIN),
            _ => Some(PASTE_RESUMES_WITHIN),
        };
        let Some(input) = event_within(within)? else {
            return Ok(pasted_or_typed(typed, text));
        };
        let input = without_alt_gr(input);
        if input.is_key_release() {
            continue;
        }
        let Some(character) = character_of(&input) else {
            let mut read = pasted_or_typed(typed, text);
            read.push(input);
            return Ok(read);
        };
        typed.push(input);
        text.push(character);
    }
}

/// The keys `typed`, or the paste of `text` that so many of them are.
fn pasted_or_typed(typed: Vec<Input>, text: String) -> Vec<Input> {
    match typed.len() >= LEAST_PASTED {
        true => vec![Input::Paste(text)],
        false => typed,
    }
}

/// The character `input` puts into a text.
fn character_of(input: &Input) -> Option<char> {
    let key = input.as_key_event()?;
    match key.code {
        KeyCode::Char(character) if !key.modifiers.intersects(ALT_GR) => Some(character),
        KeyCode::Enter if key.modifiers.is_empty() => Some('\n'),
        KeyCode::Tab if key.modifiers.is_empty() => Some('\t'),
        _ => None,
    }
}

/// `input` without the Ctrl and Alt that stand for AltGr. With both really held, a key is
/// said to be its letter or digit, which no keyboard needs AltGr for.
fn without_alt_gr(input: Input) -> Input {
    match input {
        Input::Key(key @ KeyEvent { code: KeyCode::Char(character), .. }) if key.modifiers.contains(ALT_GR) && !character.is_ascii_alphanumeric() => {
            Input::Key(KeyEvent { modifiers: key.modifiers.difference(ALT_GR), ..key })
        }
        _ => input,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use ratatui::crossterm::event::KeyEventKind;

    use super::*;

    /// How long a person takes from one key to the next, at the fastest.
    const TYPING: Duration = Duration::from_millis(30);

    /// A key pressed and let go, `after` the one before.
    fn key(after: Duration, code: KeyCode, modifiers: KeyModifiers) -> [(Duration, Input); 2] {
        let pressed = KeyEvent::new(code, modifiers);
        [(after, Input::Key(pressed)), (Duration::ZERO, Input::Key(KeyEvent { kind: KeyEventKind::Release, ..pressed }))]
    }

    /// The keys of `text`, `apart` from one another.
    fn keys(text: &str, apart: Duration) -> Vec<(Duration, Input)> {
        let code = |character| match character {
            '\n' => KeyCode::Enter,
            '\t' => KeyCode::Tab,
            _ => KeyCode::Char(character),
        };
        text.chars().flat_map(|character| key(apart, code(character), KeyModifiers::NONE)).collect()
    }

    /// What is made of `events`, each said after the time it has.
    fn read(events: impl IntoIterator<Item = (Duration, Input)>) -> Vec<Input> {
        let mut events: VecDeque<_> = events.into_iter().collect();
        let mut read = Vec::new();
        while !events.is_empty() {
            read.extend(
                next_of_console(|within| match events.front() {
                    Some((after, _)) if within.is_none_or(|within| *after <= within) => Ok(events.pop_front().map(|(_, input)| input)),
                    _ => Ok(None),
                })
                .unwrap(),
            );
        }
        read
    }

    fn pressed(code: KeyCode, modifiers: KeyModifiers) -> Input {
        Input::Key(KeyEvent::new(code, modifiers))
    }

    #[test]
    fn a_line_break_in_a_paste_is_not_enter() {
        let text = "fn main() {\n\trun();\n}\n";
        assert_eq!(read(keys(text, Duration::ZERO)), [Input::Paste(text.into())]);
    }

    #[test]
    fn a_paste_goes_on_after_a_pause_and_ends_with_another_key() {
        let mut events = keys("one\n", Duration::ZERO);
        events.extend(key(PASTE_RESUMES_WITHIN, KeyCode::Enter, KeyModifiers::NONE));
        events.extend(key(TYPING, KeyCode::Enter, KeyModifiers::NONE));
        events.extend(key(TYPING, KeyCode::Char('t'), KeyModifiers::NONE));
        events.extend(keys("wo", Duration::ZERO));
        events.extend(key(Duration::ZERO, KeyCode::Up, KeyModifiers::NONE));
        let up = pressed(KeyCode::Up, KeyModifiers::NONE);
        assert_eq!(read(events), [Input::Paste("one\n\n".into()), pressed(KeyCode::Enter, KeyModifiers::NONE), Input::Paste("two".into()), up]);
    }

    #[test]
    fn what_is_typed_stays_keys() {
        let typed: Vec<_> = "ls -l".chars().map(|character| pressed(KeyCode::Char(character), KeyModifiers::NONE)).collect();
        assert_eq!(read(keys("ls -l", TYPING)), typed);
        let enter = pressed(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(read(keys("y\n", Duration::ZERO)), [pressed(KeyCode::Char('y'), KeyModifiers::NONE), enter]);
    }

    #[test]
    fn a_character_typed_with_alt_gr_is_text_and_a_shortcut_stays_one() {
        let both = |character| read(key(TYPING, KeyCode::Char(character), ALT_GR));
        assert_eq!(both('@'), [pressed(KeyCode::Char('@'), KeyModifiers::NONE)]);
        assert_eq!(both('ą'), [pressed(KeyCode::Char('ą'), KeyModifiers::NONE)]);
        assert_eq!(both('b'), [pressed(KeyCode::Char('b'), ALT_GR)]);
        let ctrl = read(key(TYPING, KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert_eq!(ctrl, [pressed(KeyCode::Char('s'), KeyModifiers::CONTROL)]);
    }
}
