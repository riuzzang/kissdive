//! macOS: finding programs the way the user's terminal does.
//!
//! An app started from Finder gets a bare PATH (/usr/bin:/bin:/usr/sbin:/sbin), which does not
//! hold `claude` (usually in ~/.local/bin or a Homebrew or npm folder) nor the `node` an
//! npm-installed `claude` needs. The folders the user's login shell knows about are added.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Printed in front of the PATH, so anything else the shell's start-up files print is ignored.
const MARKER: &str = "__KISSDIVE_PATH__";
/// A shell whose start-up files hang is given up on after this long.
const SHELL_TIMEOUT: Duration = Duration::from_secs(5);

/// The PATH to give `claude`, or `None` when the one this program has already finds it.
pub fn search_path() -> Option<OsString> {
    static FOUND: OnceLock<Option<OsString>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            let current: Vec<PathBuf> = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
            if current.iter().any(|dir| dir.join("claude").is_file()) {
                return None;
            }
            let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
            let usual = [home.join(".local/bin"), home.join(".claude/local"), "/opt/homebrew/bin".into(), "/usr/local/bin".into()];
            let merged = merge(&[&current, &login_shell_path(), &usual]);
            std::env::join_paths(merged).ok()
        })
        .clone()
}

/// Every folder once, in the order first seen.
fn merge(lists: &[&[PathBuf]]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for dir in lists.iter().flat_map(|list| list.iter()) {
        if !dir.as_os_str().is_empty() && !out.contains(dir) {
            out.push(dir.clone());
        }
    }
    out
}

/// The folders after the marker in what the shell printed.
fn parse(output: &str) -> Vec<PathBuf> {
    output
        .lines()
        .rev()
        .find_map(|line| line.split_once(MARKER).map(|(_, path)| path))
        .map(|path| std::env::split_paths(path).collect())
        .unwrap_or_default()
}

/// The PATH of the user's shell as a terminal window would have it.
fn login_shell_path() -> Vec<PathBuf> {
    let shell = std::env::var_os("SHELL").filter(|s| Path::new(s).is_file()).unwrap_or_else(|| "/bin/zsh".into());
    let script = format!("printf '\\n{MARKER}%s\\n' \"$PATH\"");
    let spawned = Command::new(shell)
        .args(["-l", "-i", "-c", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = spawned else {
        return Vec::new();
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < SHELL_TIMEOUT => std::thread::sleep(Duration::from_millis(30)),
            Ok(None) | Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Vec::new();
            }
        }
    }
    // A PATH is far smaller than the pipe holds, so reading after the shell has ended is safe.
    child.wait_with_output().map(|out| parse(&String::from_utf8_lossy(&out.stdout))).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_is_read_from_after_the_marker_whatever_else_was_printed() {
        let output = format!("Welcome back!\n\n{MARKER}/opt/homebrew/bin:/usr/bin\n");
        assert_eq!(parse(&output), [PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/bin")]);
        assert!(parse("no marker here\n").is_empty());
    }

    #[test]
    fn folders_are_kept_once_in_the_order_first_seen() {
        let a = [PathBuf::from("/usr/bin"), PathBuf::from("/bin")];
        let b = [PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/bin"), PathBuf::new()];
        assert_eq!(
            merge(&[&a, &b]),
            [PathBuf::from("/usr/bin"), PathBuf::from("/bin"), PathBuf::from("/opt/homebrew/bin")]
        );
    }
}
