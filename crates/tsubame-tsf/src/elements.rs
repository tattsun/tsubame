//! The lists on screen as UI elements, for an application that draws them
//! itself: UI-less mode, which full-screen games use.
//!
//! # How it goes
//!
//! Before a list comes up (the candidate window, or the list of
//! suggestions under a composition), the text service announces it to the
//! thread's UI element manager (`ITfUIElementMgr::BeginUIElement`) as an
//! object of this module: an `ITfCandidateListUIElement` with the entries,
//! the one selected and the pages. The application's `ITfUIElementSink`
//! answers whether the text service shows its own window. An application
//! that draws the list itself answers no: the candidate window stays
//! hidden, and every change of the list is announced (`UpdateUIElement`)
//! with flags that say what changed, the first time all of them, until the
//! list goes (`EndUIElement`). It may change its mind later with
//! `ITfUIElement::Show`. Through `ITfCandidateListUIElementBehavior` it
//! selects an entry, chooses the selected one or leaves the list, as the
//! arrow keys, a digit and Escape do. An application without a sink, which
//! is nearly every one, is answered yes by the framework and sees nothing
//! new.
//!
//! An element lives from the list's first appearance until it goes, or
//! until the other list replaces it ([`Element`] ends it when dropped).
//! Microsoft asks a candidate list in UI-less mode to page rather than
//! scroll, so that the application's pages stay where they were: the
//! candidate window's pages are fixed runs of nine, and the list of
//! suggestions is one page. The application cannot set pages of its own
//! (`SetPageIndex` is not supported); the pages are the window's.
//!
//! # What it reads and gives
//!
//! Nothing of the document: the entries are those the window would show,
//! and the document manager is the one the composition is in, which the
//! application gave the framework. The element manager is the thread
//! manager's, in the application's own process: nothing crosses a process
//! or privilege boundary, and a sandboxed or elevated application gets the
//! same as any other.
//!
//! # Calls back
//!
//! The application's sink runs inside `BeginUIElement`, `UpdateUIElement`
//! and `EndUIElement`, and may read the element there. What the element is
//! asked to do while such a call is under way is refused (`E_FAIL`): the
//! service is in the middle of placing the list, and acting on it then
//! would start a list inside the one being announced.

use core::cell::{Cell, RefCell};
use core::ffi::c_void;
use std::fmt;
use std::rc::Rc;

use windows_sys::Win32::Foundation::RPC_E_WRONG_THREAD;
use windows_sys::Win32::UI::TextServices::{
    TF_CLUIE_COUNT, TF_CLUIE_CURRENTPAGE, TF_CLUIE_DOCUMENTMGR, TF_CLUIE_PAGEINDEX,
    TF_CLUIE_SELECTION, TF_CLUIE_STRING,
};

use crate::access::{CANDIDATES_NAME, PREDICTIONS_NAME};
use crate::com::{
    BOOL, BSTR, ComClass, E_FAIL, E_INVALIDARG, E_NOTIMPL, E_POINTER, E_UNEXPECTED, GUID, HRESULT,
    ITfCandidateListUIElement, ITfCandidateListUIElementBehavior,
    ITfCandidateListUIElementBehaviorVtbl, ITfDocumentMgr, ITfUIElement, ITfUIElementMgr,
    IUnknownVtbl, Interface, S_FALSE, S_OK, current_thread, new_object, object_add_ref,
    object_data, object_query_interface, object_release, succeeded,
};
use crate::guard;
use crate::guids::{ELEMENT_CANDIDATES, ELEMENT_SUGGESTIONS};
use crate::modebar::give_string;
use crate::trace::{self, Counter};

/// Everything changed: what the first update says.
const ALL: u32 = TF_CLUIE_DOCUMENTMGR
    | TF_CLUIE_COUNT
    | TF_CLUIE_SELECTION
    | TF_CLUIE_STRING
    | TF_CLUIE_PAGEINDEX
    | TF_CLUIE_CURRENTPAGE;

/// Which list an element is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The candidate window of a conversion.
    Candidates,
    /// The list of suggestions under a composition.
    Suggestions,
}

/// A list as the application reads it.
#[derive(Clone, PartialEq, Eq)]
pub struct List {
    /// Which list it is.
    pub kind: Kind,
    /// Every entry: in the candidate window, every candidate the service
    /// has, on all pages.
    pub items: Vec<String>,
    /// The entry selected, if one is.
    pub selected: Option<usize>,
    /// Entries per page.
    pub page: usize,
}

impl fmt::Debug for List {
    // What is typed stays out of logs.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("List")
            .field("kind", &self.kind)
            .field("items", &self.items.len())
            .field("selected", &self.selected)
            .field("page", &self.page)
            .finish()
    }
}

impl List {
    fn per_page(&self) -> usize {
        self.page.max(1)
    }

    fn pages(&self) -> usize {
        self.items.len().div_ceil(self.per_page())
    }

    fn current_page(&self) -> usize {
        self.selected.unwrap_or(0) / self.per_page()
    }

    /// What changed since `before`, as `GetUpdatedFlags` says it.
    fn changes(&self, before: &List) -> u32 {
        let mut flags = 0;
        if self.items.len() != before.items.len() {
            flags |= TF_CLUIE_COUNT;
        }
        if self.items != before.items {
            flags |= TF_CLUIE_STRING;
        }
        if self.selected != before.selected {
            flags |= TF_CLUIE_SELECTION;
        }
        if self.pages() != before.pages() || self.per_page() != before.per_page() {
            flags |= TF_CLUIE_PAGEINDEX;
        }
        if self.current_page() != before.current_page() {
            flags |= TF_CLUIE_CURRENTPAGE;
        }
        flags
    }
}

/// What the application asks of a list it draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// Select entry `n` of the whole list without choosing it
    /// (`SetSelection`).
    Select(usize),
    /// Choose the selected entry (`Finalize`).
    Choose,
    /// Leave the list, as Escape does (`Abort`).
    Leave,
    /// The service's own window is to be shown or hidden from now on
    /// (`ITfUIElement::Show`): the list is to be placed again.
    Shown,
}

/// What an element calls with an [`Act`]: the text service's.
pub type OnAct = Rc<dyn Fn(Act)>;

/// The object the application reads.
struct ListObject {
    thread: u32,
    list: RefCell<List>,
    /// What the last update changed.
    flags: Cell<u32>,
    /// Whether the service shows its own window for it.
    shown: Cell<bool>,
    document: RefCell<Option<ITfDocumentMgr>>,
    /// Inside a call to the element manager (see the module's
    /// documentation).
    calling: Cell<bool>,
    on_act: OnAct,
}

impl ComClass for ListObject {
    type Vtbl = ITfCandidateListUIElementBehaviorVtbl;
    const VTBL: &'static ITfCandidateListUIElementBehaviorVtbl =
        &ITfCandidateListUIElementBehaviorVtbl {
            base: IUnknownVtbl {
                QueryInterface: object_query_interface::<ListObject>,
                AddRef: object_add_ref::<ListObject>,
                Release: object_release::<ListObject>,
            },
            GetDescription: description,
            GetGUID: element_guid,
            Show: show,
            IsShown: is_shown,
            GetUpdatedFlags: updated_flags,
            GetDocumentMgr: document_manager,
            GetCount: count,
            GetSelection: selection,
            GetString: string,
            GetPageIndex: page_index,
            SetPageIndex: set_page_index,
            GetCurrentPage: current_page,
            SetSelection: set_selection,
            Finalize: finalize,
            Abort: abort,
        };
    // One table for all three: each extends the one before.
    const IIDS: &'static [GUID] = &[
        ITfUIElement::IID,
        ITfCandidateListUIElement::IID,
        ITfCandidateListUIElementBehavior::IID,
    ];
}

/// A list announced to the application, until it is dropped
/// (`EndUIElement`).
pub struct Element {
    manager: ITfUIElementMgr,
    object: ITfCandidateListUIElementBehavior,
    id: u32,
}

impl fmt::Debug for Element {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Element")
            .field("id", &self.id)
            .field("kind", &self.kind())
            .field("shown", &self.shown())
            .finish()
    }
}

impl Element {
    /// Announces `list`, the list of `document`. `None` if the manager
    /// refused it: then the window is shown as it is without elements.
    pub fn begin(
        manager: &ITfUIElementMgr,
        list: List,
        document: Option<ITfDocumentMgr>,
        on_act: OnAct,
    ) -> Option<Element> {
        let raw = new_object(ListObject {
            thread: current_thread(),
            list: RefCell::new(list),
            flags: Cell::new(ALL),
            shown: Cell::new(true),
            document: RefCell::new(document),
            calling: Cell::new(false),
            on_act,
        });
        // SAFETY: `new_object` returns an interface pointer of the object,
        // which has all three interfaces at that address, with the one
        // reference that `object` takes over.
        let object = unsafe { ITfCandidateListUIElementBehavior::from_raw(raw) }?;
        let data = data_of(&object);
        let mut show: BOOL = 1;
        let mut id = 0;
        trace::count(Counter::ElementsBegun);
        data.calling.set(true);
        // SAFETY: the object is live and is an `ITfUIElement`; the
        // out-pointers are valid for the call. The manager takes its own
        // reference.
        let hr = unsafe { manager.BeginUIElement(object.as_raw(), &mut show, &mut id) };
        data.calling.set(false);
        if !succeeded(hr) {
            trace::note("the UI element manager refused a list", i64::from(hr));
            return None;
        }
        // The answer, whatever `Show` was told during the call.
        let shown = show != 0;
        data.shown.set(shown);
        let element = Element {
            manager: manager.clone(),
            object,
            id,
        };
        if !shown {
            // Microsoft's rule: an application that draws the list learns
            // what is in it from the first update, which has every flag.
            trace::count(Counter::ElementsDrawnByApp);
            element.announce();
        }
        Some(element)
    }

    /// Which list the element is.
    pub fn kind(&self) -> Kind {
        self.data().list.borrow().kind
    }

    /// Whether the service shows its own window for the list: false while
    /// the application draws it.
    pub fn shown(&self) -> bool {
        self.data().shown.get()
    }

    /// The list is now `list`, of `document`: the application is told what
    /// changed, if anything did.
    pub fn update(&self, list: List, document: Option<ITfDocumentMgr>) {
        let data = self.data();
        let mut flags = list.changes(&data.list.borrow());
        let same_document = match (&*data.document.borrow(), &document) {
            (Some(was), Some(is)) => was.as_raw() == is.as_raw(),
            (None, None) => true,
            _ => false,
        };
        if !same_document {
            flags |= TF_CLUIE_DOCUMENTMGR;
        }
        if flags == 0 {
            return;
        }
        *data.list.borrow_mut() = list;
        *data.document.borrow_mut() = document;
        data.flags.set(flags);
        self.announce();
    }

    fn announce(&self) {
        trace::count(Counter::ElementUpdates);
        let data = self.data();
        data.calling.set(true);
        // SAFETY: the identifier is the one the manager gave this element.
        let hr = unsafe { self.manager.UpdateUIElement(self.id) };
        data.calling.set(false);
        if !succeeded(hr) {
            trace::note("the UI element manager refused an update", i64::from(hr));
        }
    }

    fn data(&self) -> &ListObject {
        data_of(&self.object)
    }
}

impl Drop for Element {
    fn drop(&mut self) {
        let data = self.data();
        data.calling.set(true);
        // SAFETY: the identifier is the one the manager gave this element,
        // ended once.
        let hr = unsafe { self.manager.EndUIElement(self.id) };
        data.calling.set(false);
        if !succeeded(hr) {
            trace::note(
                "the UI element manager refused the end of a list",
                i64::from(hr),
            );
        }
    }
}

fn data_of(object: &ITfCandidateListUIElementBehavior) -> &ListObject {
    // SAFETY: `object` is only ever made from `new_object::<ListObject>`
    // (in `Element::begin`) and holds a reference, which outlives the
    // borrow.
    unsafe { object_data::<ListObject>(object.as_raw()) }
}

/// Runs `body` with the object behind `this`, on its own thread only and
/// with panics contained.
///
/// # Safety
/// `this` must be the interface pointer of a live `ListObject`.
unsafe fn with_list(this: *mut c_void, body: impl FnOnce(&ListObject) -> HRESULT) -> HRESULT {
    guard::run(E_UNEXPECTED, || {
        // SAFETY: the caller's promise.
        let data = unsafe { object_data::<ListObject>(this) };
        if data.thread != current_thread() {
            trace::count(Counter::WrongThread);
            return RPC_E_WRONG_THREAD;
        }
        body(data)
    })
}

/// Writes `value` to `out`, if it is not null.
///
/// # Safety
/// `out` must be null or valid for writes.
unsafe fn give<T>(out: *mut T, value: T) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked; the caller's promise.
    unsafe { out.write(value) };
    S_OK
}

/// Asks the service to do `act`, unless a call to the manager is under way.
fn act(data: &ListObject, act: Act) -> HRESULT {
    if data.calling.get() {
        return E_FAIL;
    }
    trace::count(Counter::ElementActs);
    // Its own reference: the service may end the element in the middle.
    let on_act = Rc::clone(&data.on_act);
    on_act(act);
    S_OK
}

unsafe extern "system" fn description(this: *mut c_void, out: *mut BSTR) -> HRESULT {
    // SAFETY: COM's contract for `this`; `out` is checked by the callee.
    unsafe {
        with_list(this, |data| {
            let name = match data.list.borrow().kind {
                Kind::Candidates => CANDIDATES_NAME,
                Kind::Suggestions => PREDICTIONS_NAME,
            };
            give_string(name, out)
        })
    }
}

unsafe extern "system" fn element_guid(this: *mut c_void, out: *mut GUID) -> HRESULT {
    // SAFETY: COM's contract for `this`; `out` is checked by `give`.
    unsafe {
        with_list(this, |data| {
            let guid = match data.list.borrow().kind {
                Kind::Candidates => ELEMENT_CANDIDATES,
                Kind::Suggestions => ELEMENT_SUGGESTIONS,
            };
            give(out, guid)
        })
    }
}

unsafe extern "system" fn show(this: *mut c_void, shown: BOOL) -> HRESULT {
    // SAFETY: COM's contract for `this`.
    unsafe {
        with_list(this, |data| {
            let shown = shown != 0;
            if data.shown.replace(shown) == shown {
                return S_OK;
            }
            if data.calling.get() {
                // The service looks when the call returns (after
                // `BeginUIElement`, its answer decides).
                return S_OK;
            }
            act(data, Act::Shown)
        })
    }
}

unsafe extern "system" fn is_shown(this: *mut c_void, out: *mut BOOL) -> HRESULT {
    // SAFETY: COM's contract for `this`; `out` is checked by `give`.
    unsafe { with_list(this, |data| give(out, BOOL::from(data.shown.get()))) }
}

unsafe extern "system" fn updated_flags(this: *mut c_void, out: *mut u32) -> HRESULT {
    // SAFETY: COM's contract for `this`; `out` is checked by `give`.
    unsafe { with_list(this, |data| give(out, data.flags.get())) }
}

unsafe extern "system" fn document_manager(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: COM's contract for `this`; `out` is checked by `give`.
    unsafe {
        with_list(this, |data| match &*data.document.borrow() {
            Some(document) => {
                // A reference of the caller's own.
                let document = core::mem::ManuallyDrop::new(document.clone());
                give(out, document.as_raw())
            }
            None => {
                give(out, core::ptr::null_mut());
                E_FAIL
            }
        })
    }
}

unsafe extern "system" fn count(this: *mut c_void, out: *mut u32) -> HRESULT {
    // SAFETY: COM's contract for `this`; `out` is checked by `give`.
    unsafe {
        with_list(this, |data| {
            give(out, data.list.borrow().items.len() as u32)
        })
    }
}

unsafe extern "system" fn selection(this: *mut c_void, out: *mut u32) -> HRESULT {
    // SAFETY: COM's contract for `this`; `out` is checked by `give`.
    unsafe {
        with_list(this, |data| match data.list.borrow().selected {
            Some(selected) => give(out, selected as u32),
            // Microsoft's rule for a list without a selection.
            None => match give(out, 0) {
                S_OK => S_FALSE,
                error => error,
            },
        })
    }
}

unsafe extern "system" fn string(this: *mut c_void, index: u32, out: *mut BSTR) -> HRESULT {
    // SAFETY: COM's contract for `this`; `out` is checked by the callee.
    unsafe {
        with_list(this, |data| {
            let list = data.list.borrow();
            match list.items.get(index as usize) {
                Some(item) => give_string(item, out),
                None => {
                    give(out, core::ptr::null_mut());
                    E_INVALIDARG
                }
            }
        })
    }
}

/// `GetPageIndex`: how many pages there are and where each starts. With
/// a null array, only how many; with a short one, as many as fit.
unsafe extern "system" fn page_index(
    this: *mut c_void,
    starts: *mut u32,
    size: u32,
    pages: *mut u32,
) -> HRESULT {
    // SAFETY: COM's contract for `this`; `pages` is checked by `give`, and
    // `starts` is null or valid for `size` writes (COM's contract).
    unsafe {
        with_list(this, |data| {
            let list = data.list.borrow();
            let total = list.pages();
            let hr = give(pages, total as u32);
            if hr != S_OK || starts.is_null() {
                return hr;
            }
            for page in 0..total.min(size as usize) {
                starts.add(page).write((page * list.per_page()) as u32);
            }
            S_OK
        })
    }
}

unsafe extern "system" fn set_page_index(
    _this: *mut c_void,
    _starts: *const u32,
    _pages: u32,
) -> HRESULT {
    // The pages are the window's (see the module's documentation).
    E_NOTIMPL
}

unsafe extern "system" fn current_page(this: *mut c_void, out: *mut u32) -> HRESULT {
    // SAFETY: COM's contract for `this`; `out` is checked by `give`.
    unsafe {
        with_list(this, |data| {
            give(out, data.list.borrow().current_page() as u32)
        })
    }
}

unsafe extern "system" fn set_selection(this: *mut c_void, index: u32) -> HRESULT {
    // SAFETY: COM's contract for `this`.
    unsafe {
        with_list(this, |data| {
            if index as usize >= data.list.borrow().items.len() {
                return E_INVALIDARG;
            }
            act(data, Act::Select(index as usize))
        })
    }
}

unsafe extern "system" fn finalize(this: *mut c_void) -> HRESULT {
    // SAFETY: COM's contract for `this`.
    unsafe { with_list(this, |data| act(data, Act::Choose)) }
}

unsafe extern "system" fn abort(this: *mut c_void) -> HRESULT {
    // SAFETY: COM's contract for `this`.
    unsafe { with_list(this, |data| act(data, Act::Leave)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: usize, selected: Option<usize>) -> List {
        List {
            kind: Kind::Candidates,
            items: (0..items).map(|n| n.to_string()).collect(),
            selected,
            page: 9,
        }
    }

    #[test]
    fn pages_are_fixed_runs() {
        assert_eq!(list(20, Some(0)).pages(), 3);
        assert_eq!(list(18, Some(0)).pages(), 2);
        assert_eq!(list(20, Some(9)).current_page(), 1);
        assert_eq!(list(20, None).current_page(), 0);
    }

    #[test]
    fn the_flags_say_what_changed() {
        let before = list(20, Some(1));
        assert_eq!(list(20, Some(1)).changes(&before), 0);
        assert_eq!(list(20, Some(2)).changes(&before), TF_CLUIE_SELECTION);
        assert_eq!(
            list(20, Some(10)).changes(&before),
            TF_CLUIE_SELECTION | TF_CLUIE_CURRENTPAGE
        );
        assert_eq!(
            list(30, Some(1)).changes(&before),
            TF_CLUIE_COUNT | TF_CLUIE_STRING | TF_CLUIE_PAGEINDEX
        );
        let mut other = list(20, Some(1));
        other.items[3] = "x".into();
        assert_eq!(other.changes(&before), TF_CLUIE_STRING);
    }
}
