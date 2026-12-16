//! Leaves a note in <data>/crash.log when midmail dies, so we can see why instead of guessing.
//! Rust panics get the message, where it happened and a backtrace; on Windows, hard crashes
//! (access violations and the like) get the exception code and address.

use std::io::Write as _;

fn log_path() -> std::path::PathBuf {
    midmail_core::paths::data_dir().join("crash.log")
}

pub fn write(text: &str) {
    let path = log_path();
    // keep the file small: the newest crash first, older ones trimmed
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let mut s = String::new();
    s.push_str(&format!(
        "==== {} · build {} ====\n{}\n\n",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
        option_env!("MIDMAIL_BUILD").unwrap_or("dev"),
        text.trim_end()
    ));
    s.push_str(&old.chars().take(60_000).collect::<String>());
    if let Ok(mut f) = std::fs::File::create(&path) {
        let _ = f.write_all(s.as_bytes());
    }
}

pub fn install() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".into());
        let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        let bt = std::backtrace::Backtrace::force_capture();
        write(&format!("PANIC on thread '{thread}' at {at}\n{msg}\n\n{bt}"));
        default(info);
    }));
    #[cfg(windows)]
    win::install();
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::System::Diagnostics::Debug::{SetUnhandledExceptionFilter, EXCEPTION_POINTERS};

    unsafe extern "system" fn on_crash(info: *const EXCEPTION_POINTERS) -> i32 {
        let (code, addr) = unsafe {
            if info.is_null() || (*info).ExceptionRecord.is_null() {
                (0u32, 0usize)
            } else {
                let r = &*(*info).ExceptionRecord;
                (r.ExceptionCode as u32, r.ExceptionAddress as usize)
            }
        };
        let base = std::env::current_exe().ok();
        super::write(&format!(
            "HARD CRASH code 0x{code:08X} at 0x{addr:X}\nexe: {:?}\nthread: {:?}",
            base,
            std::thread::current().name()
        ));
        0 // EXCEPTION_CONTINUE_SEARCH: let Windows finish the crash as usual
    }

    pub fn install() {
        unsafe {
            SetUnhandledExceptionFilter(Some(on_crash));
        }
    }
}
