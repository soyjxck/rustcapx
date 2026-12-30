//! File and folder pickers: the common item dialog, which the C# app shows as well.
//!
//! A picker blocks the calling thread until it closes. On the UI thread it is modal to the
//! active window, on any other thread it has no owner.

use anyhow::{Context, Result, ensure};
use std::{
    ffi::{OsString, c_void},
    io,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::{NonNull, null, null_mut},
    slice,
};
use windows_sys::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND},
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
        },
        UI::{
            Input::KeyboardAndMouse::GetActiveWindow,
            Shell::{
                Common::COMDLG_FILTERSPEC, FILEOPENDIALOGOPTIONS, FOS_DONTADDTORECENT,
                FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST,
                FOS_PICKFOLDERS, FileOpenDialog, SIGDN, SIGDN_FILESYSPATH,
            },
        },
    },
    core::{GUID, HRESULT, IUnknown_Vtbl, PCWSTR, PWSTR},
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

/// Asks for a CSV or JSON file, a capture or a sensor log. `None` means the user cancelled.
pub fn open_file() -> Result<Option<PathBuf>> {
    pick_file(&DATA)
}

/// Asks for the PresentMon executable. `None` means the user cancelled.
pub fn open_executable() -> Result<Option<PathBuf>> {
    pick_file(&PROGRAM)
}

/// Asks for a folder. `None` means the user cancelled.
pub fn select_folder() -> Result<Option<PathBuf>> {
    show("Select folder", None)
}

/// The filter only hides other files. A typed name can still be one of them, so it is checked.
fn pick_file(kind: &FileKind) -> Result<Option<PathBuf>> {
    let path = show(kind.title, Some(kind))?;
    if let Some(path) = &path {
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

/// Shows a picker for `files`, or for folders without them.
fn show(title: &str, files: Option<&FileKind>) -> Result<Option<PathBuf>> {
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
    // SAFETY: `dialog` is an IFileOpenDialog.
    let methods: &FileOpenDialogVtbl = unsafe { dialog.vtable() };

    let title = wide(title);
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

        // Null unless the calling thread owns the active window.
        let owner = GetActiveWindow();
        let result = (methods.show)(dialog.as_ptr(), owner);
        if result == CANCELLED {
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
        assert_eq!(slot(offset_of!(ShellItemVtbl, get_display_name)), 5);
    }
}
