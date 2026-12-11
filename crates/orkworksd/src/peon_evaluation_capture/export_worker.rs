//! One-shot private stdio worker; no capture-read or daemon authority.
const ARG: &str = "--peon-capture-export-v1";

pub(crate) fn run_if_requested() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(ARG)) {
        return false;
    }
    if args.next().is_some() {
        std::process::exit(1);
    }
    #[cfg(target_os = "macos")]
    let success = macos::run();
    #[cfg(not(target_os = "macos"))]
    let success = false;
    std::process::exit(if success { 0 } else { 1 });
}

#[cfg(target_os = "macos")]
mod macos;
