//! Exchange file URLs with Finder. Only a cut made by this process can imply a move.
use crate::shell::{ClipboardFiles, ShellError};
use objc2::{rc::autoreleasepool, runtime::ProtocolObject};
use objc2_app_kit::{NSPasteboard, NSPasteboardWriting};
use objc2_foundation::{NSArray, NSString, NSURL};
use std::{
    io,
    sync::atomic::{AtomicIsize, Ordering},
};

static CUT: AtomicIsize = AtomicIsize::new(-1);
fn put(pb: &NSPasteboard, files: &ClipboardFiles) -> Result<u32, ShellError> {
    let urls = files
        .paths
        .iter()
        .map(|p| {
            let url = NSURL::from_file_path(p).ok_or(io::ErrorKind::InvalidInput)?;
            Ok::<_, io::Error>(ProtocolObject::<dyn NSPasteboardWriting>::from_retained(
                url,
            ))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let items = NSArray::from_retained_slice(&urls);
    pb.clearContents();
    if !pb.writeObjects(&items) {
        return Err(io::Error::other("Cannot write file URLs to clipboard").into());
    }
    let seq = pb.changeCount();
    CUT.store(if files.cut { seq } else { -1 }, Ordering::Release);
    Ok(seq as u32)
}
fn get(pb: &NSPasteboard) -> Option<(ClipboardFiles, u32)> {
    let seq = pb.changeCount();
    let ty = NSString::from_str("public.file-url");
    let paths: Vec<_> = pb
        .pasteboardItems()?
        .iter()
        .filter_map(|item| {
            let url = NSURL::URLWithString(&*item.stringForType(&ty)?)?;
            if !url.isFileURL()
                || url
                    .host()
                    .is_some_and(|h| !h.is_empty() && h.to_string() != "localhost")
            {
                return None;
            }
            url.to_file_path().filter(|p| p.is_absolute())
        })
        .collect();
    if paths.is_empty() || pb.changeCount() != seq {
        return None;
    }
    Some((
        ClipboardFiles {
            paths,
            cut: CUT.load(Ordering::Acquire) == seq,
        },
        seq as u32,
    ))
}
pub(crate) fn write(files: &ClipboardFiles) -> Result<u32, ShellError> {
    autoreleasepool(|_| put(&NSPasteboard::generalPasteboard(), files))
}
pub(crate) fn read() -> Result<Option<(ClipboardFiles, u32)>, ShellError> {
    Ok(autoreleasepool(|_| get(&NSPasteboard::generalPasteboard())))
}
pub(crate) fn seq() -> u32 {
    autoreleasepool(|_| NSPasteboard::generalPasteboard().changeCount() as u32)
}
pub(crate) fn clear(seq: u32) {
    autoreleasepool(|_| {
        let pb = NSPasteboard::generalPasteboard();
        if pb.changeCount() as u32 == seq {
            pb.clearContents();
        }
    })
}
pub(crate) fn has_files() -> bool {
    autoreleasepool(|_| {
        NSPasteboard::generalPasteboard()
            .availableTypeFromArray(&NSArray::from_slice(&[&*NSString::from_str(
                "public.file-url",
            )]))
            .is_some()
    })
}
pub(crate) fn text(s: &str) -> Result<(), ShellError> {
    autoreleasepool(|_| {
        let pb = NSPasteboard::generalPasteboard();
        pb.clearContents();
        if pb.setString_forType(
            &NSString::from_str(s),
            &NSString::from_str("public.utf8-plain-text"),
        ) {
            Ok(())
        } else {
            Err(io::Error::other("Cannot write clipboard text").into())
        }
    })
}

#[test]
fn mac_private_pasteboard() {
    autoreleasepool(|_| {
        let pb = NSPasteboard::pasteboardWithUniqueName();
        let mut files = ClipboardFiles {
            paths: vec!["/tmp/space #1.txt".into(), "/tmp/二".into()],
            cut: true,
        };
        for cut in [true, false] {
            files.cut = cut;
            let seq = put(&pb, &files).unwrap();
            let (read, id) = get(&pb).unwrap();
            assert_eq!(read.paths, files.paths);
            assert_eq!(read.cut, cut);
            assert_eq!(id, seq);
        }
        pb.clearContents();
        assert!(get(&pb).is_none());
    });
}
