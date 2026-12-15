//! UI-less mode as a full-screen game uses it
//! (crates/tsubame-tsf/src/elements.rs): a UI element sink on the thread
//! manager that answers it draws tsubame's lists itself, and reads them as
//! such a game does.

use core::cell::{Cell, RefCell};
use core::ffi::c_void;
use core::ptr::null_mut;

use tsubame_tsf::com::{
    BOOL, BSTR, ComClass, GUID, HRESULT, ITfCandidateListUIElementBehavior, ITfDocumentMgr,
    ITfSource, ITfThreadMgr, ITfUIElement, ITfUIElementMgr, ITfUIElementSink, ITfUIElementSinkVtbl,
    IUnknownVtbl, Interface, new_object, object_add_ref, object_data, object_query_interface,
    object_release, same_guid,
};
use tsubame_tsf::guids::{ELEMENT_CANDIDATES, ELEMENT_SUGGESTIONS};
use windows_sys::Win32::Foundation::{S_OK, SysFreeString, SysStringLen};

/// Which of tsubame's lists an element is: "candidates" or "suggestions".
pub type Kind = &'static str;

/// What the sink was told.
#[derive(Clone, Debug)]
pub enum Seen {
    /// A list of tsubame's began.
    Begun(u32, Kind),
    /// One changed, and read then.
    Updated(Read),
    /// One ended.
    Ended(u32),
}

/// One of tsubame's lists as a game reads it when told it changed.
#[derive(Clone, Debug, Default)]
pub struct Read {
    pub kind: Kind,
    pub description: String,
    pub flags: u32,
    pub items: Vec<String>,
    /// `None` when `GetSelection` said there is none (`S_FALSE`).
    pub selection: Option<u32>,
    /// Where each page starts.
    pub pages: Vec<u32>,
    pub current_page: u32,
    /// Whether tsubame shows its own window (`IsShown`).
    pub shown: bool,
    /// Whether it named the document manager.
    pub document: bool,
    /// What failed while it was read, if anything.
    pub errors: Vec<String>,
}

impl Read {
    /// Entry `at`, or nothing.
    pub fn item(&self, at: u32) -> Option<&str> {
        self.items.get(at as usize).map(String::as_str)
    }
}

/// The probe's sink.
struct Sink {
    manager: ITfUIElementMgr,
    seen: RefCell<Vec<Seen>>,
    /// The elements of tsubame's that are open, and their kind. The
    /// framework gives an ended element's identifier to the next one, so
    /// an identifier means what its last `BeginUIElement` said.
    ours: RefCell<Vec<(u32, Kind)>>,
    /// Calls it got.
    calls: Cell<u32>,
}

impl ComClass for Sink {
    type Vtbl = ITfUIElementSinkVtbl;
    const VTBL: &'static ITfUIElementSinkVtbl = &ITfUIElementSinkVtbl {
        base: IUnknownVtbl {
            QueryInterface: object_query_interface::<Sink>,
            AddRef: object_add_ref::<Sink>,
            Release: object_release::<Sink>,
        },
        BeginUIElement: begin,
        UpdateUIElement: update,
        EndUIElement: end,
    };
    const IIDS: &'static [GUID] = &[ITfUIElementSink::IID];
}

/// A game on the probe's thread: its sink advised until [`Game::finish`].
pub struct Game {
    source: ITfSource,
    cookie: Option<u32>,
    sink: ITfUIElementSink,
    manager: ITfUIElementMgr,
}

impl Game {
    /// Advises the sink on the thread manager.
    pub fn start(thread: &ITfThreadMgr) -> Result<Game, String> {
        let manager: ITfUIElementMgr = thread
            .cast()
            .map_err(|hr| format!("no UI element manager: {hr:#x}"))?;
        let source: ITfSource = thread
            .cast()
            .map_err(|hr| format!("the thread manager is no source: {hr:#x}"))?;
        let raw = new_object(Sink {
            manager: manager.clone(),
            seen: RefCell::default(),
            ours: RefCell::default(),
            calls: Cell::new(0),
        });
        // SAFETY: a new object of ours, with the reference `sink` takes.
        let sink = unsafe { ITfUIElementSink::from_raw(raw) }.ok_or("no sink")?;
        let mut cookie = 0;
        // SAFETY: the sink is live; the out-pointer is valid.
        let hr = unsafe { source.AdviseSink(&ITfUIElementSink::IID, sink.as_raw(), &mut cookie) };
        if hr < 0 {
            return Err(format!("the sink could not be advised: {hr:#x}"));
        }
        Ok(Game {
            source,
            cookie: Some(cookie),
            sink,
            manager,
        })
    }

    fn sink(&self) -> &Sink {
        // SAFETY: made by `new_object::<Sink>` in `start`; `self.sink`
        // holds a reference.
        unsafe { object_data::<Sink>(self.sink.as_raw()) }
    }

    /// How much has been seen: a mark to look from.
    pub fn mark(&self) -> usize {
        self.sink().seen.borrow().len()
    }

    /// How many calls the sink got.
    pub fn calls(&self) -> u32 {
        self.sink().calls.get()
    }

    /// What was seen from `from` on.
    pub fn since(&self, from: usize) -> Vec<Seen> {
        self.sink()
            .seen
            .borrow()
            .iter()
            .skip(from)
            .cloned()
            .collect()
    }

    /// The reads of list `kind` from `from` on.
    pub fn reads(&self, from: usize, kind: Kind) -> Vec<Read> {
        self.since(from)
            .into_iter()
            .filter_map(|seen| match seen {
                Seen::Updated(read) if read.kind == kind => Some(read),
                _ => None,
            })
            .collect()
    }

    /// The list of `kind` begun and not ended, the last one if several.
    pub fn open(&self, kind: Kind) -> Option<u32> {
        let mut open = None;
        for seen in self.since(0) {
            match seen {
                Seen::Begun(id, begun) if begun == kind => open = Some(id),
                Seen::Ended(id) if open == Some(id) => open = None,
                _ => {}
            }
        }
        open
    }

    /// Whether list `id` ended from `from` on.
    pub fn ended(&self, from: usize, id: u32) -> bool {
        self.since(from)
            .iter()
            .any(|seen| matches!(seen, Seen::Ended(ended) if *ended == id))
    }

    /// The element `id`, to act on as a game does.
    pub fn element(&self, id: u32) -> Result<ITfCandidateListUIElementBehavior, String> {
        element(&self.manager, id)
    }

    /// Reads element `id` now.
    pub fn read(&self, id: u32, kind: Kind) -> Read {
        read(&self.manager, id, kind)
    }

    /// Unadvises the sink.
    pub fn finish(mut self) -> Result<(), String> {
        self.unadvise()
    }

    fn unadvise(&mut self) -> Result<(), String> {
        let Some(cookie) = self.cookie.take() else {
            return Ok(());
        };
        // SAFETY: the cookie is the one the sink was advised with.
        let hr = unsafe { self.source.UnadviseSink(cookie) };
        if hr < 0 {
            return Err(format!("the sink could not be unadvised: {hr:#x}"));
        }
        Ok(())
    }
}

impl Drop for Game {
    fn drop(&mut self) {
        let _ = self.unadvise();
    }
}

fn element(
    manager: &ITfUIElementMgr,
    id: u32,
) -> Result<ITfCandidateListUIElementBehavior, String> {
    let mut raw = null_mut();
    // SAFETY: the out-pointer is valid; on success it holds a reference
    // for us.
    let hr = unsafe { manager.GetUIElement(id, &mut raw) };
    if hr < 0 {
        return Err(format!("GetUIElement: {hr:#x}"));
    }
    // SAFETY: an interface pointer with a reference for us.
    let element = unsafe { ITfUIElement::from_raw(raw) }.ok_or("GetUIElement: null")?;
    element
        .cast()
        .map_err(|hr| format!("no ITfCandidateListUIElementBehavior: {hr:#x}"))
}

/// Which of tsubame's lists element `id` is, if it is one.
fn kind_of(manager: &ITfUIElementMgr, id: u32) -> Option<Kind> {
    let element = element(manager, id).ok()?;
    let mut guid = GUID::from_u128(0);
    // SAFETY: the out-pointer is valid.
    if unsafe { element.GetGUID(&mut guid) } < 0 {
        return None;
    }
    if same_guid(&guid, &ELEMENT_CANDIDATES) {
        Some("candidates")
    } else if same_guid(&guid, &ELEMENT_SUGGESTIONS) {
        Some("suggestions")
    } else {
        None
    }
}

/// A string the element gives: the BSTR is copied and freed.
fn text(get: impl FnOnce(*mut BSTR) -> HRESULT) -> Result<String, String> {
    let mut value: BSTR = core::ptr::null();
    let hr = get(&mut value);
    if hr < 0 {
        return Err(format!("{hr:#x}"));
    }
    if value.is_null() {
        return Ok(String::new());
    }
    // SAFETY: a BSTR the callee allocated, ours to free once.
    unsafe {
        let units = core::slice::from_raw_parts(value, SysStringLen(value) as usize);
        let text = String::from_utf16_lossy(units);
        SysFreeString(value);
        Ok(text)
    }
}

fn read(manager: &ITfUIElementMgr, id: u32, kind: Kind) -> Read {
    let mut read = Read {
        kind,
        ..Read::default()
    };
    let element = match element(manager, id) {
        Ok(element) => element,
        Err(why) => {
            read.errors.push(why);
            return read;
        }
    };
    let mut fail = |what: &str, hr: HRESULT| {
        if hr < 0 {
            read.errors.push(format!("{what}: {hr:#x}"));
        }
    };
    // SAFETY: every out-pointer is valid for the call; the page array has
    // the size passed.
    unsafe {
        let mut flags = 0;
        fail("GetUpdatedFlags", element.GetUpdatedFlags(&mut flags));
        let mut count = 0;
        fail("GetCount", element.GetCount(&mut count));
        let mut selection = 0;
        let hr = element.GetSelection(&mut selection);
        fail("GetSelection", hr);
        let mut items = Vec::new();
        let mut errors = Vec::new();
        for at in 0..count.min(1000) {
            match text(|out| element.GetString(at, out)) {
                Ok(item) => items.push(item),
                Err(why) => errors.push(format!("GetString({at}): {why}")),
            }
        }
        let mut total = 0;
        fail(
            "GetPageIndex",
            element.GetPageIndex(null_mut(), 0, &mut total),
        );
        let mut pages = vec![0; total.min(1000) as usize];
        fail(
            "GetPageIndex",
            element.GetPageIndex(pages.as_mut_ptr(), pages.len() as u32, &mut total),
        );
        let mut current = 0;
        fail("GetCurrentPage", element.GetCurrentPage(&mut current));
        let mut shown: BOOL = 0;
        fail("IsShown", element.IsShown(&mut shown));
        let mut document = null_mut();
        let hr_document = element.GetDocumentMgr(&mut document);
        fail("GetDocumentMgr", hr_document);
        let document = ITfDocumentMgr::from_raw(document);
        let description = text(|out| element.GetDescription(out));
        read.flags = flags;
        read.selection = (hr == S_OK).then_some(selection);
        read.items = items;
        read.errors.extend(errors);
        read.pages = pages;
        read.current_page = current;
        read.shown = shown != 0;
        read.document = document.is_some();
        match description {
            Ok(description) => read.description = description,
            Err(why) => read.errors.push(format!("GetDescription: {why}")),
        }
    }
    read
}

unsafe extern "system" fn begin(this: *mut c_void, id: u32, show: *mut BOOL) -> HRESULT {
    // SAFETY: the framework calls this with the sink it was given, which
    // the probe keeps alive while it is advised.
    let sink = unsafe { object_data::<Sink>(this) };
    sink.calls.set(sink.calls.get() + 1);
    let kind = kind_of(&sink.manager, id);
    sink.ours.borrow_mut().retain(|(ours, _)| *ours != id);
    if let Some(kind) = kind {
        sink.ours.borrow_mut().push((id, kind));
        sink.seen.borrow_mut().push(Seen::Begun(id, kind));
    }
    if !show.is_null() {
        // A game draws tsubame's lists itself; others' it leaves alone.
        // SAFETY: checked; the framework's out-pointer.
        unsafe { *show = BOOL::from(kind.is_none()) };
    }
    S_OK
}

unsafe extern "system" fn update(this: *mut c_void, id: u32) -> HRESULT {
    // SAFETY: as in `begin`.
    let sink = unsafe { object_data::<Sink>(this) };
    sink.calls.set(sink.calls.get() + 1);
    let kind = sink
        .ours
        .borrow()
        .iter()
        .find(|(ours, _)| *ours == id)
        .map(|(_, kind)| *kind);
    if let Some(kind) = kind {
        let read = read(&sink.manager, id, kind);
        sink.seen.borrow_mut().push(Seen::Updated(read));
    }
    S_OK
}

unsafe extern "system" fn end(this: *mut c_void, id: u32) -> HRESULT {
    // SAFETY: as in `begin`.
    let sink = unsafe { object_data::<Sink>(this) };
    sink.calls.set(sink.calls.get() + 1);
    let known = sink.ours.borrow().iter().any(|(ours, _)| *ours == id);
    if known {
        sink.ours.borrow_mut().retain(|(ours, _)| *ours != id);
        sink.seen.borrow_mut().push(Seen::Ended(id));
    }
    S_OK
}
