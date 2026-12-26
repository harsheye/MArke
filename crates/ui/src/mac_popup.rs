use crate::popup::{InFront, Monitor, ScreenRect};
unsafe extern "C" {
    fn marke_window(view: *mut std::ffi::c_void) -> isize;
    fn marke_screen(rect: *mut i32, scale: *mut f32);
    fn marke_position(n: isize, x: i32, y: i32, w: i32, h: i32);
    fn marke_ignore(n: isize);
    fn marke_active(n: isize) -> bool;
}
pub(crate) fn number(handle: raw_window_handle::AppKitWindowHandle) -> isize {
    unsafe { marke_window(handle.ns_view.as_ptr()) }
}
pub(crate) fn monitors() -> Vec<Monitor> {
    let mut r = [0; 6];
    let mut scale = 1.;
    unsafe { marke_screen(r.as_mut_ptr(), &mut scale) };
    vec![Monitor {
        bounds: ScreenRect::new(0, 0, r[0], r[1]),
        work: ScreenRect::new(r[2], r[3], r[4] - r[2], r[5] - r[3]),
        scale,
    }]
}
pub(crate) fn move_popup(n: isize, r: ScreenRect) {
    unsafe { marke_position(n, r.left, r.top, r.right - r.left, r.bottom - r.top) }
}
pub(crate) fn pass_mouse_through(n: isize) {
    unsafe { marke_ignore(n) }
}
pub(crate) fn whose_in_front(n: isize) -> InFront {
    if unsafe { marke_active(n) } {
        InFront::This
    } else {
        InFront::Other
    }
}
pub(crate) fn in_front() -> &'static str {
    "AppKit"
}
