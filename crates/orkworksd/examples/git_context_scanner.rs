//! Qualification only. This executable has no sidecar startup path.
#[cfg(not(test))]
#[allow(dead_code)]
#[path = "../src/git.rs"]
mod git;

#[cfg(not(test))]
fn main() {
    if std::env::args_os().len() != 3 || !git::run_scan_worker() {
        std::process::exit(2);
    }
}
