//! Windows' own Open / Save windows go to the folder that is open in rustyfiles (`Settings::dialog_windows_jump`, off by default): by
//! themselves as they open (`Settings::dialog_windows_jump_at_start`), and with the quick jump's keys (Ctrl+G) at any time. How the
//! window is asked to: `rf_win::dialog_jump`.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use gpui::App;

use crate::settings::Settings;

/// The keys held now (None: none).
static HELD: Mutex<Option<String>> = Mutex::new(None);

/// The keys of the quick jump in rustyfiles' own windows, the user's own ones included. A command without keys keeps Ctrl+G here: this
/// has a switch of its own. Keys that are a letter with Shift or AltGr are not held where a file's name is typed: Ctrl+G there too.
pub fn keys(s: &Settings) -> String {
    s.keybindings.keys_of("QuickJump").filter(|k| rf_win::dialog_jump::takes(k)).unwrap_or("ctrl-g").to_string()
}

/// Settings applied.
pub fn sync(s: &Settings) {
    // (one process holds the keys, the one that has HyperSearch's)
    if !crate::quick_search::hotkey_owner() {
        return;
    }
    let want = s.dialog_windows_jump.then(|| keys(s));
    let mut held = HELD.lock().unwrap();
    if *held == want {
        return;
    }
    if !rf_win::dialog_jump::set(want.as_deref()) {
        log::warn!("the keys for Windows' Open / Save windows could not be set");
    }
    *held = want;
}

/// Routes a press to the app (call once at startup).
pub fn init(cx: &mut App) {
    if !crate::quick_search::hotkey_owner() {
        return;
    }
    let (tx, mut rx) = futures::channel::mpsc::unbounded::<(isize, Option<rf_win::dialog_jump::Opened>)>();
    rf_win::dialog_jump::set_handler(move |dialog, opened| {
        let _ = tx.unbounded_send((dialog, opened));
    });
    cx.spawn(async move |cx| {
        use futures::StreamExt;
        while let Some((dialog, opened)) = rx.next().await {
            if opened.is_some() && !cx.update(|cx| cx.global::<Settings>().dialog_windows_jump_at_start) {
                continue;
            }
            let Some(folder) = cx.update(open_folder) else {
                log::info!("Windows' Open / Save window: no folder is open");
                continue;
            };
            // (a thread of its own, not one of the few the interface shares: a window that hangs is waited for)
            let took = std::thread::Builder::new().name("rf-dialog-go".into()).spawn(move || {
                // (a drive that sleeps gets the time to wake; a server that is gone is given up on. By itself the window goes at once or
                // not at all: a moment later the user may be in it, in a folder of their own choice)
                if !opens(&folder, opened.map_or(Duration::from_secs(5), |o| o.left())) {
                    log::info!("Windows' Open / Save window: the open folder does not answer");
                    return;
                }
                if opened.is_none() && !rf_win::dialog_jump::is_in_front(dialog) {
                    log::info!("Windows' Open / Save window: another window came to the front meanwhile");
                    return;
                }
                match rf_win::dialog_jump::go(dialog, &folder, opened) {
                    Ok(went) => log::info!("Windows' Open / Save window: to the open folder: {went:?}"),
                    Err(e) => log::warn!("Windows' Open / Save window could not be taken to the open folder: {e:#}"),
                }
            });
            if let Err(e) = took {
                log::warn!("Windows' Open / Save window: {e}");
            }
        }
    })
    .detach();
}

/// The folder of the rustyfiles window used last, and only that one: going to another without a word, the file would be saved where
/// nobody looks for it.
fn open_folder(cx: &mut App) -> Option<PathBuf> {
    crate::workspace::active_folder(cx).filter(|p| !rf_win::ftp::is_remote(p))
}

/// Whether the files of `folder` can be listed, known within `limit` (a server that is gone takes far longer). WHY not only whether it is
/// there: the window answers a folder that may not be read with a message.
fn opens(folder: &std::path::Path, limit: Duration) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    let folder = folder.to_path_buf();
    std::thread::spawn(move || {
        let _ = tx.send(std::fs::read_dir(folder).is_ok());
    });
    rx.recv_timeout(limit) == Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{Settings, keys};

    #[test]
    fn the_keys_are_those_of_the_quick_jump() {
        let mut s = Settings::default();
        assert_eq!(keys(&s), "ctrl-g");
        s.keybindings.record("ctrl-shift-j", "QuickJump");
        assert_eq!(keys(&s), "ctrl-shift-j");
        s.keybindings.record(&crate::keymap_editor::cleared_key("QuickJump"), "QuickJump");
        assert_eq!(keys(&s), "ctrl-g", "its own switch turns it off, not the command's missing keys");
        s.keybindings.record("shift-j", "QuickJump");
        assert_eq!(keys(&s), "ctrl-g", "a capital J stays one in the file name box");
    }
}
