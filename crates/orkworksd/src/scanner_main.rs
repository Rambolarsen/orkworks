//! Standalone Git scanner. No HTTP, recovery or session entry points.
#[allow(dead_code)]
mod git;

fn main() {
    if std::env::args_os().len() != 3 || !git::run_scan_worker() {
        std::process::exit(2);
    }
}
