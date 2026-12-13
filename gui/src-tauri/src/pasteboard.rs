//! ⌘V in a field that takes files (the Conversation composer): the files on
//! the macOS pasteboard, or the image on it stored under `<clash data>/drops/`
//! like a dropped file. clash's own ⌘V handler reads the clipboard as text,
//! so without this a copied screenshot pastes nothing. Elsewhere the page's
//! own paste event carries the files, and this answers none.

/// What a paste is, from what the pasteboard holds: files win (Finder puts
/// the file's name as text and its icon as an image beside them), then text,
/// so a copied paragraph that also carries a picture still pastes as words.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, PartialEq, Eq)]
enum Source {
    Files,
    Text,
    Image,
    Nothing,
}

#[cfg(any(target_os = "macos", test))]
fn source(files: bool, text: bool, image: bool) -> Source {
    if files {
        Source::Files
    } else if text {
        Source::Text
    } else if image {
        Source::Image
    } else {
        Source::Nothing
    }
}

/// The paths a paste attaches; empty when it is text (or nothing), which the
/// frontend then pastes as before.
#[tauri::command]
pub(crate) async fn clipboard_files() -> Result<Vec<String>, String> {
    crate::try_blocking(read).await
}

#[cfg(target_os = "macos")]
fn read() -> Result<Vec<String>, String> {
    // A blocking-pool thread has no autorelease pool of its own, and lives on.
    let board = objc2::rc::autoreleasepool(|_| macos::Board::read());
    match source(!board.files.is_empty(), board.text, board.image.is_some()) {
        Source::Files => Ok(board.files),
        Source::Image => {
            let png = board.image.unwrap_or_default();
            let dir = clash::infrastructure::config::Config::clash_data_dir().join("drops");
            clash::infrastructure::drops::save_dropped_file(&dir, "clipboard.png", &png)
                .map(|p| vec![p.to_string_lossy().into_owned()])
                .map_err(|e| e.to_string())
        }
        Source::Text | Source::Nothing => Ok(Vec::new()),
    }
}

#[cfg(not(target_os = "macos"))]
fn read() -> Result<Vec<String>, String> {
    Ok(Vec::new())
}

#[cfg(target_os = "macos")]
mod macos {
    use objc2_app_kit::{
        NSBitmapImageFileType, NSBitmapImageRep, NSPasteboard, NSPasteboardTypeFileURL,
        NSPasteboardTypePNG, NSPasteboardTypeString, NSPasteboardTypeTIFF,
    };
    use objc2_foundation::{NSDictionary, NSURL};

    /// What the general pasteboard holds, read once.
    pub(super) struct Board {
        pub files: Vec<String>,
        pub text: bool,
        /// The image as PNG bytes.
        pub image: Option<Vec<u8>>,
    }

    impl Board {
        pub fn read() -> Self {
            let board = NSPasteboard::generalPasteboard();
            // SAFETY: AppKit's pasteboard type constants, valid for the process.
            let (file_url, string, png, tiff) = unsafe {
                (
                    NSPasteboardTypeFileURL,
                    NSPasteboardTypeString,
                    NSPasteboardTypePNG,
                    NSPasteboardTypeTIFF,
                )
            };
            let files = board
                .pasteboardItems()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.stringForType(file_url))
                        .filter_map(|url| NSURL::URLWithString(&url))
                        .filter_map(|url| url.path())
                        .map(|p| p.to_string())
                        .collect()
                })
                .unwrap_or_default();
            let text = board
                .stringForType(string)
                .is_some_and(|s| !s.to_string().trim().is_empty());
            let image = board.dataForType(png).map(|d| d.to_vec()).or_else(|| {
                let tiff = board.dataForType(tiff)?;
                let rep = NSBitmapImageRep::imageRepWithData(&tiff)?;
                // SAFETY: an empty properties dictionary is always valid.
                let data = unsafe {
                    rep.representationUsingType_properties(
                        NSBitmapImageFileType::PNG,
                        &NSDictionary::new(),
                    )
                }?;
                Some(data.to_vec())
            });
            Self { files, text, image }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_win_then_text_then_an_image() {
        assert_eq!(source(true, true, true), Source::Files);
        assert_eq!(source(false, true, true), Source::Text);
        assert_eq!(source(false, false, true), Source::Image);
        assert_eq!(source(false, false, false), Source::Nothing);
    }
}
