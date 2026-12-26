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
    // The native bridge copies both buffers before dispatching to AppKit.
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
        // The callback is synchronous and all strings are copied here.
        unsafe {
            let apps = &mut *context.cast::<Vec<TypeApp>>();
            apps.push(TypeApp {
                id: CStr::from_ptr(id).to_string_lossy().into_owned(),
                name: CStr::from_ptr(name).to_string_lossy().into_owned(),
                icon: None,
            });
        }
    }
    let mut apps = Vec::new();
    if let Ok(file) = local(path) {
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
