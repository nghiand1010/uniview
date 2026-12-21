//! What happens when something goes wrong. On Windows the program has no console, so without this a failure
//! would close it without a word: everything logged also goes to `uniview.log` next to the settings, and an
//! error the program cannot continue after is shown in a message box.

use crate::i18n::{tf, K};
use std::io::Write;
use std::path::PathBuf;

/// Larger logs stop growing: a long session logs its statistics every few seconds.
const MAX_LOG: u64 = 10 << 20;

struct Tee {
    file: Option<std::fs::File>,
    written: u64,
}

impl Write for Tee {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let _ = std::io::stderr().write_all(b);
        if let Some(f) = &mut self.file {
            if self.written < MAX_LOG {
                self.written += b.len() as u64;
                let _ = f.write_all(b);
            }
        }
        Ok(b.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if let Some(f) = &mut self.file {
            let _ = f.flush();
        }
        Ok(())
    }
}

/// Starts logging to stderr and to the log file, which keeps the previous run as `uniview.1.log`.
pub fn init() {
    let path = log_path();
    let file = path.as_ref().and_then(|p| {
        let _ = std::fs::rename(p, p.with_file_name("uniview.1.log"));
        std::fs::File::create(p).ok()
    });
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn,uniview=info"))
        .target(env_logger::Target::Pipe(Box::new(Tee { file, written: 0 })))
        .init();
    log::info!("Uniview {} on {} {}", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH);

    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("{info}\n{}", std::backtrace::Backtrace::force_capture());
        // A panic elsewhere ends one task, which the program survives; the main thread is the window
        if std::thread::current().name() == Some("main") {
            fail(&info.to_string());
        }
        previous(info);
    }));
}

pub fn log_path() -> Option<PathBuf> {
    crate::config::file("uniview.log")
}

/// Tells the person that Uniview has to stop, and why.
pub fn fail(why: &str) {
    let log = log_path().map(|p| p.display().to_string()).unwrap_or_default();
    let text = tf(K::Failed, &[&why, &log]);
    log::error!("{text}");
    message(&text);
}

#[cfg(windows)]
fn message(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (text, title) = (wide(text), wide("Uniview"));
    // SAFETY: both strings end with a zero and outlive the call
    unsafe {
        MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
    }
}

#[cfg(not(windows))]
fn message(_text: &str) {
    // Already on stderr and in the log
}
