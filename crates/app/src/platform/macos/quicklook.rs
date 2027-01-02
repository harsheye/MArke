use crate::shell::PdfRender;
use arke_core::thumbs::Thumbnail;
use std::{
    ffi::{CString, c_char},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

unsafe extern "C" {
    fn arke_preview(paths: *const *const c_char, count: usize, selected: usize) -> bool;
    fn arke_thumbnail(path: *const c_char, side: u32, pixels: *mut u8, size: *mut u32) -> bool;
    fn arke_pdf(
        path: *const c_char,
        page: u32,
        w: u32,
        h: u32,
        pixels: *mut u8,
        size: *mut u32,
    ) -> u32;
}
fn local(path: &Path) -> Option<CString> {
    if !path.is_absolute() || arke_core::site::off_disk(path) {
        return None;
    }
    CString::new(path.as_os_str().as_bytes()).ok()
}

pub(crate) fn preview(current: &Path, mut selection: Vec<PathBuf>) -> bool {
    let index = selection
        .iter()
        .position(|p| p == current)
        .unwrap_or_else(|| {
            selection.clear();
            selection.push(current.into());
            0
        });
    let Some(names) = selection
        .iter()
        .map(|p| local(p))
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let pointers: Vec<_> = names.iter().map(|s| s.as_ptr()).collect();
    // SAFETY: all strings remain alive while AppKit copies the URLs.
    unsafe { arke_preview(pointers.as_ptr(), pointers.len(), index) }
}

fn bitmap(path: &Path, max: (u32, u32), page: Option<u32>) -> Option<PdfRender> {
    let name = local(path)?;
    let (w, h) = (max.0.clamp(1, 3072), max.1.clamp(1, 3072));
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let mut size = [0u32; 2];
    // SAFETY: the bridge bounds the output by w*h RGBA pixels and writes two
    // dimensions synchronously. Thumbnail requests always use a square bound.
    let pages = match page {
        // SAFETY: both output buffers cover the requested bounded PDF dimensions.
        Some(p) => unsafe {
            arke_pdf(name.as_ptr(), p, w, h, rgba.as_mut_ptr(), size.as_mut_ptr())
        },
        // SAFETY: the square thumbnail fits the allocated rectangle and size pair.
        None => u32::from(unsafe {
            arke_thumbnail(
                name.as_ptr(),
                w.min(h),
                rgba.as_mut_ptr(),
                size.as_mut_ptr(),
            )
        }),
    };
    let [width, height] = size;
    if pages == 0 || width == 0 || width > w || height == 0 || height > h {
        return None;
    }
    rgba.truncate((width * height * 4) as usize);
    for pixel in rgba.chunks_exact_mut(4) {
        let alpha = u32::from(pixel[3]);
        if (1..255).contains(&alpha) {
            for c in &mut pixel[..3] {
                *c = ((u32::from(*c) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    Some(PdfRender {
        pages,
        image: Thumbnail {
            width,
            height,
            rgba,
        },
    })
}
pub(crate) fn thumbnail(path: &Path, side: u32) -> Option<Thumbnail> {
    bitmap(path, (side, side), None).map(|p| p.image)
}
pub(crate) fn pdf(path: &Path, page: u32, max: (u32, u32)) -> Option<PdfRender> {
    bitmap(path, max, Some(page))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    #[test]
    fn mac_phase5_native_image_and_pdf() {
        let temp = tempfile::tempdir().unwrap();
        let png = temp.path().join("Preview #二.png");
        let doc = temp.path().join("Example.pdf");
        let svg = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/brand/arke.svg");
        for (input, output, format) in [(svg.as_path(), &png, "png"), (&png, &doc, "pdf")] {
            assert!(
                Command::new("/usr/bin/sips")
                    .args(["-s", "format", format, "-z", "128", "128"])
                    .arg(input)
                    .arg("--out")
                    .arg(output)
                    .output()
                    .unwrap()
                    .status
                    .success()
            );
        }
        let image = thumbnail(&png, 96).expect("native image thumbnail");
        assert_eq!((image.width, image.height), (96, 96));
        assert!(image.rgba.chunks_exact(4).any(|p| p[3] > 0));
        let page = pdf(&doc, 0, (160, 80)).expect("first page");
        assert_eq!(page.pages, 1);
        assert_eq!((page.image.width, page.image.height), (80, 80));
        assert!(page.image.rgba.iter().any(|&c| c < 240));
        assert!(pdf(&doc, 1, (80, 80)).is_none());
        assert!(thumbnail(&doc, 96).is_some());
        assert!(thumbnail(&temp.path().join("missing.jpg"), 64).is_none());
    }
}
