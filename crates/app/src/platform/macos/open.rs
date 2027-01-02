use crate::shell::{ShellError, TypeApp};
use std::ffi::{CStr, CString, c_char, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

unsafe extern "C" {
    fn marke_open_item(path: *const c_char, app: *const c_char, reveal: bool, choose: bool);
    fn marke_type_apps(
        path: *const c_char,
        context: *mut c_void,
        push: extern "C" fn(*mut c_void, *const c_char, *const c_char),
    );
}

fn local(path: &Path) -> std::io::Result<CString> {
    if !path.is_absolute() || arke_core::site::off_disk(path) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    Ok(CString::new(path.as_os_str().as_bytes())?)
}

pub(crate) fn dispatch(
    path: &Path,
    app: Option<&Path>,
    reveal: bool,
    choose: bool,
) -> Result<(), ShellError> {
    let file = local(path)?;
    let app = app.map(local).transpose()?;
    // SAFETY: file and optional application C strings live until the bridge copies them.
    unsafe {
        marke_open_item(
            file.as_ptr(),
            app.as_ref().map_or(std::ptr::null(), |a| a.as_ptr()),
            reveal,
            choose,
        )
    };
    Ok(())
}

pub(crate) fn apps(path: &Path) -> Vec<TypeApp> {
    extern "C" fn push(context: *mut c_void, id: *const c_char, name: *const c_char) {
        if id.is_null() || name.is_null() {
            return;
        }
        // SAFETY: marke_type_apps passes the caller's exclusively borrowed vector synchronously.
        let apps = unsafe { &mut *context.cast::<Vec<TypeApp>>() };
        // SAFETY: both non-null arguments are NUL-terminated for the callback duration.
        let id = unsafe { CStr::from_ptr(id) }.to_string_lossy().into_owned();
        // SAFETY: copy the callback's NUL-terminated name before returning.
        let name = unsafe { CStr::from_ptr(name) }
            .to_string_lossy()
            .into_owned();
        apps.push(TypeApp {
            id,
            name,
            icon: None,
        });
    }
    let mut apps = Vec::new();
    if let Ok(file) = local(path) {
        // SAFETY: file and the exclusive vector borrow outlive all synchronous callbacks.
        unsafe { marke_type_apps(file.as_ptr(), std::ptr::from_mut(&mut apps).cast(), push) };
    }
    apps
}

#[cfg(test)]
mod tests {
    #[test]
    fn mac_open_handlers() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["Marke test.png", "Marke #1.txt", "Marke movie.mp4"] {
            let path = dir.path().join(name);
            std::fs::write(&path, b"test").unwrap();
            let apps = super::apps(&path);
            assert!(
                apps.iter()
                    .any(|app| std::path::Path::new(&app.id).is_dir() && !app.name.is_empty()),
                "{name}"
            );
        }
        assert!(super::apps(std::path::Path::new("relative")).is_empty());
    }
}
