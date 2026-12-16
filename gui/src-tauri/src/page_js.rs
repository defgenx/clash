//! Scripts and pictures from a browser tab's WKWebView, which Tauri's
//! `eval` cannot give back: `call` runs a function body and returns the
//! string it resolves to, `snapshot` takes a PNG of what the tab shows.
//! WKWebView on macOS, WebKitGTK on Linux.

use std::time::Duration;

/// The script world a call runs in. `Page` sees the page's own variables;
/// `Client` shares only its DOM, so the page cannot see or tamper with it.
#[derive(Clone, Copy)]
pub(crate) enum World {
    Page,
    Client,
}

/// The isolated world's name on WebKitGTK (any name but none is isolated).
#[cfg(target_os = "linux")]
const CLIENT_WORLD: &str = "clash";

/// Runs `body` as the body of an async function in `world` and returns
/// what it resolves to when that is a string. A thrown error is `Err` with
/// the page's message.
#[cfg(target_os = "macos")]
pub(crate) async fn call(
    wv: &tauri::Webview,
    body: String,
    world: World,
    timeout: Duration,
) -> Result<Option<String>, String> {
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2::{msg_send, ClassType};
    use objc2_foundation::NSString;

    let (tx, rx) = tokio::sync::oneshot::channel::<Result<Option<String>, String>>();
    let tx = std::sync::Mutex::new(Some(tx));
    wv.with_webview(move |pw| {
        let wk: *mut AnyObject = pw.inner().cast();
        let js = NSString::from_str(&body);
        let Some(worlds) = AnyClass::get(c"WKContentWorld") else {
            if let Some(tx) = tx.lock().ok().and_then(|mut t| t.take()) {
                let _ = tx.send(Err("this macOS has no WKContentWorld".into()));
            }
            return;
        };
        // SAFETY: class methods of WKContentWorld returning a shared world.
        let world: *mut AnyObject = unsafe {
            match world {
                World::Page => msg_send![worlds, pageWorld],
                World::Client => msg_send![worlds, defaultClientWorld],
            }
        };
        let done = block2::RcBlock::new(move |result: *mut AnyObject, error: *mut AnyObject| {
            // SAFETY: `result` is nil or an Objective-C object, read as a
            // string only after `isKindOfClass:` says it is one; `error` is
            // nil or an NSError.
            let answer = unsafe {
                if !error.is_null() {
                    Err(error_text(error))
                } else if result.is_null() {
                    Ok(None)
                } else {
                    let is_string: Bool = msg_send![result, isKindOfClass: NSString::class()];
                    Ok(is_string
                        .as_bool()
                        .then(|| (*(result as *const NSString)).to_string()))
                }
            };
            if let Some(tx) = tx.lock().ok().and_then(|mut t| t.take()) {
                let _ = tx.send(answer);
            }
        });
        let none: *mut AnyObject = std::ptr::null_mut();
        // SAFETY: `wk` is the tab's live WKWebView (`with_webview` runs on the
        // main thread); WebKit retains the block until it is called.
        unsafe {
            let _: () = msg_send![
                wk,
                callAsyncJavaScript: &*js,
                arguments: none,
                inFrame: none,
                inContentWorld: world,
                completionHandler: &*done
            ];
        }
    })
    .map_err(|e| e.to_string())?;
    match tokio::time::timeout(timeout, rx).await {
        Ok(Ok(answer)) => answer,
        _ => Err("the page did not answer in time".into()),
    }
}

/// An NSError from a script: the page's exception message when WebKit
/// carries one, else its description.
#[cfg(target_os = "macos")]
unsafe fn error_text(error: *mut objc2::runtime::AnyObject) -> String {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    use objc2_foundation::NSString;
    let info: *mut AnyObject = msg_send![error, userInfo];
    if !info.is_null() {
        let key = NSString::from_str("WKJavaScriptExceptionMessage");
        let msg: *mut AnyObject = msg_send![info, objectForKey: &*key];
        if !msg.is_null() {
            return (*(msg as *const NSString)).to_string();
        }
    }
    let desc: *mut AnyObject = msg_send![error, localizedDescription];
    if desc.is_null() {
        "the script failed".into()
    } else {
        (*(desc as *const NSString)).to_string()
    }
}

#[cfg(target_os = "linux")]
pub(crate) async fn call(
    wv: &tauri::Webview,
    body: String,
    world: World,
    timeout: Duration,
) -> Result<Option<String>, String> {
    use javascriptcore::ValueExt;
    use webkit2gtk::WebViewExt;

    let (tx, rx) = tokio::sync::oneshot::channel::<Result<Option<String>, String>>();
    wv.with_webview(move |pw| {
        let world = match world {
            World::Page => None,
            World::Client => Some(CLIENT_WORLD),
        };
        pw.inner().call_async_javascript_function(
            &body,
            None,
            world,
            None,
            None::<&webkit2gtk::gio::Cancellable>,
            move |result| {
                let answer = match result {
                    Ok(v) if v.is_string() => Ok(Some(v.to_str().to_string())),
                    Ok(_) => Ok(None),
                    Err(e) => Err(e.message().to_string()),
                };
                let _ = tx.send(answer);
            },
        );
    })
    .map_err(|e| e.to_string())?;
    match tokio::time::timeout(timeout, rx).await {
        Ok(Ok(answer)) => answer,
        _ => Err("the page did not answer in time".into()),
    }
}

/// A PNG of what the tab shows.
pub(crate) struct Shot {
    pub png: Vec<u8>,
    pub width: u64,
    pub height: u64,
}

/// Takes a picture of the tab, `css_width` pixels wide — one image pixel
/// per CSS pixel, so a point in it is a point `click --at` takes.
#[cfg(target_os = "macos")]
pub(crate) async fn snapshot(wv: &tauri::Webview, css_width: f64) -> Result<Shot, String> {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};

    let (tx, rx) = tokio::sync::oneshot::channel::<Result<Shot, String>>();
    let tx = std::sync::Mutex::new(Some(tx));
    wv.with_webview(move |pw| {
        let wk: *mut AnyObject = pw.inner().cast();
        let send = move |r: Result<Shot, String>| {
            if let Some(tx) = tx.lock().ok().and_then(|mut t| t.take()) {
                let _ = tx.send(r);
            }
        };
        let (Some(config_class), Some(number), Some(rep_class), Some(dict)) = (
            AnyClass::get(c"WKSnapshotConfiguration"),
            AnyClass::get(c"NSNumber"),
            AnyClass::get(c"NSBitmapImageRep"),
            AnyClass::get(c"NSDictionary"),
        ) else {
            send(Err("screenshots are not available on this macOS".into()));
            return;
        };
        // SAFETY: plain AppKit/WebKit messages on the main thread; every
        // object read in the block is checked for nil first.
        unsafe {
            let window: *mut AnyObject = msg_send![wk, window];
            let scale: f64 = if window.is_null() {
                1.0
            } else {
                msg_send![window, backingScaleFactor]
            };
            let config: *mut AnyObject = msg_send![config_class, new];
            let points = (css_width / scale.max(1.0)).max(1.0);
            let width: *mut AnyObject = msg_send![number, numberWithDouble: points];
            let _: () = msg_send![config, setSnapshotWidth: width];
            let done =
                block2::RcBlock::new(move |image: *mut AnyObject, _error: *mut AnyObject| {
                    if image.is_null() {
                        send(Err("the tab gave no picture (is its page loaded?)".into()));
                        return;
                    }
                    let tiff: *mut AnyObject = msg_send![image, TIFFRepresentation];
                    let rep: *mut AnyObject = if tiff.is_null() {
                        std::ptr::null_mut()
                    } else {
                        msg_send![rep_class, imageRepWithData: tiff]
                    };
                    if rep.is_null() {
                        send(Err("the picture could not be read".into()));
                        return;
                    }
                    let props: *mut AnyObject = msg_send![dict, dictionary];
                    // NSBitmapImageFileTypePNG
                    let png: *mut AnyObject =
                        msg_send![rep, representationUsingType: 4usize, properties: props];
                    if png.is_null() {
                        send(Err("the picture could not be saved as PNG".into()));
                        return;
                    }
                    let len: usize = msg_send![png, length];
                    let bytes: *const u8 = msg_send![png, bytes];
                    let w: isize = msg_send![rep, pixelsWide];
                    let h: isize = msg_send![rep, pixelsHigh];
                    let png = std::slice::from_raw_parts(bytes, len).to_vec();
                    send(Ok(Shot {
                        png,
                        width: w.max(0) as u64,
                        height: h.max(0) as u64,
                    }));
                });
            let _: () =
                msg_send![wk, takeSnapshotWithConfiguration: config, completionHandler: &*done];
            let _: () = msg_send![config, release];
        }
    })
    .map_err(|e| e.to_string())?;
    match tokio::time::timeout(Duration::from_secs(10), rx).await {
        Ok(Ok(shot)) => shot,
        _ => Err("the tab did not give a picture in time".into()),
    }
}

#[cfg(target_os = "linux")]
pub(crate) async fn snapshot(wv: &tauri::Webview, css_width: f64) -> Result<Shot, String> {
    use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt};

    let (tx, rx) = tokio::sync::oneshot::channel::<Result<Shot, String>>();
    wv.with_webview(move |pw| {
        pw.inner().snapshot(
            SnapshotRegion::Visible,
            SnapshotOptions::NONE,
            None::<&webkit2gtk::gio::Cancellable>,
            move |result| {
                let _ = tx.send(
                    result
                        .map_err(|e| e.message().to_string())
                        .and_then(|surface| to_png(&surface, css_width)),
                );
            },
        );
    })
    .map_err(|e| e.to_string())?;
    match tokio::time::timeout(Duration::from_secs(10), rx).await {
        Ok(Ok(shot)) => shot,
        _ => Err("the tab did not give a picture in time".into()),
    }
}

/// The snapshot as a PNG `css_width` pixels wide (a HiDPI screen gives
/// more pixels than CSS ones).
#[cfg(target_os = "linux")]
fn to_png(surface: &cairo::Surface, css_width: f64) -> Result<Shot, String> {
    let image = cairo::ImageSurface::try_from(surface.clone())
        .map_err(|_| "the picture is not an image")?;
    let (w, h) = (image.width().max(1) as f64, image.height().max(1) as f64);
    let scale = if css_width >= 1.0 { css_width / w } else { 1.0 };
    let (out_w, out_h) = ((w * scale).round() as i32, (h * scale).round() as i32);
    let out = cairo::ImageSurface::create(cairo::Format::ARgb32, out_w.max(1), out_h.max(1))
        .map_err(|e| e.to_string())?;
    {
        let cr = cairo::Context::new(&out).map_err(|e| e.to_string())?;
        cr.scale(scale, scale);
        cr.set_source_surface(&image, 0.0, 0.0)
            .map_err(|e| e.to_string())?;
        cr.paint().map_err(|e| e.to_string())?;
    }
    let mut png = Vec::new();
    out.write_to_png(&mut png).map_err(|e| e.to_string())?;
    Ok(Shot {
        png,
        width: out_w.max(1) as u64,
        height: out_h.max(1) as u64,
    })
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) async fn call(
    _wv: &tauri::Webview,
    _body: String,
    _world: World,
    _timeout: Duration,
) -> Result<Option<String>, String> {
    Err("reading pages needs WebKit (macOS or Linux)".into())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) async fn snapshot(_wv: &tauri::Webview, _css_width: f64) -> Result<Shot, String> {
    Err("screenshots need WebKit (macOS or Linux)".into())
}

/// Readies a new browser tab for `call` in the client world. WebKitGTK
/// drops a named world nobody holds after each call — and the page tools'
/// refs with it — so an empty user script in it keeps it for the tab's life.
#[cfg(target_os = "linux")]
pub(crate) fn prepare(wv: &tauri::Webview) {
    use webkit2gtk::{
        UserContentInjectedFrames, UserContentManagerExt, UserScript, UserScriptInjectionTime,
        WebViewExt,
    };
    let _ = wv.with_webview(|pw| {
        if let Some(manager) = pw.inner().user_content_manager() {
            manager.add_script(&UserScript::for_world(
                "void 0;",
                UserContentInjectedFrames::TopFrame,
                UserScriptInjectionTime::Start,
                CLIENT_WORLD,
                &[],
                &[],
            ));
        }
    });
}

/// WKWebView's client world lives as long as the app: nothing to ready.
#[cfg(not(target_os = "linux"))]
pub(crate) fn prepare(_wv: &tauri::Webview) {}
