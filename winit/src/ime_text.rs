//! Text translation for the Android input method bridge.
//!
//! The platform reports the whole content of the hidden editor, including the
//! composing region, while iced expects incremental preedit and commit events.
//! Keeping this logic free of JNI lets it run as host unit tests.

use std::ops::Range;

use crate::core::keyboard;
use crate::core::keyboard::key;
use crate::core::{Event, input_method};

/// Turns the editor contents into the events iced widgets understand.
pub(crate) fn translate(
    mirror: &mut String,
    preedit: &mut Option<String>,
    text: &str,
    selection_start: i32,
    selection_end: i32,
    composing_start: i32,
    composing_end: i32,
) -> Vec<Event> {
    let mut events = Vec::new();

    let Some((start, end)) = composition(text, composing_start, composing_end)
    else {
        if preedit.take().is_some() {
            events.push(Event::InputMethod(input_method::Event::Preedit(
                String::new(),
                None,
            )));
        }

        if text != mirror.as_str() {
            let (deleted, inserted) = difference(mirror, text);

            log::debug!(
                "Android IME: edit deleted={deleted} inserted={inserted:?}"
            );

            for _ in 0..deleted {
                events.push(named_key(
                    key::Named::Backspace,
                    key::Code::Backspace,
                ));
            }

            push_insert(&mut events, inserted);

            *mirror = text.to_owned();
        }

        return events;
    };

    let content = text[start..end].to_owned();

    if preedit.as_deref() == Some(content.as_str()) {
        return events;
    }

    let selection = selection(text, selection_start, selection_end, start, end);

    log::debug!("Android IME: preedit {content:?}");

    *preedit = Some(content.clone());

    events.push(Event::InputMethod(input_method::Event::Preedit(
        content, selection,
    )));

    events
}

fn composition(text: &str, start: i32, end: i32) -> Option<(usize, usize)> {
    if start < 0 || end <= start {
        return None;
    }

    let start = utf16_to_byte(text, usize::try_from(start).ok()?)?;
    let end = utf16_to_byte(text, usize::try_from(end).ok()?)?;

    Some((start, end))
}

fn selection(
    text: &str,
    selection_start: i32,
    selection_end: i32,
    start: usize,
    end: usize,
) -> Option<Range<usize>> {
    if selection_start < 0 || selection_end < selection_start {
        return None;
    }

    let selection_start =
        utf16_to_byte(text, usize::try_from(selection_start).ok()?)?;
    let selection_end =
        utf16_to_byte(text, usize::try_from(selection_end).ok()?)?;

    if selection_start < start || selection_end > end {
        return None;
    }

    Some((selection_start - start)..(selection_end - start))
}

/// Converts a Java UTF-16 index into a byte offset.
fn utf16_to_byte(text: &str, index: usize) -> Option<usize> {
    let mut utf16 = 0;

    for (byte, character) in text.char_indices() {
        if utf16 == index {
            return Some(byte);
        }

        utf16 += character.len_utf16();

        if utf16 > index {
            return None;
        }
    }

    (utf16 == index).then_some(text.len())
}

/// Returns how many characters were removed and the text that was inserted.
fn difference<'a>(old: &str, new: &'a str) -> (usize, &'a str) {
    let old: Vec<char> = old.chars().collect();
    let new_chars: Vec<char> = new.chars().collect();

    let mut prefix = 0;
    while prefix < old.len()
        && prefix < new_chars.len()
        && old[prefix] == new_chars[prefix]
    {
        prefix += 1;
    }

    let mut suffix = 0;
    while suffix < old.len() - prefix
        && suffix < new_chars.len() - prefix
        && old[old.len() - 1 - suffix]
            == new_chars[new_chars.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let deleted = old.len() - prefix - suffix;

    let inserted_start = new
        .char_indices()
        .nth(prefix)
        .map(|(index, _)| index)
        .unwrap_or(new.len());
    let inserted_end = new
        .char_indices()
        .nth(new_chars.len() - suffix)
        .map(|(index, _)| index)
        .unwrap_or(new.len());

    (deleted, &new[inserted_start..inserted_end])
}

fn push_insert(events: &mut Vec<Event>, inserted: &str) {
    let mut remaining = inserted;

    while let Some(index) = remaining.find('\n') {
        let (text, rest) = remaining.split_at(index);

        if !text.is_empty() {
            events.push(Event::InputMethod(input_method::Event::Commit(
                text.to_owned(),
            )));
        }

        events.push(named_key(key::Named::Enter, key::Code::Enter));

        remaining = &rest[1..];
    }

    if !remaining.is_empty() {
        events.push(Event::InputMethod(input_method::Event::Commit(
            remaining.to_owned(),
        )));
    }
}

fn named_key(named: key::Named, code: key::Code) -> Event {
    let key = keyboard::Key::Named(named);

    Event::Keyboard(keyboard::Event::KeyPressed {
        key: key.clone(),
        modified_key: key,
        physical_key: key::Physical::Code(code),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::default(),
        text: None,
        repeat: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commits(events: &[Event]) -> Vec<String> {
        events
            .iter()
            .filter_map(|event| match event {
                Event::InputMethod(input_method::Event::Commit(text)) => {
                    Some(text.clone())
                }
                _ => None,
            })
            .collect()
    }

    fn preedits(events: &[Event]) -> Vec<(String, Option<Range<usize>>)> {
        events
            .iter()
            .filter_map(|event| match event {
                Event::InputMethod(input_method::Event::Preedit(
                    content,
                    selection,
                )) => Some((content.clone(), selection.clone())),
                _ => None,
            })
            .collect()
    }

    fn backspaces(events: &[Event]) -> usize {
        events
            .iter()
            .filter(|event| {
                matches!(
                    event,
                    Event::Keyboard(keyboard::Event::KeyPressed {
                        key: keyboard::Key::Named(key::Named::Backspace),
                        ..
                    })
                )
            })
            .count()
    }

    #[test]
    fn utf16_indices_map_to_byte_offsets() {
        let text = "a你😀b";

        assert_eq!(utf16_to_byte(text, 0), Some(0));
        assert_eq!(utf16_to_byte(text, 1), Some(1));
        assert_eq!(utf16_to_byte(text, 2), Some(4));
        assert_eq!(utf16_to_byte(text, 4), Some(8));
        assert_eq!(utf16_to_byte(text, 5), Some(9));
        assert_eq!(utf16_to_byte(text, 3), None);
        assert_eq!(utf16_to_byte(text, 6), None);
    }

    #[test]
    fn cjk_composition_produces_preedit_then_commit() {
        let mut mirror = String::new();
        let mut preedit = None;

        let events = translate(&mut mirror, &mut preedit, "n", 1, 1, 0, 1);
        assert_eq!(preedits(&events), vec![("n".to_owned(), Some(1..1))]);
        assert!(commits(&events).is_empty());

        let events = translate(&mut mirror, &mut preedit, "ni", 2, 2, 0, 2);
        assert_eq!(preedits(&events), vec![("ni".to_owned(), Some(2..2))]);
        assert!(commits(&events).is_empty());

        let events = translate(&mut mirror, &mut preedit, "你好", 2, 2, -1, -1);
        assert_eq!(commits(&events), vec!["你好".to_owned()]);
        assert_eq!(mirror, "你好");
        assert_eq!(preedit, None);
    }

    #[test]
    fn cancelling_composition_clears_the_preedit() {
        let mut mirror = String::new();
        let mut preedit = None;

        let _ = translate(&mut mirror, &mut preedit, "ni", 2, 2, 0, 2);

        let events = translate(&mut mirror, &mut preedit, "", 0, 0, -1, -1);

        assert_eq!(preedits(&events), vec![(String::new(), None)]);
        assert!(commits(&events).is_empty());
        assert_eq!(mirror, "");
    }

    #[test]
    fn typing_appends_only_the_new_text() {
        let mut mirror = String::new();
        let mut preedit = None;

        let events = translate(&mut mirror, &mut preedit, "a", 1, 1, -1, -1);
        assert_eq!(commits(&events), vec!["a".to_owned()]);

        let events = translate(&mut mirror, &mut preedit, "ab", 2, 2, -1, -1);
        assert_eq!(commits(&events), vec!["b".to_owned()]);
        assert_eq!(mirror, "ab");
    }

    #[test]
    fn deleting_sends_backspaces() {
        let mut mirror = "abc".to_owned();
        let mut preedit = None;

        let events = translate(&mut mirror, &mut preedit, "ab", 2, 2, -1, -1);

        assert_eq!(backspaces(&events), 1);
        assert!(commits(&events).is_empty());
        assert_eq!(mirror, "ab");
    }

    #[test]
    fn replacing_sends_backspaces_then_the_insertion() {
        let mut mirror = "abc".to_owned();
        let mut preedit = None;

        let events = translate(&mut mirror, &mut preedit, "abd", 3, 3, -1, -1);

        assert_eq!(backspaces(&events), 1);
        assert_eq!(commits(&events), vec!["d".to_owned()]);
        assert_eq!(mirror, "abd");
    }

    #[test]
    fn newlines_become_enter_events() {
        let mut mirror = String::new();
        let mut preedit = None;

        let events =
            translate(&mut mirror, &mut preedit, "ab\ncd", 5, 5, -1, -1);

        assert_eq!(commits(&events), vec!["ab".to_owned(), "cd".to_owned()]);
        assert!(events.iter().any(|event| matches!(
            event,
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key::Named::Enter),
                ..
            })
        )));
    }

    #[test]
    fn unchanged_text_produces_nothing() {
        let mut mirror = "你的".to_owned();
        let mut preedit = None;

        let events = translate(&mut mirror, &mut preedit, "你的", 2, 2, -1, -1);

        assert!(events.is_empty());
    }
}
