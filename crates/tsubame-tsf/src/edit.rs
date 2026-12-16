//! What tsubame does to an application's document.
//!
//! Every function here that takes an edit cookie (`ec`) must be called from
//! inside an edit session, which is the only time the framework allows a
//! text service to read or change a document. The service requests a
//! session and the framework calls back when the application grants it
//! (`service::Core::edit`); nothing here is reachable from a key event
//! directly.
//!
//! The functions are small and return the failing `HRESULT` so that the
//! caller can decide what a failure means; none of them keeps state.

use core::ffi::c_void;
use core::ptr;

use tsubame_frontend::{Policy, Preedit, SpanStyle};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Variant::{VARIANT, VT_UNKNOWN, VariantClear};
use windows_sys::Win32::UI::TextServices::{
    GUID_COMPARTMENT_EMPTYCONTEXT, GUID_COMPARTMENT_KEYBOARD_DISABLED, GUID_PROP_ATTRIBUTE,
    GUID_PROP_INPUTSCOPE, IS_ALPHANUMERIC_PIN, IS_ALPHANUMERIC_PIN_SET, IS_NUMERIC_PASSWORD,
    IS_NUMERIC_PIN, IS_PASSWORD, IS_PRIVATE, InputScope, TF_AE_NONE, TF_ANCHOR_END,
    TF_ANCHOR_START, TF_DEFAULT_SELECTION, TF_IAS_QUERYONLY, TF_SELECTION, TF_SELECTIONSTYLE,
    TS_SD_READONLY, TS_SS_TRANSITORY, TS_STATUS,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GWL_STYLE, GetClassNameW, GetWindowLongW};

use crate::com::{
    E_FAIL, GUID, HRESULT, HWND, ITfCompartment, ITfCompartmentMgr, ITfComposition, ITfContext,
    ITfContextComposition, ITfContextView, ITfInputScope, ITfInsertAtSelection, ITfProperty,
    ITfRange, ITfReadOnlyProperty, Interface, RECT, check, variant_as_i32, variant_i32,
};
use crate::diff;
use crate::trace::{self, Counter};

/// Input scopes of fields that hold secrets: passwords, PINs, and the field
/// where a new PIN with letters is set (`IS_ALPHANUMERIC_PIN_SET`, missing
/// here until the security review of 2026-12-12).
const SECRET_SCOPES: [InputScope; 5] = [
    IS_PASSWORD,
    IS_NUMERIC_PASSWORD,
    IS_NUMERIC_PIN,
    IS_ALPHANUMERIC_PIN,
    IS_ALPHANUMERIC_PIN_SET,
];

/// What the input scopes an application declares for a place mean.
fn policy_of_scopes(scopes: &[InputScope]) -> Policy {
    if scopes.iter().any(|scope| SECRET_SCOPES.contains(scope)) {
        Policy::Disabled
    } else if scopes.contains(&IS_PRIVATE) {
        Policy::Private
    } else {
        Policy::Normal
    }
}

/// The style bit of an edit control that hides what is typed.
const ES_PASSWORD: i32 = 0x20;

/// The display attributes as the numbers ("atoms") the framework knows
/// them by in this process. Zero means the attribute could not be
/// registered and is not applied.
#[derive(Debug, Clone, Copy, Default)]
pub struct Atoms {
    /// Typed, not converted.
    pub input: u32,
    /// Converted.
    pub converted: u32,
    /// The focused segment.
    pub focused: u32,
    /// Converted, and the model was unsure of it.
    pub unsure: u32,
    /// Converted, and the model changed it.
    pub model: u32,
    /// Converted, the model changed it and was unsure of it.
    pub model_unsure: u32,
    /// The focused segment, and the model changed it.
    pub focused_model: u32,
}

impl Atoms {
    /// The attribute of a span of `style`, `model` if it shows what the
    /// language model changed.
    pub fn of(&self, style: SpanStyle, model: bool) -> u32 {
        match (style, model) {
            (SpanStyle::Input, false) => self.input,
            (SpanStyle::Converted, false) => self.converted,
            (SpanStyle::Focused, false) => self.focused,
            (SpanStyle::Unsure, false) => self.unsure,
            (SpanStyle::Input | SpanStyle::Converted, true) => self.model,
            (SpanStyle::Unsure, true) => self.model_unsure,
            (SpanStyle::Focused, true) => self.focused_model,
        }
    }
}

/// A composition tsubame started in a document.
#[derive(Debug, Clone)]
pub struct Doc {
    /// The document.
    pub context: ITfContext,
    /// The composition.
    pub composition: ITfComposition,
    /// The composition was started over text that was already in the
    /// document (a reconversion). Its text is then written only where it
    /// changes, and not at all while it reads as the document does, so that
    /// whatever is not changed keeps its formatting ([`diff::changed`]).
    pub in_place: bool,
}

/// Whether two references are to the same context.
pub fn same_context(a: &ITfContext, b: &ITfContext) -> bool {
    a.as_raw() == b.as_raw()
}

fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn range_of(composition: &ITfComposition) -> Result<ITfRange, HRESULT> {
    let mut raw = ptr::null_mut();
    // SAFETY: the out-pointer is valid; on success it holds a range with a
    // reference for us.
    unsafe {
        check(composition.GetRange(&mut raw))?;
        ITfRange::from_raw(raw).ok_or(E_FAIL)
    }
}

fn clone_range(range: &ITfRange) -> Result<ITfRange, HRESULT> {
    let mut raw = ptr::null_mut();
    // SAFETY: as in `range_of`.
    unsafe {
        check(range.Clone(&mut raw))?;
        ITfRange::from_raw(raw).ok_or(E_FAIL)
    }
}

fn attribute_property(context: &ITfContext) -> Result<ITfProperty, HRESULT> {
    let mut raw = ptr::null_mut();
    // SAFETY: the identifier and the out-pointer are valid; on success the
    // result is a property with a reference for us.
    unsafe {
        check(context.GetProperty(&GUID_PROP_ATTRIBUTE, &mut raw))?;
        ITfProperty::from_raw(raw).ok_or(E_FAIL)
    }
}

/// Puts the cursor at the end of `range`.
fn cursor_to_end(ec: u32, context: &ITfContext, range: &ITfRange) -> Result<(), HRESULT> {
    let caret = clone_range(range)?;
    // SAFETY: `ec` is the cookie of the running edit session.
    unsafe {
        check(caret.Collapse(ec, TF_ANCHOR_END))?;
    }
    select(ec, context, &caret)
}

/// Makes `caret` the selection of `context`.
fn select(ec: u32, context: &ITfContext, caret: &ITfRange) -> Result<(), HRESULT> {
    // SAFETY: `ec` is the cookie of the running edit session; the
    // selection structure points to a live range for the duration of the
    // call.
    unsafe {
        let selection = TF_SELECTION {
            range: caret.as_raw(),
            style: TF_SELECTIONSTYLE {
                ase: TF_AE_NONE,
                fInterimChar: 0,
            },
        };
        check(context.SetSelection(ec, 1, &selection))
    }
}

/// Inserts final text at the cursor and moves the cursor behind it.
pub fn insert_text(ec: u32, context: &ITfContext, text: &[u16]) -> Result<(), HRESULT> {
    let insert: ITfInsertAtSelection = context.cast()?;
    let mut raw = ptr::null_mut();
    // SAFETY: `text` is valid for `text.len()` units; the out-pointer is
    // valid and receives a range with a reference for us.
    let range = unsafe {
        check(insert.InsertTextAtSelection(ec, 0, text.as_ptr(), text.len() as i32, &mut raw))?;
        ITfRange::from_raw(raw).ok_or(E_FAIL)?
    };
    cursor_to_end(ec, context, &range)
}

/// Starts a composition at the cursor. `sink` is the object the framework
/// tells when the application ends the composition.
///
/// # Safety
/// `sink` must be a live `ITfCompositionSink`.
pub unsafe fn start_composition(
    ec: u32,
    context: &ITfContext,
    sink: *mut c_void,
) -> Result<ITfComposition, HRESULT> {
    let insert: ITfInsertAtSelection = context.cast()?;
    let compositions: ITfContextComposition = context.cast()?;
    let mut raw = ptr::null_mut();
    // SAFETY: with TF_IAS_QUERYONLY nothing is inserted and the text
    // pointer is not read; the out-pointers are valid. `sink` is a live
    // sink object, of which the framework takes its own reference.
    unsafe {
        check(insert.InsertTextAtSelection(ec, TF_IAS_QUERYONLY, ptr::null(), 0, &mut raw))?;
        let range = ITfRange::from_raw(raw).ok_or(E_FAIL)?;
        let mut composition = ptr::null_mut();
        check(compositions.StartComposition(ec, range.as_raw(), sink, &mut composition))?;
        // The application may refuse: success with no composition.
        ITfComposition::from_raw(composition).ok_or(E_FAIL)
    }
}

/// Starts a composition over `text`, final text that was inserted before,
/// if that is what stands right in front of the cursor with nothing
/// selected. Nothing in the document is changed; what the composition
/// shows is set afterwards ([`render`]). An error means the text is not
/// there (any more), or the application would not say or would not start
/// a composition; the document is as it was.
///
/// # Safety
/// `sink` must be a live `ITfCompositionSink`.
pub unsafe fn start_composition_over(
    ec: u32,
    context: &ITfContext,
    text: &[u16],
    sink: *mut c_void,
) -> Result<ITfComposition, HRESULT> {
    let compositions: ITfContextComposition = context.cast()?;
    let len = i32::try_from(text.len()).map_err(|_| E_FAIL)?;
    if len == 0 {
        return Err(E_FAIL);
    }
    let range = selection(ec, context)?;
    let mut empty = 0;
    let mut moved = 0;
    // One unit more than the text: if the application has more to give
    // than was asked for, what is there is something else.
    let mut found = vec![0u16; text.len() + 1];
    let mut got = 0u32;
    // SAFETY: `ec` is the running session's cookie; the out-pointers are
    // valid, and `found` is valid for the length that is passed. `sink`
    // is a live sink object, of which the framework takes its own
    // reference.
    unsafe {
        check(range.IsEmpty(ec, &mut empty))?;
        if empty == 0 {
            // Something is selected: typing would replace it, and so
            // would we.
            return Err(E_FAIL);
        }
        check(range.ShiftStart(ec, -len, &mut moved, ptr::null()))?;
        if moved != -len {
            return Err(E_FAIL);
        }
        check(range.GetText(ec, 0, found.as_mut_ptr(), found.len() as u32, &mut got))?;
        if found.get(..got as usize) != Some(text) {
            return Err(E_FAIL);
        }
        let mut composition = ptr::null_mut();
        check(compositions.StartComposition(ec, range.as_raw(), sink, &mut composition))?;
        ITfComposition::from_raw(composition).ok_or(E_FAIL)
    }
}

/// The selection of `context` (a caret is an empty one).
pub fn selection(ec: u32, context: &ITfContext) -> Result<ITfRange, HRESULT> {
    let mut selection = TF_SELECTION::default();
    let mut fetched = 0;
    // SAFETY: there is room for the one selection asked for; `fetched` is
    // valid for writes. A returned range comes with a reference for us.
    unsafe {
        check(context.GetSelection(ec, TF_DEFAULT_SELECTION, 1, &mut selection, &mut fetched))?;
        let range = ITfRange::from_raw(selection.range).ok_or(E_FAIL)?;
        if fetched == 0 {
            return Err(E_FAIL);
        }
        Ok(range)
    }
}

/// The context `range` belongs to.
pub fn context_of(range: &ITfRange) -> Result<ITfContext, HRESULT> {
    let mut raw = ptr::null_mut();
    // SAFETY: the out-pointer is valid; on success it holds a context with
    // a reference for us.
    unsafe {
        check(range.GetContext(&mut raw))?;
        ITfContext::from_raw(raw).ok_or(E_FAIL)
    }
}

/// The text of a document around a range, for a reconversion.
#[derive(Clone)]
pub struct Around {
    /// The range that was read: `range` and what was read on each side.
    pub whole: ITfRange,
    /// Its text, UTF-16.
    pub text: Vec<u16>,
    /// Where `range` starts in it, in UTF-16 units.
    pub start: usize,
    /// Where it ends.
    pub end: usize,
}

impl core::fmt::Debug for Around {
    // The text of a document is as private as what is typed: only its
    // length.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Around")
            .field("text_units", &self.text.len())
            .field("start", &self.start)
            .field("end", &self.end)
            .finish_non_exhaustive()
    }
}

/// Reads `range` (at most `most` UTF-16 units) and up to `around` units
/// on each side of it. Nothing is changed. An error if `range` is longer,
/// or the application would not say.
pub fn read_around(
    ec: u32,
    range: &ITfRange,
    around: usize,
    most: usize,
) -> Result<Around, HRESULT> {
    let around = i32::try_from(around).map_err(|_| E_FAIL)?;
    let mut inner = vec![0u16; most + 1];
    let mut got = 0u32;
    let whole = clone_range(range)?;
    let mut before = 0;
    let mut after = 0;
    // SAFETY: `ec` is the running session's cookie; the buffer is valid
    // for the length passed; the out-pointers are valid; no halt
    // condition is given.
    unsafe {
        check(range.GetText(ec, 0, inner.as_mut_ptr(), inner.len() as u32, &mut got))?;
        if got as usize > most {
            return Err(E_FAIL);
        }
        check(whole.ShiftStart(ec, -around, &mut before, ptr::null()))?;
        check(whole.ShiftEnd(ec, around, &mut after, ptr::null()))?;
    }
    // What the application says it moved, which is never more than asked.
    let before = usize::try_from(before.checked_neg().ok_or(E_FAIL)?).map_err(|_| E_FAIL)?;
    let after = usize::try_from(after).map_err(|_| E_FAIL)?;
    let wide = around as usize;
    if before > wide || after > wide {
        return Err(E_FAIL);
    }
    let len = before + got as usize + after;
    // One unit more: an application that gives more than it said it
    // would is not understood.
    let mut text = vec![0u16; len + 1];
    let mut read = 0u32;
    // SAFETY: as above.
    unsafe {
        check(whole.GetText(ec, 0, text.as_mut_ptr(), text.len() as u32, &mut read))?;
    }
    text.truncate(read as usize);
    if text.len() != len || text[before..before + got as usize] != inner[..got as usize] {
        return Err(E_FAIL);
    }
    Ok(Around {
        whole,
        text,
        start: before,
        end: before + got as usize,
    })
}

/// Starts a composition over the part `start..end` (UTF-16 units) of
/// `whole`, a range read before ([`read_around`]), if it still holds
/// `text`. Nothing in the document is changed; what the composition shows
/// is set afterwards ([`render`]). An error means the text is not there
/// (any more), or the application would not start a composition; the
/// document is as it was.
///
/// # Safety
/// `sink` must be a live `ITfCompositionSink`.
pub unsafe fn start_composition_on(
    ec: u32,
    context: &ITfContext,
    whole: &ITfRange,
    start: usize,
    end: usize,
    text: &[u16],
    sink: *mut c_void,
) -> Result<ITfComposition, HRESULT> {
    let compositions: ITfContextComposition = context.cast()?;
    if text.is_empty() || end.checked_sub(start) != Some(text.len()) {
        return Err(E_FAIL);
    }
    let part = sub_range(ec, whole, start, end)?;
    let mut found = vec![0u16; text.len() + 1];
    let mut got = 0u32;
    // SAFETY: `ec` is the running session's cookie; the buffer is valid
    // for the length passed; the out-pointers are valid. `sink` is a live
    // sink object, of which the framework takes its own reference.
    unsafe {
        check(part.GetText(ec, 0, found.as_mut_ptr(), found.len() as u32, &mut got))?;
        if found.get(..got as usize) != Some(text) {
            return Err(E_FAIL);
        }
        let mut composition = ptr::null_mut();
        check(compositions.StartComposition(ec, part.as_raw(), sink, &mut composition))?;
        ITfComposition::from_raw(composition).ok_or(E_FAIL)
    }
}

/// The part of a composition's range from `start` to `end`, in UTF-16
/// units from the start of the composition.
fn sub_range(ec: u32, whole: &ITfRange, start: usize, end: usize) -> Result<ITfRange, HRESULT> {
    let part = clone_range(whole)?;
    let mut moved = 0;
    // SAFETY: `ec` is the running session's cookie; `moved` is valid for
    // writes; no halt condition is given.
    unsafe {
        check(part.Collapse(ec, TF_ANCHOR_START))?;
        check(part.ShiftEnd(ec, end as i32, &mut moved, ptr::null()))?;
        check(part.ShiftStart(ec, start as i32, &mut moved, ptr::null()))?;
    }
    Ok(part)
}

/// The longest composition text that is compared before it is written, in
/// UTF-16 units. A reconversion takes at most 256 characters; even their
/// reading is far shorter than this.
const COMPARED_MOST: usize = 4096;

/// Makes the composition's text `text`: written whole, or for a
/// composition made over text of the document only where it changes
/// ([`write_changes`]). Returns the range that covers the composition now.
fn set_text(ec: u32, doc: &Doc, text: &[u16]) -> Result<ITfRange, HRESULT> {
    if doc.in_place {
        write_changes(ec, &doc.composition, text)?;
        // What changed was written through ranges of its own: the
        // composition says what it covers now.
        return range_of(&doc.composition);
    }
    let range = range_of(&doc.composition)?;
    // SAFETY: `text` is valid for its length (for an empty slice the
    // pointer is dangling but aligned, and is not read); `ec` is the
    // running session's cookie.
    unsafe {
        check(range.SetText(ec, 0, text.as_ptr(), text.len() as i32))?;
    }
    Ok(range)
}

/// Makes the composition hold `text` by writing only what differs from
/// what it holds now, and where possible each character over the
/// characters it stands for ([`diff::pieces`]). Nothing is written if the
/// two are the same.
///
/// Writing text over itself is not nothing: the application gives text
/// that is written a format of its own choosing. A rich edit control gives
/// it the format of the first character replaced, so a reconverted
/// selection that was written whole lost its formatting even when the
/// user changed nothing. What is not written keeps it; a character
/// written over the one it stands for takes that one's format, so a text
/// shown as its reading and put back has its formatting back. Neither the
/// framework nor that control offers a way to write formatting itself
/// (`GetFormattedText` answers `E_NOTIMPL` there, and `InsertEmbedded` is
/// for embedded objects).
///
/// Where a part cannot be found exactly (the text cannot be read or is too
/// long to compare, or the application moves a range other than asked),
/// the whole text is written, as for any other composition.
fn write_changes(ec: u32, composition: &ITfComposition, text: &[u16]) -> Result<(), HRESULT> {
    let range = range_of(composition)?;
    let mut old = vec![0u16; COMPARED_MOST + 1];
    let mut got = 0u32;
    // SAFETY: `ec` is the running session's cookie; the buffer is valid
    // for the length passed; with flags 0 the range is not moved.
    let read = unsafe { range.GetText(ec, 0, old.as_mut_ptr(), old.len() as u32, &mut got) };
    if read >= 0 && got as usize <= COMPARED_MOST {
        old.truncate(got as usize);
        let mut written = true;
        // From the end to the start: each part is found just before it is
        // written, where the parts after it, already written, have not
        // moved it.
        for piece in diff::pieces(&old, text) {
            let Ok(part) = exact_part(ec, &range, &old, piece.old.start, piece.old.end) else {
                written = false;
                break;
            };
            let new = &text[piece.new];
            // SAFETY: `new` is valid for its length; `ec` is the running
            // session's cookie.
            unsafe {
                check(part.SetText(ec, 0, new.as_ptr(), new.len() as i32))?;
            }
        }
        if written {
            return Ok(());
        }
    }
    let range = range_of(composition)?;
    // SAFETY: `text` is valid for its length; `ec` is the running
    // session's cookie.
    unsafe { check(range.SetText(ec, 0, text.as_ptr(), text.len() as i32)) }
}

/// The part `start..end` (UTF-16 units) of `range`, whose text is `text`,
/// if the application moves the range's ends exactly as asked and the part
/// then holds what `text` says it does.
fn exact_part(
    ec: u32,
    range: &ITfRange,
    text: &[u16],
    start: usize,
    end: usize,
) -> Result<ITfRange, HRESULT> {
    let expected = text.get(start..end).ok_or(E_FAIL)?;
    let (start, end) = (
        i32::try_from(start).map_err(|_| E_FAIL)?,
        i32::try_from(end).map_err(|_| E_FAIL)?,
    );
    let part = clone_range(range)?;
    let mut moved_end = 0;
    let mut moved_start = 0;
    let mut found = vec![0u16; expected.len() + 1];
    let mut got = 0u32;
    // SAFETY: `ec` is the running session's cookie; the out-pointers are
    // valid; the buffer is valid for the length passed; no halt condition
    // is given.
    unsafe {
        check(part.Collapse(ec, TF_ANCHOR_START))?;
        check(part.ShiftEnd(ec, end, &mut moved_end, ptr::null()))?;
        check(part.ShiftStart(ec, start, &mut moved_start, ptr::null()))?;
        if moved_end != end || moved_start != start {
            return Err(E_FAIL);
        }
        check(part.GetText(ec, 0, found.as_mut_ptr(), found.len() as u32, &mut got))?;
    }
    if found.get(..got as usize) != Some(expected) {
        return Err(E_FAIL);
    }
    Ok(part)
}

/// Makes the composition show `preedit`: its text, the display attribute of
/// each span, and the cursor where the preedit has it.
/// `model` has a flag per span of `preedit`: it shows what the language
/// model changed (`Machine::model_changed`). Missing flags count as false.
pub fn render(
    ec: u32,
    doc: &Doc,
    preedit: &Preedit,
    model: &[bool],
    atoms: Atoms,
) -> Result<(), HRESULT> {
    let text = utf16(&preedit.text());
    let range = set_text(ec, doc, &text)?;
    // The attributes are decoration: a failure here leaves the text right
    // and merely undecorated, so it is not reported.
    if let Ok(property) = attribute_property(&doc.context) {
        // SAFETY: the range is live; `ec` is the running session's cookie.
        unsafe {
            property.Clear(ec, range.as_raw());
        }
        let mut at = 0;
        for (index, span) in preedit.spans.iter().enumerate() {
            let len = span.text.encode_utf16().count();
            let changed = model.get(index).copied().unwrap_or(false);
            if span.style == SpanStyle::Unsure {
                trace::count(Counter::UnsureDrawn);
            }
            if changed {
                trace::count(Counter::ModelDrawn);
            }
            let atom = atoms.of(span.style, changed);
            if atom != 0
                && let Ok(part) = sub_range(ec, &range, at, at + len)
            {
                let value = variant_i32(atom as i32);
                // SAFETY: the range and the VARIANT (a plain integer,
                // nothing to free) outlive the call.
                unsafe {
                    property.SetValue(ec, part.as_raw(), &value);
                }
            }
            at += len;
        }
    }
    let caret = preedit.caret_utf16();
    if caret >= text.len() {
        return cursor_to_end(ec, &doc.context, &range);
    }
    // Inside the text. An application that cannot have the cursor there
    // gets it at the end, where it was before there was a cursor to move.
    sub_range(ec, &range, caret, caret)
        .and_then(|at| select(ec, &doc.context, &at))
        .or_else(|_| cursor_to_end(ec, &doc.context, &range))
}

/// Removes the display attributes from the composition's text.
pub fn undecorate(ec: u32, doc: &Doc) {
    if let (Ok(range), Ok(property)) =
        (range_of(&doc.composition), attribute_property(&doc.context))
    {
        // SAFETY: the range is live; `ec` is a write cookie.
        unsafe {
            property.Clear(ec, range.as_raw());
        }
    }
}

/// Ends the composition. With `Some(text)` its text is replaced by `text`
/// first (final text; an empty one removes the composition's text, which
/// is how a cancelled composition ends); with `None` the text stays as it
/// is displayed. A composition made over text of the document is written
/// only where `text` differs from what it shows ([`diff::changed`]): a
/// reconversion committed unchanged, or whose original is put back while
/// it shows, writes nothing.
///
/// Fails only if the text could not be put into the document, so that the
/// caller can insert it another way without risking to insert it twice.
/// The composition is ended in every case.
pub fn finish(ec: u32, doc: &Doc, text: Option<&[u16]>) -> Result<(), HRESULT> {
    let placed = (|| {
        let range = match text {
            Some(text) => set_text(ec, doc, text)?,
            None => range_of(&doc.composition)?,
        };
        if let Ok(property) = attribute_property(&doc.context) {
            // SAFETY: as in `undecorate`.
            unsafe {
                property.Clear(ec, range.as_raw());
            }
        }
        // Where the cursor ends up is the application's to decide if this
        // fails; the text is in place.
        let _ = cursor_to_end(ec, &doc.context, &range);
        Ok(())
    })();
    // Whatever happened to the text, the composition must not stay open.
    // SAFETY: `ec` is a write cookie.
    unsafe {
        doc.composition.EndComposition(ec);
    }
    placed
}

/// Where on the screen the given part of the composition is (UTF-16 units
/// from its start). Fails with `TS_E_NOLAYOUT` while the application has
/// not laid the text out yet.
pub fn text_rectangle(ec: u32, doc: &Doc, start: usize, end: usize) -> Result<RECT, HRESULT> {
    let range = range_of(&doc.composition)?;
    let part = sub_range(ec, &range, start, end)?;
    let view = active_view(&doc.context)?;
    let mut rectangle = RECT::default();
    let mut clipped = 0;
    // SAFETY: the out-pointers are valid; `ec` is the running session's
    // cookie.
    unsafe {
        check(view.GetTextExt(ec, part.as_raw(), &mut rectangle, &mut clipped))?;
    }
    if rectangle.right <= rectangle.left && rectangle.bottom <= rectangle.top {
        // Some applications answer with an empty rectangle at the origin
        // instead of an error.
        return Err(windows_sys::Win32::UI::TextServices::TS_E_NOLAYOUT);
    }
    Ok(rectangle)
}

fn active_view(context: &ITfContext) -> Result<ITfContextView, HRESULT> {
    let mut raw = ptr::null_mut();
    // SAFETY: the out-pointer is valid and receives a view with a
    // reference for us.
    unsafe {
        check(context.GetActiveView(&mut raw))?;
        ITfContextView::from_raw(raw).ok_or(E_FAIL)
    }
}

/// The window the document is shown in, if it has one.
pub fn window_of(context: &ITfContext) -> Option<HWND> {
    let view = active_view(context).ok()?;
    let mut window: HWND = ptr::null_mut();
    // SAFETY: the out-pointer is valid.
    let hr = unsafe { view.GetWnd(&mut window) };
    (hr >= 0 && !window.is_null()).then_some(window)
}

fn compartment_is_set(manager: &ITfCompartmentMgr, id: &GUID) -> bool {
    let mut raw = ptr::null_mut();
    // SAFETY: the identifier and out-pointers are valid; the VARIANT is
    // initialized (empty) and cleared after use.
    unsafe {
        if manager.GetCompartment(id, &mut raw) < 0 {
            return false;
        }
        let Some(compartment) = ITfCompartment::from_raw(raw) else {
            return false;
        };
        let mut value = VARIANT::default();
        let set = compartment.GetValue(&mut value) == 0 && variant_as_i32(&value).unwrap_or(0) != 0;
        VariantClear(&mut value);
        set
    }
}

/// What can be told about a place without reading the document: whether
/// nothing may be composed there at all.
pub fn is_closed_to_input(context: &ITfContext) -> bool {
    let mut status = TS_STATUS::default();
    // SAFETY: the out-pointer is valid.
    let read_only = unsafe { context.GetStatus(&mut status) } >= 0
        && status.dwDynamicFlags & TS_SD_READONLY != 0;
    if read_only {
        return true;
    }
    if let Ok(manager) = context.cast::<ITfCompartmentMgr>()
        && (compartment_is_set(&manager, &GUID_COMPARTMENT_KEYBOARD_DISABLED)
            || compartment_is_set(&manager, &GUID_COMPARTMENT_EMPTYCONTEXT))
    {
        return true;
    }
    window_of(context).is_some_and(is_password_edit_control)
}

/// Whether `context` is a *transitory* document: the framework's stand-in
/// for a program that uses the older input method interface (IMM32), which
/// holds what is being composed and not the program's text. Text read from
/// it is not what the program shows, so nothing is reconverted there.
pub fn is_transitory(context: &ITfContext) -> bool {
    let mut status = TS_STATUS::default();
    // SAFETY: the out-pointer is valid.
    unsafe { context.GetStatus(&mut status) >= 0 && status.dwStaticFlags & TS_SS_TRANSITORY != 0 }
}

/// Whether `window` is a standard edit control in password mode. Such a
/// control normally has no input method at all; this is a second line of
/// defence that does not depend on the framework saying so.
fn is_password_edit_control(window: HWND) -> bool {
    let mut name = [0u16; 16];
    // SAFETY: the buffer is valid for the length passed; a window handle
    // that has become invalid makes the calls fail, nothing worse.
    unsafe {
        let len = GetClassNameW(window, name.as_mut_ptr(), name.len() as i32);
        if len <= 0 {
            return false;
        }
        let name = String::from_utf16_lossy(&name[..len as usize]);
        name.eq_ignore_ascii_case("Edit") && GetWindowLongW(window, GWL_STYLE) & ES_PASSWORD != 0
    }
}

/// What may be done in `context`, all of it: nothing in secure mode
/// (`secure`) or in a place closed to input ([`is_closed_to_input`]), and
/// otherwise what its input scopes say ([`policy`]). Needs a read cookie.
/// Every path that decides uses this, not one half of it (second security
/// review: some looked at the input scopes alone).
pub fn decide(ec: u32, context: &ITfContext, secure: bool) -> Policy {
    if secure || is_closed_to_input(context) {
        Policy::Disabled
    } else {
        policy(ec, context)
    }
}

/// Decides what may be done in a document from the input scopes the
/// application declares for it. Needs a read cookie.
///
/// An application that declares no scopes (the common case of an ordinary
/// text field, and of every application older than input scopes) gets
/// [`Policy::Normal`]. One that declares scopes that then cannot be read
/// gets [`Policy::Disabled`], as does a document without a cursor.
pub fn policy(ec: u32, context: &ITfContext) -> Policy {
    let mut selection = TF_SELECTION::default();
    let mut fetched = 0;
    // SAFETY: there is room for the one selection asked for; `fetched` is
    // valid for writes. A returned range comes with a reference for us.
    let range = unsafe {
        if context.GetSelection(ec, TF_DEFAULT_SELECTION, 1, &mut selection, &mut fetched) < 0
            || fetched == 0
        {
            // Nowhere to type.
            return Policy::Disabled;
        }
        match ITfRange::from_raw(selection.range) {
            Some(range) => range,
            None => return Policy::Disabled,
        }
    };

    let mut raw = ptr::null_mut();
    // SAFETY: the identifier and the out-pointer are valid.
    let property = unsafe {
        if context.GetAppProperty(&GUID_PROP_INPUTSCOPE, &mut raw) < 0 {
            return Policy::Normal;
        }
        match ITfReadOnlyProperty::from_raw(raw) {
            Some(property) => property,
            None => return Policy::Normal,
        }
    };

    let mut value = VARIANT::default();
    // SAFETY: the VARIANT is initialized and is cleared below, which
    // releases the object it may hold. The union is read according to its
    // discriminant.
    unsafe {
        if property.GetValue(ec, range.as_raw(), &mut value) < 0 {
            // The application answers for the property but has no value
            // here: nothing is declared.
            return Policy::Normal;
        }
        let inner = value.Anonymous.Anonymous;
        let scopes = if inner.vt == VT_UNKNOWN && !inner.Anonymous.punkVal.is_null() {
            // The VARIANT keeps its reference; take one of our own.
            crate::com::IUnknown::from_borrowed(inner.Anonymous.punkVal)
                .and_then(|unknown| unknown.cast::<ITfInputScope>().ok())
                .map(|scope| input_scopes(&scope))
        } else {
            // No value: the application declares nothing here.
            Some(Ok(Vec::new()))
        };
        VariantClear(&mut value);
        match scopes {
            Some(Ok(scopes)) => policy_of_scopes(&scopes),
            // The application has scopes and we could not read them.
            _ => Policy::Disabled,
        }
    }
}

/// The selected text, for word registration: `None` if nothing is
/// selected, or more than `max` UTF-16 units are (that is no word).
pub fn selected_text(ec: u32, context: &ITfContext, max: usize) -> Option<String> {
    let range = selection(ec, context).ok()?;
    let mut empty = 0;
    // One unit more than may be taken, to see whether there is more.
    let mut text = vec![0u16; max + 1];
    let mut got = 0u32;
    // SAFETY: `ec` is the running session's cookie; the out-pointers are
    // valid and `text` is valid for the length that is passed. Flags 0:
    // the range is not moved.
    unsafe {
        if range.IsEmpty(ec, &mut empty) < 0 || empty != 0 {
            return None;
        }
        if range.GetText(ec, 0, text.as_mut_ptr(), text.len() as u32, &mut got) < 0 {
            return None;
        }
    }
    let got = got as usize;
    if got == 0 || got > max {
        return None;
    }
    String::from_utf16(&text[..got]).ok()
}

fn input_scopes(scope: &ITfInputScope) -> Result<Vec<i32>, HRESULT> {
    let mut array: *mut i32 = ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: the out-pointers are valid. On success `array` points to
    // `count` values allocated with the COM task allocator, which the
    // caller frees.
    unsafe {
        check(scope.GetInputScopes(&mut array, &mut count))?;
        if array.is_null() {
            return Ok(Vec::new());
        }
        // A sane application declares a handful; do not trust the count
        // further than that.
        let scopes = core::slice::from_raw_parts(array, count.min(64) as usize).to_vec();
        CoTaskMemFree(array.cast());
        Ok(scopes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::TextServices::{IS_DEFAULT, IS_EMAIL_USERNAME, IS_NUMBER};

    #[test]
    fn every_password_and_pin_scope_disables_composing() {
        for scope in [
            IS_PASSWORD,
            IS_NUMERIC_PASSWORD,
            IS_NUMERIC_PIN,
            IS_ALPHANUMERIC_PIN,
            IS_ALPHANUMERIC_PIN_SET,
        ] {
            assert_eq!(
                policy_of_scopes(&[scope]),
                Policy::Disabled,
                "scope {scope}"
            );
            // Declared among others, and with the private scope too.
            assert_eq!(
                policy_of_scopes(&[IS_DEFAULT, IS_PRIVATE, scope]),
                Policy::Disabled,
                "scope {scope} among others"
            );
        }
    }

    #[test]
    fn other_scopes_compose_and_private_keeps_nothing() {
        assert_eq!(policy_of_scopes(&[]), Policy::Normal);
        assert_eq!(
            policy_of_scopes(&[IS_DEFAULT, IS_NUMBER, IS_EMAIL_USERNAME]),
            Policy::Normal
        );
        assert_eq!(
            policy_of_scopes(&[IS_EMAIL_USERNAME, IS_PRIVATE]),
            Policy::Private
        );
    }
}
