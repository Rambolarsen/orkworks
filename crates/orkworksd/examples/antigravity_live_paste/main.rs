// Owner-operated qualification utility. No automatic/native run in tests or CI.
#[allow(dead_code)]
mod session_types {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum AttentionReason {
        Approval,
        Question,
    }
}
#[cfg(all(windows, target_arch = "x86_64"))]
mod live;
mod plan;
#[allow(dead_code)]
#[path = "../../src/runtime/terminal_status.rs"]
mod terminal_status;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [switch] if switch == "--plan" => {
            println!("{}", serde_json::to_string_pretty(&plan::describe())?);
            Ok(())
        }
        #[cfg(all(windows, target_arch = "x86_64"))]
        [switch, exe, control] if switch == "--run" => live::run(exe.into(), control.into()),
        _ => Err("Usage: --plan (offline) or --run <exact-agy.exe> <new-absolute-control-dir> (Windows x64 owner only)".into()),
    }
}
