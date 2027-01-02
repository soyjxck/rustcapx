//! File and folder pickers: the common item dialog, which the C# app shows as well.
//!
//! [`pick`] blocks the calling thread until the dialog closes, and runs a message loop on it. On
//! the UI thread that loop would call back into GPUI, which has the app borrowed by then. So the
//! desktop gives every dialog a thread of its own. It is modal to its owner all the same.
//!
//! Another program can register itself for the dialog. Its window may then live in another
//! process, and it does not have to listen to [`Cancel`].

use anyhow::{Context, Result, ensure};
use std::{
    cell::RefCell,
    ffi::{OsString, c_void},
    io,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::{NonNull, null, null_mut},
    slice,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use windows_sys::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND, LPARAM, TRUE},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
            },
            Threading::GetCurrentThreadId,
        },
        UI::{
            Input::KeyboardAndMouse::EnableWindow,
            Shell::{
                Common::COMDLG_FILTERSPEC, FILEOPENDIALOGOPTIONS, FOS_DONTADDTORECENT,
                FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST,
                FOS_PICKFOLDERS, FileOpenDialog, SIGDN, SIGDN_FILESYSPATH,
            },
            WindowsAndMessaging::{
                EnumThreadWindows, GetClassNameW, KillTimer, PostMessageW, PostQuitMessage,
                SetTimer, WM_CLOSE,
            },
        },
    },
    core::{BOOL, GUID, HRESULT, IUnknown_Vtbl, PCWSTR, PWSTR},
};

const DATA: FileKind = FileKind {
    title: "Open file",
    label: "CSV and JSON files",
    extensions: &["csv", "json"],
};

const PROGRAM: FileKind = FileKind {
    title: "Select PresentMon",
    label: "Programs",
    extensions: &["exe"],
};

/// Neither the working directory nor the list of recent files changes.
const OPTIONS: FILEOPENDIALOGOPTIONS = FOS_FORCEFILESYSTEM
    | FOS_PATHMUSTEXIST
    | FOS_FILEMUSTEXIST
    | FOS_NOCHANGEDIR
    | FOS_DONTADDTORECENT;

/// `HRESULT_FROM_WIN32(ERROR_CANCELLED)`: the user closed the dialog without a choice.
const CANCELLED: HRESULT = (0x8007_0000 | ERROR_CANCELLED) as HRESULT;

const IID_IFILEOPENDIALOG: GUID = GUID::from_u128(0xd57c7288_d4ad_4768_be02_9d969532d960);

/// How often an open dialog looks for a [`Cancel`], and how many times it is asked to close before
/// its message loop is told to end.
const WATCH_MS: u32 = 100;
const PATIENCE: u32 = 5;

/// What the user is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// A CSV or JSON file: a capture, a sensor log or an overlay design.
    Data,
    /// The PresentMon executable.
    Program,
    Folder,
}

impl Pick {
    fn files(self) -> Option<&'static FileKind> {
        match self {
            Self::Data => Some(&DATA),
            Self::Program => Some(&PROGRAM),
            Self::Folder => None,
        }
    }
}

/// The window that a dialog belongs to and that takes no input while it is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owner(isize);

impl Owner {
    pub fn new(window: isize) -> Self {
        Self(window)
    }

    /// Gives the window its input back, for a dialog that is still open but no longer waited for.
    pub fn release(self) {
        // SAFETY: takes any handle and fails for a window that is gone.
        unsafe { EnableWindow(self.0 as HWND, TRUE) };
    }
}

/// Asks a dialog on another thread to close without an answer.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn request(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn requested(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Asks for a file or a folder. `None` means that the user or `cancel` closed the dialog.
pub fn pick(what: Pick, owner: Option<Owner>, cancel: &Cancel) -> Result<Option<PathBuf>> {
    // Declared first and so dropped last: COM has to outlive the objects below.
    let _apartment = Apartment::enter()?;

    // SAFETY: on success CoCreateInstance hands over the interface it was asked for.
    let dialog = unsafe {
        object(|out| {
            CoCreateInstance(
                &FileOpenDialog,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_IFILEOPENDIALOG,
                out,
            )
        })?
    };
    let path = show(&dialog, what.files(), owner, cancel)?;
    // The filter only hides other files. A typed name can still be one of them, so it is checked.
    if let (Some(path), Some(kind)) = (&path, what.files()) {
        ensure!(
            kind.accepts(path),
            "{} does not match {}",
            path.display(),
            kind.pattern()
        );
    }
    Ok(path)
}

/// The files a picker offers.
struct FileKind {
    title: &'static str,
    label: &'static str,
    extensions: &'static [&'static str],
}

impl FileKind {
    fn pattern(&self) -> String {
        let patterns: Vec<String> = self
            .extensions
            .iter()
            .map(|extension| format!("*.{extension}"))
            .collect();
        patterns.join(";")
    }

    fn accepts(&self, path: &Path) -> bool {
        path.extension().is_some_and(|extension| {
            self.extensions
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
    }
}

/// Shows an `IFileOpenDialog` for `files`, or for folders without them.
fn show(
    dialog: &Interface,
    files: Option<&FileKind>,
    owner: Option<Owner>,
    cancel: &Cancel,
) -> Result<Option<PathBuf>> {
    // SAFETY: `dialog` is an IFileOpenDialog.
    let methods: &FileOpenDialogVtbl = unsafe { dialog.vtable() };

    let title = wide(files.map_or("Select folder", |files| files.title));
    let mut options: FILEOPENDIALOGOPTIONS = 0;
    // SAFETY: `dialog` is alive, and every pointer is valid during the call it is passed to. The
    // dialog copies the strings.
    let item = unsafe {
        check((methods.get_options)(dialog.as_ptr(), &mut options))?;
        options |= OPTIONS;
        if let Some(files) = files {
            let pattern = files.pattern();
            let label = wide(&format!("{} ({pattern})", files.label));
            let pattern = wide(&pattern);
            let filter = COMDLG_FILTERSPEC {
                pszName: label.as_ptr(),
                pszSpec: pattern.as_ptr(),
            };
            check((methods.set_file_types)(dialog.as_ptr(), 1, &filter))?;
        } else {
            options |= FOS_PICKFOLDERS;
        }
        check((methods.set_options)(dialog.as_ptr(), options))?;
        check((methods.set_title)(dialog.as_ptr(), title.as_ptr()))?;

        let _watch = Watch::start(dialog, cancel);
        if cancel.requested() {
            return Ok(None);
        }
        let owner = owner.map_or(null_mut(), |owner| owner.0 as HWND);
        let result = (methods.show)(dialog.as_ptr(), owner);
        if result == CANCELLED || cancel.requested() {
            return Ok(None);
        }
        check(result)?;
        object(|out| (methods.get_result)(dialog.as_ptr(), out))?
    };

    let mut path: PWSTR = null_mut();
    // SAFETY: GetResult returned an IShellItem. On success GetDisplayName hands over a string from
    // the COM allocator.
    let path = unsafe {
        let methods: &ShellItemVtbl = item.vtable();
        check((methods.get_display_name)(
            item.as_ptr(),
            SIGDN_FILESYSPATH,
            &mut path,
        ))?;
        take_string(path)
    };
    Ok(Some(PathBuf::from(path)))
}

/// The dialog that this thread shows.
struct Shown {
    dialog: *mut c_void,
    cancel: Cancel,
    asked: u32,
}

thread_local! {
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

/// Closes the dialog of this thread when it is asked to. Nothing else gets a word in while the
/// dialog runs its message loop, but every such loop dispatches the timers of its thread.
struct Watch(usize);

impl Watch {
    fn start(dialog: &Interface, cancel: &Cancel) -> Self {
        SHOWN.set(Some(Shown {
            dialog: dialog.as_ptr(),
            cancel: cancel.clone(),
            asked: 0,
        }));
        // SAFETY: the callback lives as long as the program. Without a timer, which is the worst
        // that can happen, only the user can close the dialog.
        Self(unsafe { SetTimer(null_mut(), 0, WATCH_MS, Some(close_on_request)) })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: ends the timer that this thread started, if it has one.
        unsafe { KillTimer(null_mut(), self.0) };
        SHOWN.set(None);
    }
}

unsafe extern "system" fn close_on_request(_: HWND, _: u32, _: usize, _: u32) {
    let request = SHOWN.with_borrow_mut(|shown| {
        let shown = shown.as_mut().filter(|shown| shown.cancel.requested())?;
        shown.asked += 1;
        Some((shown.dialog, shown.asked))
    });
    let Some((dialog, asked)) = request else {
        return;
    };
    // SAFETY: the dialog outlives its `Watch`, and this is its thread.
    unsafe {
        // A message box on top of the dialog, about a missing file for example, has to go first.
        EnumThreadWindows(GetCurrentThreadId(), Some(close_dialog_window), 0);
        let methods = &**dialog.cast::<*const FileOpenDialogVtbl>();
        (methods.close)(dialog, CANCELLED);
        if asked > PATIENCE {
            // Another program's dialog may not know how to close. A modal loop ends with this.
            PostQuitMessage(0);
        }
    }
}

/// Only dialogs: COM keeps hidden windows of its own on this thread.
unsafe extern "system" fn close_dialog_window(window: HWND, _: LPARAM) -> BOOL {
    let mut class = [0_u16; 16];
    // SAFETY: the pointer and the length describe `class`.
    let length = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) };
    if class[..length.max(0) as usize]
        .iter()
        .copied()
        .eq("#32770".encode_utf16())
    {
        // SAFETY: the message carries no pointer.
        unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
    }
    TRUE
}

/// COM on the calling thread. The dialog needs a single-threaded apartment, which a thread with
/// a window normally is and a new thread becomes here.
struct Apartment;

impl Apartment {
    fn enter() -> Result<Self> {
        let mode = COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE;
        // SAFETY: the reserved pointer is null.
        check(unsafe { CoInitializeEx(null(), mode as u32) })?;
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: balances the successful call in `enter`, on the same thread.
        unsafe { CoUninitialize() };
    }
}

/// One reference to a COM object, released on drop.
struct Interface(NonNull<c_void>);

impl Interface {
    fn as_ptr(&self) -> *mut c_void {
        self.0.as_ptr()
    }

    /// # Safety
    /// `V` has to describe the interface this pointer was obtained for.
    unsafe fn vtable<V>(&self) -> &V {
        // SAFETY: an interface pointer points to the pointer to its virtual table.
        unsafe { &**self.as_ptr().cast::<*const V>() }
    }
}

impl Drop for Interface {
    fn drop(&mut self) {
        // SAFETY: every interface starts with IUnknown, and this is the reference held here.
        unsafe { (self.vtable::<IUnknown_Vtbl>().Release)(self.as_ptr()) };
    }
}

/// Runs a call that returns a COM object through an out pointer.
///
/// # Safety
/// When `call` succeeds, it has to hand over a reference to the object it stored.
unsafe fn object(call: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<Interface> {
    let mut object: *mut c_void = null_mut();
    check(call(&mut object))?;
    NonNull::new(object)
        .map(Interface)
        .context("the Windows file dialog returned nothing")
}

fn check(result: HRESULT) -> Result<()> {
    if result >= 0 {
        return Ok(());
    }
    Err(io::Error::from_raw_os_error(result)).context("the Windows file dialog failed")
}

/// Copies a string and gives it back to COM.
///
/// # Safety
/// `text` has to be a NUL-terminated string from the COM allocator that nobody uses afterwards.
unsafe fn take_string(text: PWSTR) -> OsString {
    // SAFETY: the caller vouches for `text`, which is read up to its NUL.
    unsafe {
        let length = (0..).take_while(|&index| *text.add(index) != 0).count();
        let copy = OsString::from_wide(slice::from_raw_parts(text, length));
        CoTaskMemFree(text.cast::<c_void>());
        copy
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

// windows-sys has the classes and constants of COM but no interfaces. These follow the method
// order of ShObjIdl_core.h up to the last method used; the arrays stand for methods that are not.

#[repr(C)]
struct FileOpenDialogVtbl {
    _unknown: IUnknown_Vtbl,
    show: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT,
    set_file_types:
        unsafe extern "system" fn(*mut c_void, u32, *const COMDLG_FILTERSPEC) -> HRESULT,
    /// SetFileTypeIndex, GetFileTypeIndex, Advise, Unadvise
    _events: [usize; 4],
    set_options: unsafe extern "system" fn(*mut c_void, FILEOPENDIALOGOPTIONS) -> HRESULT,
    get_options: unsafe extern "system" fn(*mut c_void, *mut FILEOPENDIALOGOPTIONS) -> HRESULT,
    /// SetDefaultFolder, SetFolder, GetFolder, GetCurrentSelection, SetFileName, GetFileName
    _selection: [usize; 6],
    set_title: unsafe extern "system" fn(*mut c_void, PCWSTR) -> HRESULT,
    /// SetOkButtonLabel, SetFileNameLabel
    _labels: [usize; 2],
    get_result: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
    /// AddPlace, SetDefaultExtension
    _places: [usize; 2],
    close: unsafe extern "system" fn(*mut c_void, HRESULT) -> HRESULT,
}

#[repr(C)]
struct ShellItemVtbl {
    _unknown: IUnknown_Vtbl,
    /// BindToHandler, GetParent
    _navigation: [usize; 2],
    get_display_name: unsafe extern "system" fn(*mut c_void, SIGDN, *mut PWSTR) -> HRESULT,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::offset_of;

    #[test]
    fn a_filter_lists_every_extension() {
        assert_eq!(DATA.pattern(), "*.csv;*.json");
        assert_eq!(PROGRAM.pattern(), "*.exe");
    }

    #[test]
    fn a_typed_name_needs_a_listed_extension() {
        for name in ["run.csv", "run.JSON", r"C:\Captures\game 1.2.csv"] {
            assert!(DATA.accepts(Path::new(name)), "{name}");
        }
        for name in ["run.txt", "run.csv.exe", "run.", "csv"] {
            assert!(!DATA.accepts(Path::new(name)), "{name}");
        }
        assert!(PROGRAM.accepts(Path::new("PresentMon-x64.exe")));
        assert!(!PROGRAM.accepts(Path::new("PresentMon.bat")));
    }

    #[test]
    fn strings_for_windows_end_with_nul() {
        assert_eq!(wide("ß™"), [0xDF, 0x2122, 0]);
        assert_eq!(wide(""), [0]);
    }

    #[test]
    fn only_negative_results_are_errors() {
        assert!(check(0).is_ok());
        // S_FALSE: COM was already initialized on this thread.
        assert!(check(1).is_ok());

        assert_eq!(CANCELLED as u32, 0x8007_04C7);
        let error = check(CANCELLED).unwrap_err();
        let code = error
            .downcast_ref::<io::Error>()
            .and_then(io::Error::raw_os_error);
        assert_eq!(code, Some(CANCELLED));
    }

    /// Slot numbers counted in ShObjIdl_core.h, with IUnknown in 0 to 2. A wrong one would call
    /// another method.
    #[test]
    fn methods_sit_in_the_slots_of_the_sdk_header() {
        let slot = |offset: usize| offset / size_of::<usize>();
        assert_eq!(slot(offset_of!(FileOpenDialogVtbl, show)), 3);
        assert_eq!(slot(offset_of!(FileOpenDialogVtbl, set_file_types)), 4);
        assert_eq!(slot(offset_of!(FileOpenDialogVtbl, set_options)), 9);
        assert_eq!(slot(offset_of!(FileOpenDialogVtbl, get_options)), 10);
        assert_eq!(slot(offset_of!(FileOpenDialogVtbl, set_title)), 17);
        assert_eq!(slot(offset_of!(FileOpenDialogVtbl, get_result)), 20);
        assert_eq!(slot(offset_of!(FileOpenDialogVtbl, close)), 23);
        assert_eq!(slot(offset_of!(ShellItemVtbl, get_display_name)), 5);
    }

    /// What a dialog does once it is shown.
    #[derive(Clone, Copy, PartialEq)]
    enum Act {
        Choose,
        Fail,
        /// Runs a message loop like a real one, until it is closed.
        Wait,
        /// The same, but like another program's window it does not react to `Close`.
        Ignore,
    }

    /// What it was told before and meanwhile.
    #[derive(Debug, Default, PartialEq)]
    struct Told {
        options: FILEOPENDIALOGOPTIONS,
        filter: Option<[String; 2]>,
        title: String,
        owner: isize,
        closed: bool,
    }

    /// Stands in for the dialog and, with the same address, for the file chosen in it.
    #[repr(C)]
    struct Fake {
        methods: *const c_void,
        act: Act,
        told: RefCell<Told>,
        item: *const ShellItemVtbl,
    }

    impl Fake {
        unsafe fn of<'a>(this: *mut c_void) -> &'a Self {
            // SAFETY: the tests only pass the address of a live `Fake`.
            unsafe { &*this.cast::<Self>() }
        }
    }

    unsafe fn text(from: PCWSTR) -> String {
        // SAFETY: the caller passes a string that ends with NUL.
        let length = (0..).take_while(|&i| unsafe { *from.add(i) } != 0).count();
        String::from_utf16_lossy(unsafe { slice::from_raw_parts(from, length) })
    }

    unsafe extern "system" fn query(
        _: *mut c_void,
        _: *const GUID,
        _: *mut *mut c_void,
    ) -> HRESULT {
        0x8000_4002_u32 as HRESULT
    }

    unsafe extern "system" fn count(_: *mut c_void) -> u32 {
        1
    }

    unsafe extern "system" fn fake_show(this: *mut c_void, owner: HWND) -> HRESULT {
        use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, MSG};
        // SAFETY: see `Fake::of`. The message is writable.
        unsafe {
            let fake = Fake::of(this);
            fake.told.borrow_mut().owner = owner as isize;
            match fake.act {
                Act::Choose => 0,
                Act::Fail => 0x8000_4005_u32 as HRESULT,
                Act::Wait | Act::Ignore => {
                    let mut message = MSG::default();
                    while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                        DispatchMessageW(&message);
                        if fake.act == Act::Wait && fake.told.borrow().closed {
                            break;
                        }
                    }
                    CANCELLED
                }
            }
        }
    }

    unsafe extern "system" fn set_file_types(
        this: *mut c_void,
        count: u32,
        filters: *const COMDLG_FILTERSPEC,
    ) -> HRESULT {
        assert_eq!(count, 1);
        // SAFETY: see `Fake::of`. There is one filter.
        unsafe {
            let filter = [text((*filters).pszName), text((*filters).pszSpec)];
            Fake::of(this).told.borrow_mut().filter = Some(filter);
        }
        0
    }

    unsafe extern "system" fn set_options(
        this: *mut c_void,
        options: FILEOPENDIALOGOPTIONS,
    ) -> HRESULT {
        // SAFETY: see `Fake::of`.
        unsafe { Fake::of(this) }.told.borrow_mut().options = options;
        0
    }

    unsafe extern "system" fn get_options(
        _: *mut c_void,
        options: *mut FILEOPENDIALOGOPTIONS,
    ) -> HRESULT {
        // SAFETY: the caller passes a place for them.
        unsafe { *options = 0x8000_0000 };
        0
    }

    unsafe extern "system" fn set_title(this: *mut c_void, title: PCWSTR) -> HRESULT {
        // SAFETY: see `Fake::of`.
        unsafe { Fake::of(this).told.borrow_mut().title = text(title) };
        0
    }

    unsafe extern "system" fn get_result(this: *mut c_void, item: *mut *mut c_void) -> HRESULT {
        // SAFETY: see `Fake::of`. Its last field starts an object of its own.
        unsafe { *item = (&raw const Fake::of(this).item).cast_mut().cast() };
        0
    }

    unsafe extern "system" fn fake_close(this: *mut c_void, result: HRESULT) -> HRESULT {
        assert_eq!(result, CANCELLED);
        // SAFETY: see `Fake::of`.
        unsafe { Fake::of(this) }.told.borrow_mut().closed = true;
        0
    }

    unsafe extern "system" fn get_display_name(
        _: *mut c_void,
        form: SIGDN,
        name: *mut PWSTR,
    ) -> HRESULT {
        assert_eq!(form, SIGDN_FILESYSPATH);
        let path = wide(r"C:\Captures\run.csv");
        // SAFETY: the block is as long as the copy, and the caller passes a place for its address.
        unsafe {
            let copy = windows_sys::Win32::System::Com::CoTaskMemAlloc(size_of_val(&path[..]));
            copy.cast::<u16>().copy_from(path.as_ptr(), path.len());
            *name = copy.cast();
        }
        0
    }

    /// Shows a dialog that does `act` on a thread of its own, as the desktop does.
    fn run(act: Act, what: Pick, cancel: &Cancel) -> (Result<Option<PathBuf>>, Told) {
        let cancel = cancel.clone();
        let shown = std::thread::spawn(move || {
            let unknown = || IUnknown_Vtbl {
                QueryInterface: query,
                AddRef: count,
                Release: count,
            };
            let methods = FileOpenDialogVtbl {
                _unknown: unknown(),
                show: fake_show,
                set_file_types,
                _events: [0; 4],
                set_options,
                get_options,
                _selection: [0; 6],
                set_title,
                _labels: [0; 2],
                get_result,
                _places: [0; 2],
                close: fake_close,
            };
            let item = ShellItemVtbl {
                _unknown: unknown(),
                _navigation: [0; 2],
                get_display_name,
            };
            let mut fake = Fake {
                methods: (&raw const methods).cast(),
                act,
                told: RefCell::default(),
                item: &item,
            };
            let dialog = Interface(NonNull::from(&mut fake).cast());
            let owner = Some(Owner::new(0x1234));
            let answer = show(&dialog, what.files(), owner, &cancel);
            drop(dialog);
            (answer, fake.told.take())
        });
        shown.join().unwrap()
    }

    #[test]
    fn a_dialog_keeps_its_filter_and_flags_and_belongs_to_the_window() {
        let never = Cancel::default();
        for (what, filter, title) in [
            (
                Pick::Data,
                Some(["CSV and JSON files (*.csv;*.json)", "*.csv;*.json"]),
                "Open file",
            ),
            (
                Pick::Program,
                Some(["Programs (*.exe)", "*.exe"]),
                "Select PresentMon",
            ),
            (Pick::Folder, None, "Select folder"),
        ] {
            let (answer, told) = run(Act::Choose, what, &never);
            let path = answer.unwrap().unwrap();
            assert_eq!(path, Path::new(r"C:\Captures\run.csv"));
            let folders = if what == Pick::Folder {
                FOS_PICKFOLDERS
            } else {
                0
            };
            let expected = Told {
                // What Windows sets by itself stays.
                options: 0x8000_0000 | OPTIONS | folders,
                filter: filter.map(|texts| texts.map(str::to_owned)),
                title: title.to_owned(),
                owner: 0x1234,
                closed: false,
            };
            assert_eq!(told, expected);
        }
        assert!(run(Act::Fail, Pick::Data, &never).0.is_err());
    }

    #[test]
    fn a_request_closes_an_open_dialog_even_if_it_does_not_listen() {
        for act in [Act::Wait, Act::Ignore] {
            let cancel = Cancel::default();
            let (answer, told) = std::thread::scope(|scope| {
                let dialog = scope.spawn(|| run(act, Pick::Data, &cancel));
                std::thread::sleep(std::time::Duration::from_millis(50));
                assert!(!dialog.is_finished(), "nobody has asked yet");
                cancel.request();
                dialog.join().unwrap()
            });
            assert_eq!(answer.unwrap(), None);
            assert!(told.closed);
        }
        // Asked before it opens, it never does.
        let cancel = Cancel::default();
        cancel.request();
        let (answer, told) = run(Act::Choose, Pick::Data, &cancel);
        assert_eq!((answer.unwrap(), told.owner), (None, 0));
    }
}
