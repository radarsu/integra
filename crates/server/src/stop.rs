//! What asks the server to stop, so that it stops the way it means to: save, finish the
//! recordings, close every connection. Ctrl-C everywhere; on Unix also SIGTERM, which is how
//! supervisors (and `kill`) stop a process; on Windows also Ctrl-Break, the console closing,
//! logging off, shutting down, and a close request to the process's windows. That last one is how
//! `taskkill` without `/F` (and so a tool's "stop", before it forces) asks a program to close: a
//! console program with no window of its own never hears it and is ended by force, so the server
//! keeps a hidden window to hear it with.

use std::future::Future;
use std::io;

/// Listen for every request to stop from now on. The future resolves on the first, with what
/// asked, in words for the log.
pub fn requests() -> io::Result<impl Future<Output = &'static str> + Send + 'static> {
    imp::requests()
}

#[cfg(unix)]
mod imp {
    use std::future::Future;
    use std::io;
    use tokio::signal::unix::{SignalKind, signal};

    pub fn requests() -> io::Result<impl Future<Output = &'static str> + Send + 'static> {
        let mut interrupt = signal(SignalKind::interrupt())?;
        let mut terminate = signal(SignalKind::terminate())?;
        Ok(async move {
            tokio::select! {
                _ = interrupt.recv() => "Ctrl-C",
                _ = terminate.recv() => "SIGTERM",
            }
        })
    }
}

#[cfg(windows)]
mod imp {
    use std::future::Future;
    use std::io;
    use std::sync::{Mutex, mpsc};
    use std::{ptr, thread};
    use tokio::signal::windows;
    use tokio::sync::watch;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, RegisterClassW, TranslateMessage,
        WM_CLOSE, WM_ENDSESSION, WM_QUERYENDSESSION, WNDCLASSW,
    };
    use windows_sys::w;

    pub fn requests() -> io::Result<impl Future<Output = &'static str> + Send + 'static> {
        let mut c = windows::ctrl_c()?;
        let mut brk = windows::ctrl_break()?;
        let mut close = windows::ctrl_close()?;
        let mut logoff = windows::ctrl_logoff()?;
        let mut shutdown = windows::ctrl_shutdown()?;
        let mut window = window()?;
        Ok(async move {
            tokio::select! {
                _ = c.recv() => "Ctrl-C",
                _ = brk.recv() => "Ctrl-Break",
                _ = close.recv() => "the console closing",
                _ = logoff.recv() => "logging off",
                _ = shutdown.recv() => "Windows shutting down",
                asked = window.wait_for(Option::is_some) => {
                    asked.ok().and_then(|why| *why).expect("the window's sender lives in a static: it only ever asks")
                }
            }
        })
    }

    /// The process's hidden window: created once, on a thread of its own that pumps its messages
    /// for as long as the process lives; each listener subscribes to what it is asked.
    static WINDOW: Mutex<Option<watch::Sender<Option<&'static str>>>> = Mutex::new(None);

    fn window() -> io::Result<watch::Receiver<Option<&'static str>>> {
        let mut window = WINDOW.lock().unwrap();
        if let Some(asked) = &*window {
            return Ok(asked.subscribe());
        }
        let (created_tx, created) = mpsc::channel();
        thread::Builder::new().name("close requests".into()).spawn(move || match create() {
            Ok(()) => {
                _ = created_tx.send(Ok(()));
                pump();
            }
            Err(e) => _ = created_tx.send(Err(e)),
        })?;
        created.recv().map_err(|_| io::Error::other("the close-request window's thread ended"))??;
        let (asked, listening) = watch::channel(None);
        *window = Some(asked);
        Ok(listening)
    }

    fn ask(why: &'static str) {
        if let Some(asked) = &*WINDOW.lock().unwrap() {
            asked.send_replace(Some(why));
        }
    }

    /// A top-level window, never shown: `taskkill` closes a process by its top-level windows.
    fn create() -> io::Result<()> {
        let name = w!("integra-server");
        // SAFETY: plain Win32 calls with a null-terminated class name that lives for the program,
        // and a window procedure that is a `extern "system"` fn of the expected signature.
        unsafe {
            let instance = GetModuleHandleW(ptr::null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: name,
                ..WNDCLASSW::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(io::Error::last_os_error());
            }
            let hwnd =
                CreateWindowExW(0, name, name, 0, 0, 0, 0, 0, ptr::null_mut(), ptr::null_mut(), instance, ptr::null());
            if hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    fn pump() {
        // SAFETY: `MSG` is plain data that `GetMessageW` fills before it is read.
        unsafe {
            let mut message: MSG = std::mem::zeroed();
            while GetMessageW(&mut message, ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    unsafe extern "system" fn procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match message {
            // Asked to close: the server stops by itself, so the window stays until it does.
            WM_CLOSE => {
                ask("a close request");
                0
            }
            WM_QUERYENDSESSION => 1,
            // The session ends once this returns, so it never does: the process ends when the
            // server has saved (a process with windows hears logoff and shutdown here, not as
            // console events).
            WM_ENDSESSION if wparam != 0 => {
                ask("the Windows session ending");
                loop {
                    thread::park();
                }
            }
            // SAFETY: the arguments are the ones Windows passed this window procedure.
            _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    #[tokio::test]
    async fn sigterm_asks_to_stop() {
        let asked = super::requests().unwrap();
        let pid = std::process::id().to_string();
        let sent = std::process::Command::new("kill").args(["-TERM", &pid]).status().unwrap();
        assert!(sent.success());
        let why = tokio::time::timeout(std::time::Duration::from_secs(10), asked).await.unwrap();
        assert_eq!(why, "SIGTERM");
    }
}
