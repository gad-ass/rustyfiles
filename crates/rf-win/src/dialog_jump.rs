//! Shortcut that takes Windows' own Open / Save window to a folder ([`set`], [`go`]).
//!
//! WHY: rustyfiles' own Open / Save window has Ctrl+G, but some programs keep Windows' (`rf_dialog::proto::BUILT_IN_WINDOWS_APPS`, the
//! ones the user listed, and those that never ask for ours). The folder open in rustyfiles is a key away there too.
//!
//! The window goes there by its ADDRESS BAR, as if the folder had been typed into it. WHY not by the file name box, the way the older
//! programs of this kind go (a folder in that box and Open / Save pressed): the window reads the box when the button's message arrives,
//! and a letter the user typed in between made `C:\Work\` into `C:\Work\p`, a file's name. Tried with somebody typing meanwhile, 3 Save
//! windows of 12 saved such a file and closed. The address bar can only change the folder: no button is pressed. Left to itself it takes
//! the keyboard along, so that what the user types on lands in it; [`go`] prevents that. The oldest kind of window has no address bar and
//! is left alone.
//!
//! The keys are registered only while such a window is in front, so no other program ever loses them.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentThreadId};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetAsyncKeyState, HOT_KEY_MODIFIERS, IsWindowEnabled, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_WIN, RegisterHotKey, UnregisterHotKey, VK_CONTROL, VK_LWIN, VK_MENU,
    VK_RETURN, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EVENT_SYSTEM_FOREGROUND, EnumChildWindows, GetClassNameW, GetDlgCtrlID, GetForegroundWindow, GetMessageW, GetParent,
    IsWindow, IsWindowVisible, KillTimer, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, SendNotifyMessageW, SetTimer,
    TranslateMessage, WINEVENT_OUTOFCONTEXT, WM_GETTEXT, WM_HOTKEY, WM_KEYDOWN, WM_NULL, WM_QUIT, WM_SETTEXT, WM_TIMER,
};
use windows::core::{BOOL, PCWSTR};

const ID: i32 = 0x5254; // "RT"

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// What tells a file window's parts apart: the class, the control id, the parent's class, and whether it is seen.
struct Child {
    hwnd: isize,
    class: String,
    id: i32,
    parent: String,
    visible: bool,
}

/// The text box of the address bar among the children of a dialog, and whether it is open for typing (else the bar shows its folders and
/// the box is there unseen). `None`: no Open / Save window, or one without an address bar (the oldest kind). The list of files tells it
/// from other dialogs; 41477 is the box's id in Explorer too, whatever Windows' language. Pure.
fn address_box(children: &[Child]) -> Option<(isize, bool)> {
    if !children.iter().any(|c| c.class == "SHELLDLL_DefView" && c.visible) {
        return None;
    }
    children.iter().find(|c| c.class == "Edit" && c.id == 41477 && c.parent == "ComboBox").map(|c| (c.hwnd, c.visible))
}

/// What tells that the window went to another folder: its list of files (every folder gets a new one) and what the address bar says.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    list: Option<isize>,
    bar: String,
}

impl Place {
    fn of(dialog: HWND) -> Place {
        let children = children(dialog);
        let list = children.iter().find(|c| c.class == "SHELLDLL_DefView" && c.visible).map(|c| c.hwnd);
        let bar = children.iter().find(|c| c.class == "ToolbarWindow32" && c.parent == "Breadcrumb Parent").and_then(|c| text(HWND(c.hwnd as *mut _)));
        Place { list, bar: bar.unwrap_or_default() }
    }

    /// Whether the address bar says `folder` ("Address: C:\Work", the first word in Windows' language). `None`: it says a name, not a
    /// path ("Documents"). Pure.
    fn is(&self, folder: &str) -> Option<bool> {
        let (bar, folder) = (self.bar.to_lowercase(), folder.to_lowercase());
        (bar.contains(":\\") || bar.contains("\\\\")).then(|| bar.trim_end_matches('\\').ends_with(folder.trim_end_matches('\\')))
    }

    /// Whether the window that was at `before` has come to `folder`. Pure.
    fn came_to(&self, folder: &str, before: &Place) -> bool {
        self.is(folder).unwrap_or(self.list.is_some() && self.list != before.list && self.bar != before.bar)
    }
}

/// The text of another program's control; `None` when the program does not answer.
fn text(h: HWND) -> Option<String> {
    let mut buf = vec![0u16; 2048];
    let mut n = 0usize;
    let ok = unsafe { SendMessageTimeoutW(h, WM_GETTEXT, WPARAM(buf.len()), LPARAM(buf.as_mut_ptr() as isize), SMTO_ABORTIFHUNG, 200, Some(&mut n)) }.0 != 0;
    ok.then(|| String::from_utf16_lossy(&buf[..n.min(buf.len())]))
}

fn children(dialog: HWND) -> Vec<Child> {
    unsafe extern "system" fn add(h: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: the vector below, for the length of the call
        let out = unsafe { &mut *(lp.0 as *mut Vec<Child>) };
        let parent = unsafe { GetParent(h) }.map(class_of).unwrap_or_default();
        out.push(Child { hwnd: h.0 as isize, class: class_of(h), id: unsafe { GetDlgCtrlID(h) }, parent, visible: unsafe { IsWindowVisible(h) }.as_bool() });
        BOOL(1)
    }
    let mut out: Vec<Child> = Vec::new();
    unsafe {
        let _ = EnumChildWindows(Some(dialog), Some(add), LPARAM(&mut out as *mut _ as isize));
    }
    out
}

fn is_dialog(h: HWND) -> bool {
    !h.is_invalid() && class_of(h) == "#32770"
}

/// Whether `h` is one of Windows' Open / Save windows, of a program that takes messages from this one (one that runs as administrator
/// does not, and would lose its keys for nothing).
fn is_file_dialog(h: HWND) -> bool {
    is_dialog(h) && address_box(&children(h)).is_some() && !crate::cliphist::paste::target_is_higher_integrity(h.0 as isize)
}

// ---------------------------------------------------------------- the keys

/// Whether `keys` can be held in a window where a name is typed: with Shift alone or with Alt (AltGr is Ctrl+Alt) they would be a letter
/// that cannot be typed there any more.
pub fn takes(keys: &str) -> bool {
    crate::hotkey::parse(keys).is_some_and(|(mods, _)| mods.0 & MOD_WIN.0 != 0 || (mods.0 & MOD_CONTROL.0 != 0 && mods.0 & MOD_ALT.0 == 0))
}

type Handler = Box<dyn Fn(isize) + Send>;
static ON_JUMP: Mutex<Option<Handler>> = Mutex::new(None);
/// The dialog-like window that came to the front last (0: another kind of window), looked at again by the timer.
static FRONT: AtomicIsize = AtomicIsize::new(0);

/// Called with the Open / Save window the keys were pressed in, on the watch's thread.
pub fn set_handler(f: impl Fn(isize) + Send + 'static) {
    *ON_JUMP.lock().unwrap_or_else(|p| p.into_inner()) = Some(Box::new(f));
}

fn jump(dialog: isize) {
    if let Some(f) = ON_JUMP.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        f(dialog);
    }
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, h: HWND, _: i32, _: i32, _: u32, _: u32) {
    came_to_front(h);
}

fn came_to_front(h: HWND) {
    let dialog = is_dialog(h);
    FRONT.store(if dialog { h.0 as isize } else { 0 }, Ordering::Release);
    // (its parts are made after it comes to the front: the timer looks for them)
    unsafe {
        let _ = PostThreadMessageW(GetCurrentThreadId(), WM_LOOK, WPARAM(0), LPARAM(0));
    }
}

/// To the watch's own thread: another window came to the front.
const WM_LOOK: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;
/// How often a new dialog is looked at until it has its address bar, and after that many times more seldom: its list may come late, or
/// only when the user opens "Browse Folders" in a Save window.
const LOOK_MS: u32 = 100;
const LOOKS: u32 = 30;
const LATER_MS: u32 = 1000;

struct Watch {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl Watch {
    fn start(mods: HOT_KEY_MODIFIERS, vk: u32) -> Option<Watch> {
        let (tx, rx) = std::sync::mpsc::channel::<u32>();
        let thread = std::thread::Builder::new()
            .name("rf-dialog-jump".into())
            .spawn(move || {
                let mut msg = MSG::default();
                unsafe {
                    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                }
                let hook = unsafe { SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT) };
                if hook.is_invalid() || tx.send(unsafe { GetCurrentThreadId() }).is_err() {
                    return;
                }
                came_to_front(unsafe { GetForegroundWindow() });
                run(mods, vk);
                unsafe {
                    let _ = UnhookWinEvent(hook);
                }
            })
            .ok()?;
        let thread_id = rx.recv_timeout(Duration::from_secs(2)).ok()?;
        Some(Watch { thread_id, thread: Some(thread) })
    }
}

fn run(mods: HOT_KEY_MODIFIERS, vk: u32) {
    let (mut held, mut timer, mut looks, mut told) = (false, 0usize, 0u32, false);
    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        let front = FRONT.load(Ordering::Acquire);
        match msg.message {
            WM_LOOK => unsafe {
                if held {
                    let _ = UnregisterHotKey(None, ID);
                    held = false;
                }
                looks = 0;
                if timer != 0 {
                    let _ = KillTimer(None, timer);
                    timer = 0;
                }
                if front != 0 {
                    timer = SetTimer(None, 0, LOOK_MS, None);
                }
            },
            WM_TIMER if msg.wParam.0 == timer => unsafe {
                looks += 1;
                // (in front for Windows too: it tells the watch about a new window also when it kept it behind the one the user is in, and
                // the keys would be taken from that one. It tells nothing when the user then goes to the new window: looked at until then)
                let found = front != 0 && !held && is_in_front(front) && is_file_dialog(HWND(front as *mut _));
                if found {
                    // (another program may hold the keys: then they stay its own)
                    held = RegisterHotKey(None, ID, mods | MOD_NOREPEAT, vk).is_ok();
                    if !held && !told {
                        told = true;
                        log::warn!("Windows' Open / Save windows: another program holds the keys");
                    }
                }
                if found || front == 0 || looks == LOOKS {
                    let _ = KillTimer(None, timer);
                    timer = if found || front == 0 { 0 } else { SetTimer(None, 0, LATER_MS, None) };
                }
            },
            WM_HOTKEY if front != 0 => {
                // (0: windows are changing places. Another window, and nobody told the watch: one of a program that runs as administrator may
                // not be told. The keys are its own from here on)
                let now = unsafe { GetForegroundWindow() };
                if now.is_invalid() || now.0 as isize == front { jump(front) } else { came_to_front(now) }
            }
            _ => unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            },
        }
    }
    unsafe {
        if held {
            let _ = UnregisterHotKey(None, ID);
        }
        if timer != 0 {
            let _ = KillTimer(None, timer);
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// `keys` (as [`crate::hotkey::parse`] reads them) work in Windows' Open / Save windows from now on; `None` ends that. False: the keys
/// are no shortcut, or Windows refused.
pub fn set(keys: Option<&str>) -> bool {
    static WATCH: Mutex<Option<Watch>> = Mutex::new(None);
    let mut w = WATCH.lock().unwrap_or_else(|p| p.into_inner());
    *w = None;
    let Some(keys) = keys else { return true };
    *w = crate::hotkey::parse(keys).and_then(|(mods, vk)| Watch::start(mods, vk));
    w.is_some()
}

// ---------------------------------------------------------------- the way to the folder

/// Whether the user is still at `dialog`. Asked just before [`go`]: finding the folder on a drive that slept took a while. Both have to say
/// so, the watch and Windows: the watch is told about windows that Windows then keeps behind, and not about every one that comes (one of a
/// program that runs as administrator). GetForegroundWindow says "none" for a moment while windows change places: that does not count.
pub fn is_in_front(dialog: isize) -> bool {
    let now = unsafe { GetForegroundWindow() };
    FRONT.load(Ordering::Acquire) == dialog && (now.is_invalid() || now.0 as isize == dialog)
}

/// What became of [`go`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Went {
    /// The window is in the folder. (The numbers are the helper's exit codes: 0 and 1 are what any program ends with.)
    There = 10,
    /// It was given the folder, and did not show it in [`ARRIVE`].
    Asked,
    /// It has no address bar, or is gone.
    NoAddressBar,
    /// Somebody is typing in the address bar.
    Typing,
    /// A question of the window's own is open over it ("Replace the file?"), another window is in front, or it is on its way already.
    Busy,
    /// The program does not answer. Nothing was asked of it that it could do later.
    Silent,
    /// The keys were not let go: Enter would have been Ctrl+Enter.
    KeysDown,
    /// A folder the address bar would not take as it is ([`fits`]).
    Unfit,
}

impl Went {
    const ALL: [Went; 8] = [Went::There, Went::Asked, Went::NoAddressBar, Went::Typing, Went::Busy, Went::Silent, Went::KeysDown, Went::Unfit];
}

/// How long the keys may stay down after the press.
const LET_GO: Duration = Duration::from_secs(1);
/// How long the window may take to show the folder, from when it answers again.
const ARRIVE: Duration = Duration::from_secs(2);

/// Whether the address bar takes `folder` as it is: it puts a variable's value in place of `%TEMP%`, also where that is a folder's name,
/// and Windows' own windows stop at 260 characters. Pure.
fn fits(folder: &Path) -> bool {
    folder.as_os_str().encode_wide().count() < 260 && !folder.as_os_str().encode_wide().any(|c| c == u16::from(b'%'))
}

/// `--dialog-jump <window> <folder>`: the way to the folder, in a process of its own ([`go`]).
pub const ARG: &str = "--dialog-jump";

/// Takes the Open / Save window `dialog` to `folder` (which the caller knows to exist: the window tells about one that is gone with a
/// message). Waits for the process that does it: not for the interface's thread.
///
/// WHY a process of its own: a box of the other program is switched off meanwhile, for some milliseconds, or for as long as a drive that
/// slept needs. If rustyfiles were closed or ended in that moment, the box would stay off as long as the window is open. A process that
/// does nothing else is not closed with it. Should that process be ended itself, the box is switched on again here.
pub fn go(dialog: isize, folder: &Path) -> anyhow::Result<Went> {
    use std::os::windows::process::CommandExt;
    let exe = std::env::current_exe()?;
    // (only the file manager's exe answers the argument: another one would show a window)
    if !exe.file_name().is_some_and(|n| n.eq_ignore_ascii_case("rustyfiles.exe")) {
        anyhow::bail!("not the file manager's process");
    }
    if !fits(folder) {
        return Ok(Went::Unfit);
    }
    let window = HWND(dialog as *mut _);
    let before = Place::of(window);
    // (one that is off already was switched off by somebody else)
    let address = address_box(&children(window)).map(|(a, _)| HWND(a as *mut _)).filter(|a| unsafe { IsWindowEnabled(*a) }.as_bool());
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let none = std::process::Stdio::null;
    let status = std::process::Command::new(exe).arg(ARG).arg(dialog.to_string()).arg(folder).creation_flags(CREATE_NO_WINDOW).stdin(none()).stdout(none()).stderr(none()).status()?;
    if let Some(went) = Went::ALL.into_iter().find(|w| status.code() == Some(*w as i32)) {
        return Ok(went);
    }
    if let Some(address) = address.filter(|a| !unsafe { IsWindowEnabled(*a) }.as_bool()) {
        // (not before the window has read Enter: it would give the box the keyboard)
        arrive(window, address, folder, &before);
        let _ = unsafe { EnableWindow(address, true) };
    }
    anyhow::bail!("the helper ended with {status}")
}

/// The helper process ([`ARG`]) with what follows the argument; what it returns is the process' exit code ([`Went`]).
pub fn helper_main(args: &[std::ffi::OsString]) -> i32 {
    let [dialog, folder] = args else { return 1 };
    let Some(dialog) = dialog.to_str().and_then(|d| d.parse::<isize>().ok()) else { return 1 };
    // one at a time for a window: the keys pressed again while it is on its way
    let name: Vec<u16> = format!("Local\\rustyfiles-dialog-jump-{dialog}").encode_utf16().chain([0]).collect();
    // (kept until the process ends)
    let mine = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) };
    if mine.is_err() || unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return Went::Busy as i32;
    }
    go_here(dialog, Path::new(folder)) as i32
}

/// Waits up to `limit` for `done`.
fn wait_for(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let since = Instant::now();
    while !done() {
        if since.elapsed() >= limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

fn modifiers_down() -> bool {
    [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN].into_iter().any(|k| unsafe { GetAsyncKeyState(i32::from(k.0)) } as u16 & 0x8000 != 0)
}

/// Waits for the window, given `folder`, to be there. As long as it does not answer it has not read Enter: that is waited for to the end
/// (a slow drive keeps it busy for long; closed meanwhile it has no box any more), and then [`ARRIVE`]. An answer alone does not mean that
/// it is there: it answers while it waits for a server.
fn arrive(dialog: HWND, address: HWND, folder: &Path, before: &Place) -> bool {
    let folder = folder.display().to_string();
    let mut answered: Option<Instant> = None;
    while unsafe { IsWindow(Some(address)) }.as_bool() {
        if unsafe { SendMessageTimeoutW(address, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 1000, None) }.0 != 0 {
            if Place::of(dialog).came_to(&folder, before) {
                return true;
            }
            if answered.get_or_insert_with(Instant::now).elapsed() >= ARRIVE {
                return false;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

/// [`go`] in this process.
pub fn go_here(dialog: isize, folder: &Path) -> Went {
    if !fits(folder) {
        return Went::Unfit;
    }
    let dialog = HWND(dialog as *mut _);
    let Some((address, open)) = address_box(&children(dialog)) else { return Went::NoAddressBar };
    if open {
        return Went::Typing;
    }
    if !unsafe { IsWindowEnabled(dialog) }.as_bool() {
        return Went::Busy;
    }
    let before = Place::of(dialog);
    if before.is(&folder.display().to_string()) == Some(true) {
        return Went::There;
    }
    // (Ctrl of Ctrl+G is still down when a quick program has come this far, and the box would read Ctrl+Enter)
    if !wait_for(LET_GO, || !modifiers_down()) {
        return Went::KeysDown;
    }
    // (0: windows are changing places)
    let front = unsafe { GetForegroundWindow() };
    if !front.is_invalid() && front != dialog {
        return Went::Busy;
    }
    let address = HWND(address as *mut _);
    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let send = |msg: u32, w: usize, l: isize| {
        let mut answer = 0usize;
        (unsafe { SendMessageTimeoutW(address, msg, WPARAM(w), LPARAM(l), SMTO_ABORTIFHUNG, 1000, Some(&mut answer)) }.0 != 0).then_some(answer)
    };
    // (Enter only when the folder stands there: a box that did not take it would send the window to what it held before)
    let stands = || {
        let mut now = vec![0u16; wide.len() + 1];
        send(WM_GETTEXT, now.len(), now.as_mut_ptr() as isize).map(|n| n == wide.len() - 1 && now[..n] == wide[..n])
    };
    if send(WM_SETTEXT, 0, wide.as_ptr() as isize).is_none() || stands() != Some(true) {
        return Went::Silent;
    }
    let typing = || unsafe { IsWindowVisible(address) }.as_bool();
    if typing() {
        return Went::Typing;
    }
    // A box that is off cannot be given the keyboard, and Enter works in it all the same. The file name box keeps it, with its caret
    // where it was: nothing is put back there. (Putting the caret back lost a letter typed in that moment, twice in 100 windows.)
    let Some(off) = SwitchedOff::new(address) else { return Went::Busy };
    // (a window that answers slowly gave the user the time to open the bar and type in it; from here on they cannot)
    match stands() {
        Some(true) if !typing() => {}
        Some(_) => return Went::Typing,
        None => return Went::Silent,
    }
    // SENT, not posted: from the queue the window's own loop would take it first, as Enter pressed in the window, and that is its Open /
    // Save button.
    unsafe {
        let _ = SendNotifyMessageW(address, WM_KEYDOWN, WPARAM(VK_RETURN.0 as usize), LPARAM(0x001C_0001));
    }
    // (on again only when it is there: before that the window gives the box the keyboard, and what the user types on lands in it)
    let there = arrive(dialog, address, folder, &before);
    drop(off);
    if there { Went::There } else { Went::Asked }
}

/// A box of another program that is switched off for a moment, and on again whichever way that moment ends.
struct SwitchedOff(HWND);

impl SwitchedOff {
    /// None when it is off already: whoever did that switches it on again, not this.
    fn new(edit: HWND) -> Option<SwitchedOff> {
        if !unsafe { IsWindowEnabled(edit) }.as_bool() {
            return None;
        }
        let _ = unsafe { EnableWindow(edit, false) };
        Some(SwitchedOff(edit))
    }
}

impl Drop for SwitchedOff {
    fn drop(&mut self) {
        let _ = unsafe { EnableWindow(self.0, true) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn child(hwnd: isize, class: &str, id: i32, parent: &str) -> Child {
        Child { hwnd, class: class.into(), id, parent: parent.into(), visible: true }
    }

    #[test]
    fn the_address_bar_is_found_in_open_and_save_windows_only() {
        let list = || child(1, "SHELLDLL_DefView", 1121, "DUIViewWndClassName");
        let address = |visible| Child { visible, ..child(2, "Edit", 41477, "ComboBox") };
        let name = || child(3, "Edit", 1148, "ComboBox");
        assert_eq!(address_box(&[list(), address(false), name()]), Some((2, false)));
        assert_eq!(address_box(&[name(), address(true), list()]), Some((2, true)), "open for typing");
        assert_eq!(address_box(&[list(), name()]), None, "the oldest kind of window");
        assert_eq!(address_box(&[address(false), name()]), None, "a dialog without files");
        assert_eq!(address_box(&[address(false), name(), Child { visible: false, ..list() }]), None, "a Save window folded up");
        assert_eq!(address_box(&[]), None);
    }

    #[test]
    fn the_window_is_there_when_its_bar_says_so() {
        let at = |list, bar: &str| Place { list: Some(list), bar: bar.into() };
        let before = at(1, r"Address: C:\Work");
        assert!(at(2, r"Address: D:\Offer").came_to(r"d:\offer\", &before));
        assert!(!at(1, r"Address: C:\Work").came_to(r"D:\Offer", &before), "still waiting for the drive");
        assert!(!at(2, r"Address: C:\Work\2026").came_to(r"D:\Offer", &before), "the window's own way, not this one");
        assert!(at(2, r"Address: \\server\share").came_to(r"\\server\share", &before));
        assert!(at(2, "Address: Documents").came_to(r"C:\Users\me\Documents", &before), "a name, and another list");
        assert!(!at(1, "Address: Documents").came_to(r"C:\Users\me\Documents", &before), "a name, and the same list");
        assert_eq!(at(1, r"Address: C:\Work").is(r"C:\Work"), Some(true));
        assert_eq!(at(1, "Address: Documents").is(r"C:\Users\me\Documents"), None);
    }

    #[test]
    fn folders_the_address_bar_would_change_are_left_out() {
        assert!(fits(Path::new(r"C:\Work\2026 (new) & more")));
        assert!(!fits(Path::new(r"C:\data\%TEMP%")));
        assert!(fits(Path::new(&format!(r"C:\{}", "a".repeat(256)))));
        assert!(!fits(Path::new(&format!(r"C:\{}", "a".repeat(257)))));
    }

    #[test]
    fn keys_that_type_a_letter_are_not_held() {
        assert!(takes("ctrl-g") && takes("ctrl-shift-j") && takes("win-g"));
        assert!(!takes("shift-g") && !takes("alt-g") && !takes("ctrl-alt-s") && !takes("g"));
    }

    #[test]
    fn enter_waits_for_the_keys_to_be_let_go_and_not_for_ever() {
        let mut looks = 0;
        assert!(wait_for(Duration::from_secs(5), || {
            looks += 1;
            looks == 3
        }));
        assert!(!wait_for(Duration::from_millis(30), || false));
    }

    #[test]
    fn the_helper_refuses_what_it_does_not_know() {
        assert_eq!(helper_main(&[]), 1);
        assert_eq!(helper_main(&["x".into(), r"C:\".into()]), 1);
        assert!(Went::ALL.iter().all(|w| *w as i32 >= 10));
    }

    #[test]
    fn a_window_that_is_gone_is_asked_nothing() {
        assert_eq!(go_here(0, Path::new(r"C:\")), Went::NoAddressBar);
    }
}
