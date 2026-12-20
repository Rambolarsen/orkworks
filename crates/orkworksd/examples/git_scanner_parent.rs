//! Qualification driver. Never included in the packaged sidecar.
#[cfg(all(not(test), target_os = "macos", feature = "pinned-git-scanner"))]
#[allow(dead_code)]
#[path = "../src/git.rs"]
mod git;

fn main() {
    #[cfg(all(not(test), target_os = "macos", feature = "pinned-git-scanner"))]
    {
        let path = std::env::args_os().nth(1).expect("synthetic repository");
        let context = git::detect(std::path::Path::new(&path));
        git::shutdown_scanner();
        println!("{}", serde_json::to_string(&context).unwrap());
    }
}
