//! The functions of the WebAssembly module.
//!
//! A page and the module share the module's memory and nothing else. To
//! open a file, a page asks `pmd_input` for room, writes the file there and
//! calls `pmd_open`. Every function leaves its answer in one buffer, which
//! `pmd_result` and `pmd_result_len` give, and returns 1, or 0 if the
//! answer is a message that says what went wrong. The buffer holds until
//! the next call.

use std::cell::RefCell;

use crate::Viewer;

#[derive(Default)]
struct State {
    viewer: Viewer,
    input: Vec<u8>,
    result: Vec<u8>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// Runs `answer` on the open file and keeps what it gives.
fn reply(answer: impl FnOnce(&mut State) -> Result<Vec<u8>, String>) -> u32 {
    STATE.with_borrow_mut(|state| {
        let (result, ok) = match answer(state) {
            Ok(result) => (result, 1),
            Err(message) => (message.into_bytes(), 0),
        };
        state.result = result;
        ok
    })
}

fn none(what: &str) -> String {
    format!("the open document has no {what} with that number")
}

/// Gives room for a file of `len` bytes.
#[unsafe(no_mangle)]
pub extern "C" fn pmd_input(len: usize) -> *mut u8 {
    STATE.with_borrow_mut(|state| {
        state.input.clear();
        state.input.resize(len, 0);
        state.input.as_mut_ptr()
    })
}

/// Where the answer of the last call is.
#[unsafe(no_mangle)]
pub extern "C" fn pmd_result() -> *const u8 {
    STATE.with_borrow(|state| state.result.as_ptr())
}

/// How many bytes the answer of the last call has.
#[unsafe(no_mangle)]
pub extern "C" fn pmd_result_len() -> usize {
    STATE.with_borrow(|state| state.result.len())
}

/// Opens the file that the room of `pmd_input` holds: [`Viewer::open`].
#[unsafe(no_mangle)]
pub extern "C" fn pmd_open() -> u32 {
    reply(|state| {
        let input = std::mem::take(&mut state.input);
        let source = String::from_utf8(input).map_err(|_| "the file is not UTF-8 text")?;
        Ok(state.viewer.open(source).into_bytes())
    })
}

/// A page as SVG: [`Viewer::page`].
#[unsafe(no_mangle)]
pub extern "C" fn pmd_page(index: usize) -> u32 {
    reply(|state| {
        let page = state.viewer.page(index).ok_or_else(|| none("page"))?;
        Ok(page.into_bytes())
    })
}

/// The words and links of a page as JSON: [`Viewer::text`].
#[unsafe(no_mangle)]
pub extern "C" fn pmd_text(index: usize) -> u32 {
    reply(|state| {
        let text = state.viewer.text(index).ok_or_else(|| none("page"))?;
        Ok(text.into_bytes())
    })
}

/// The font file of a face: [`Viewer::face`].
#[unsafe(no_mangle)]
pub extern "C" fn pmd_face(index: usize) -> u32 {
    reply(|state| state.viewer.face(index).ok_or_else(|| none("face")))
}

/// The pages as a PDF file: [`Viewer::pdf`].
#[unsafe(no_mangle)]
pub extern "C" fn pmd_pdf() -> u32 {
    reply(|state| state.viewer.pdf())
}

/// The structure of the document as JSON: [`Viewer::json`].
#[unsafe(no_mangle)]
pub extern "C" fn pmd_json() -> u32 {
    reply(|state| state.viewer.json().map(String::into_bytes))
}

/// The file with its layout recorded: [`Viewer::recorded`].
#[unsafe(no_mangle)]
pub extern "C" fn pmd_recorded() -> u32 {
    reply(|state| state.viewer.recorded().map(String::into_bytes))
}

/// The open file with a form field filled in: [`Viewer::fill`]. The room of
/// `pmd_input` holds the name of the field, a line end and the value.
#[unsafe(no_mangle)]
pub extern "C" fn pmd_fill() -> u32 {
    reply(|state| {
        let input = std::mem::take(&mut state.input);
        let input = String::from_utf8(input).map_err(|_| "the value is not UTF-8 text")?;
        let (name, value) = input.split_once('\n').unwrap_or((&input, ""));
        state.viewer.fill(name, value).map(String::into_bytes)
    })
}

/// The open file with its tables worked out again: [`Viewer::recalculate`].
#[unsafe(no_mangle)]
pub extern "C" fn pmd_recalculate() -> u32 {
    reply(|state| state.viewer.recalculate().map(String::into_bytes))
}

/// The layout section that the pages give: [`Viewer::record`].
#[unsafe(no_mangle)]
pub extern "C" fn pmd_record() -> u32 {
    reply(|state| {
        let record = state.viewer.record().ok_or("no document is open")?;
        Ok(record.into_bytes())
    })
}
