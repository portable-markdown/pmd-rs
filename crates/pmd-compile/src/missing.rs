//! The notes on the characters that no built-in font has.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use pmd_font::{is_hidden, named};
use pmd_parser::Block;

use crate::look::texts;
use crate::read::Note;

/// How many characters have a note each. A text with more of them is likely
/// in a language that the fonts are not for, and has one note on the rest.
const NOTED: usize = 10;

/// How many lines a note names besides its own. If there are more, it gives
/// their number.
const NAMED: usize = 4;

/// A note for each of the characters `missing`, on the first line of the
/// Markdown file that shows it. The note says what the page has in its place
/// and names the other lines.
pub(crate) fn notes(missing: &BTreeSet<char>, blocks: &[Block], markdown: &str) -> Vec<Note> {
    let mut places = places(missing, blocks, markdown);
    // U+3000 is a space, and the page has one.
    places.retain(|(ch, _)| *ch != '\u{3000}');
    places.sort_by_key(|(_, lines)| lines[0]);
    let rest = match places.len() > NOTED + 1 {
        true => places.split_off(NOTED),
        false => Vec::new(),
    };
    let mut notes: Vec<Note> = places.iter().map(|(ch, lines)| note(*ch, lines)).collect();
    let last = rest.iter().filter_map(|(_, lines)| lines.last()).max();
    if let (Some((_, lines)), Some(last)) = (rest.first(), last) {
        let line = lines[0];
        let mut text = format!("{} more characters are in no built-in font", rest.len());
        if *last > line {
            text.push_str(&format!(", from here to line {last}"));
        }
        notes.push(Note { line, text });
    }
    notes
}

fn note(ch: char, lines: &[usize]) -> Note {
    let shown = match is_hidden(ch) {
        true => "nothing for it",
        false => "a box with its number",
    };
    let mut text = format!("no built-in font has {}: the page shows {shown}", named(ch));
    match &lines[1..] {
        [] => {}
        [line] => text.push_str(&format!(", here and on line {line}")),
        [lines @ .., last] if lines.len() < NAMED => {
            let lines: Vec<String> = lines.iter().map(usize::to_string).collect();
            let lines = lines.join(", ");
            text.push_str(&format!(", here and on lines {lines} and {last}"));
        }
        lines => text.push_str(&format!(", here and on {} other lines", lines.len())),
    }
    Note {
        line: lines[0],
        text,
    }
}

/// The lines of the Markdown file that show each of the characters `missing`.
fn places(missing: &BTreeSet<char>, blocks: &[Block], markdown: &str) -> Vec<(char, Vec<usize>)> {
    if missing.is_empty() {
        return Vec::new();
    }
    // Which of them each block of text or table row has, by the line that it
    // starts on. It ends where the next one starts.
    let mut held: BTreeMap<usize, BTreeSet<char>> = BTreeMap::new();
    texts(blocks, &mut |line, _, text| {
        let held = held.entry(line).or_default();
        held.extend(text.chars().filter(|ch| missing.contains(ch)));
    });
    let mut places: Vec<(char, Vec<usize>)> = Vec::new();
    let mut known: HashMap<char, usize> = HashMap::new();
    let mut add = |ch: char, line: usize| {
        let place = *known.entry(ch).or_insert_with(|| {
            places.push((ch, Vec::new()));
            places.len() - 1
        });
        let lines = &mut places[place].1;
        if lines.last() != Some(&line) {
            lines.push(line);
        }
    };
    let mut lines = (1..).zip(markdown.split('\n')).peekable();
    let mut starts = held.keys().skip(1);
    for (&start, held) in &held {
        let end = starts.next().copied().unwrap_or(usize::MAX);
        let mut lost = held.clone();
        while let Some((line, text)) = lines.next_if(|(line, _)| *line < end) {
            if line < start || held.is_empty() {
                continue;
            }
            for ch in text.chars().filter(|ch| held.contains(ch)) {
                lost.remove(&ch);
                add(ch, line);
            }
        }
        // One that the file has in other words, such as `&#1;`.
        lost.into_iter().for_each(|ch| add(ch, start));
    }
    places
}
