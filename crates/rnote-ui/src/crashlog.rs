//! Crash logging.
//!
//! On Windows the release build has no console attached, so panic messages are lost and the app just "closes".
//! This installs a panic hook that writes the panic message and a backtrace into a log file in the app cache dir.
//! On the next start the user is notified about the crash and where the log is.

// Imports
use gtk4::glib;
use std::fs;
use std::io::Write;
use std::path::PathBuf;

const CRASH_LOGS_DIR: &str = "crash-logs";
const PENDING_CRASH_LOG: &str = "last-crash.log";

/// The directory where crash logs are stored.
pub(crate) fn crash_logs_dir() -> anyhow::Result<PathBuf> {
    let dir = crate::env::app_cache_dir()?.join(CRASH_LOGS_DIR);
    if !dir.exists() {
        fs::create_dir_all(&dir)?;
    }
    Ok(dir)
}

/// Install the panic hook. The previous hook (printing to stderr) is still called.
pub(crate) fn install_panic_hook() {
    let prev_hook = std::panic::take_hook();

    std::panic::set_hook(Box::new(move |info| {
        if let Err(e) = write_crash_log(info) {
            eprintln!("failed to write crash log, Err: {e:?}");
        }
        prev_hook(info);
    }));
}

/// Install a GLib log writer that records fatal GLib/GTK errors in the crash log.
///
/// Such errors abort the process immediately, without unwinding, so the panic hook does not see them.
/// All messages are still passed on to the default writer.
pub(crate) fn install_glib_fatal_log_writer() {
    glib::log_set_writer_func(|level, fields| {
        if level == glib::LogLevel::Error {
            let field = |key: &str| {
                fields
                    .iter()
                    .find(|f| f.key() == key)
                    .and_then(|f| f.value_bytes())
                    .map(|b| String::from_utf8_lossy(b).into_owned())
                    .unwrap_or_default()
            };
            let message = format!("[{}] {}", field("GLIB_DOMAIN"), field("MESSAGE"));
            if let Err(e) = write_crash_log_message(&message) {
                eprintln!("failed to write crash log, Err: {e:?}");
            }
        }
        glib::log_writer_default(level, fields)
    });
}

fn write_crash_log_message(message: &str) -> anyhow::Result<()> {
    let path = crash_logs_dir()?.join(PENDING_CRASH_LOG);
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(
        file,
        "Rnote {} ({}) aborted at {} with a fatal error:\n{message}\n",
        crate::config::APP_VERSION,
        std::env::consts::OS,
        chrono::Local::now().to_rfc3339()
    )?;
    file.flush()?;
    Ok(())
}

fn write_crash_log(info: &std::panic::PanicHookInfo) -> anyhow::Result<()> {
    let path = crash_logs_dir()?.join(PENDING_CRASH_LOG);
    let backtrace = std::backtrace::Backtrace::force_capture();
    let thread = std::thread::current();

    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(
        file,
        "Rnote {} ({}) crashed at {}",
        crate::config::APP_VERSION,
        std::env::consts::OS,
        chrono::Local::now().to_rfc3339()
    )?;
    writeln!(file, "thread: {}", thread.name().unwrap_or("<unnamed>"))?;
    writeln!(file, "{info}")?;
    writeln!(file, "\nbacktrace:\n{backtrace}\n")?;
    file.flush()?;
    Ok(())
}

/// Checks whether the previous session crashed.
///
/// If so, the pending crash log is moved to a timestamped file whose path is returned.
pub(crate) fn take_previous_crash_log() -> Option<PathBuf> {
    let dir = crash_logs_dir().ok()?;
    let pending = dir.join(PENDING_CRASH_LOG);
    if !pending.exists() {
        return None;
    }
    let archived = dir.join(format!(
        "crash-{}.log",
        chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")
    ));
    match fs::rename(&pending, &archived) {
        Ok(()) => Some(archived),
        Err(_) => Some(pending),
    }
}
