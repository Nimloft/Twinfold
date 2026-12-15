//! Keeps the window alive when Edge's web view, which draws it, crashes underneath it.
//!
//! Programs that hook into every process to draw overlays (RivaTuner Statistics Server
//! from MSI Afterburner, game and chat overlays) can crash the web view. Without this
//! the window just turns black until Twinfold is restarted. Now a crashed page is
//! reloaded, and if the web view's main process dies, the window is rebuilt.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, WebviewWindowBuilder};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE,
};
use webview2_com::ProcessFailedEventHandler;

const LABEL: &str = "main";

/// Set while a crashed window is being replaced, so closing it doesn't quit Twinfold.
static REBUILDING: AtomicBool = AtomicBool::new(false);

pub fn rebuilding() -> bool {
    REBUILDING.load(Ordering::SeqCst)
}

/// Watch the main window's web view. Call once the window exists, and again for each rebuilt one.
pub fn watch(app: &AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else { return };
    let app = app.clone();
    let _ = window.with_webview(move |platform| unsafe {
        let Ok(core) = platform.controller().CoreWebView2() else { return };
        let handler = ProcessFailedEventHandler::create(Box::new(move |webview, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            args.ProcessFailedKind(&mut kind)?;
            if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
                log(&app, "the web view that draws Twinfold's window closed unexpectedly; rebuilding the window");
                rebuild(app.clone());
            } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
                || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE
                || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED
            {
                log(&app, &format!("Twinfold's window stopped drawing (web view problem {}); reloading it", kind.0));
                if let Some(webview) = webview {
                    let _ = webview.Reload();
                }
            }
            Ok(())
        }));
        let mut token = 0i64;
        let _ = core.add_ProcessFailed(&handler, &mut token);
    });
}

fn log(app: &AppHandle, what: &str) {
    app.state::<crate::AppState>().store.log_line(&format!("Twinfold window: {what}"));
}

/// Replace the dead window with a new one, shown again if the old one was on screen.
fn rebuild(app: AppHandle) {
    if REBUILDING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let visible = app.get_webview_window(LABEL).and_then(|w| w.is_visible().ok()).unwrap_or(false);
        if let Some(w) = app.get_webview_window(LABEL) {
            let _ = w.destroy();
        }
        // The label is free again once the old window is gone.
        let start = Instant::now();
        while app.get_webview_window(LABEL).is_some() && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let Some(config) = app.config().app.windows.iter().find(|w| w.label == LABEL).cloned() else {
            REBUILDING.store(false, Ordering::SeqCst);
            return;
        };
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            match WebviewWindowBuilder::from_config(&handle, &config).and_then(|b| b.build()) {
                Ok(w) => {
                    if visible {
                        let _ = w.show();
                        let _ = w.set_focus();
                    }
                    watch(&handle);
                }
                Err(e) => log(&handle, &format!("couldn't rebuild the window: {e}")),
            }
            REBUILDING.store(false, Ordering::SeqCst);
        });
    });
}
