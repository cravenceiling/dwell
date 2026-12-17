//! Preserve diagnostics for Finder and login-item launches.

use std::fs::{File, OpenOptions};
use std::io::{self, IsTerminal};
use std::os::fd::AsRawFd;
use std::path::Path;

const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

fn open_log(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    if file.metadata()?.len() > MAX_LOG_BYTES {
        file.set_len(0)?;
    }
    Ok(file)
}

pub fn init() {
    if !io::stderr().is_terminal() {
        let redirect = || -> io::Result<()> {
            let home = std::env::var_os("HOME")
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is unset"))?;
            let folder = std::path::PathBuf::from(home).join("Library/Logs/Dwell");
            std::fs::create_dir_all(&folder)?;
            let file = open_log(&folder.join("dwell.log"))?;
            // dup2 retains the descriptor after File drops and also captures native stderr.
            if unsafe { libc::dup2(file.as_raw_fd(), libc::STDERR_FILENO) } == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        };
        if let Err(error) = redirect() {
            eprintln!("dwell: cannot redirect stderr: {error}");
        }
    }
    let default = std::panic::take_hook();
    // The default hook already names the thread and prints the message; it
    // only adds a backtrace when RUST_BACKTRACE is set.
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        if std::env::var_os("RUST_BACKTRACE").is_none() {
            eprintln!("{}", std::backtrace::Backtrace::force_capture());
        }
    }));
    eprintln!("dwell: starting pid={}", std::process::id());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn log_appends_and_only_truncates_above_cap() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dwell.log");
        writeln!(open_log(&path).unwrap(), "first").unwrap();
        writeln!(open_log(&path).unwrap(), "second").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first\nsecond\n");
        for size in [MAX_LOG_BYTES - 1, MAX_LOG_BYTES, MAX_LOG_BYTES + 1] {
            open_log(&path).unwrap().set_len(size).unwrap();
            let file = open_log(&path).unwrap();
            assert_eq!(
                file.metadata().unwrap().len(),
                if size > MAX_LOG_BYTES { 0 } else { size }
            );
        }
    }
}
