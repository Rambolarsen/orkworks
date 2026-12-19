//! Private native package evidence. No grant mutation or IPC surface.
use super::codex_updates::Prefix;
use std::io::{self, ErrorKind};

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(super) mod native;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Release {
    version: [u32; 3],
    digest: [u8; 32],
}

#[cfg(test)]
impl Release {
    fn accepts(self, candidate: &Self) -> bool {
        self == *candidate || self.version < candidate.version
    }
}

fn invalid() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "unqualified Codex release")
}

fn version(output: &[u8]) -> io::Result<[u32; 3]> {
    let value = std::str::from_utf8(output)
        .ok()
        .and_then(|s| s.strip_prefix("codex-cli "))
        .and_then(|s| s.strip_suffix('\n'))
        .ok_or_else(invalid)?;
    let mut values = value.split('.');
    let mut release = [0; 3];
    for component in &mut release {
        let token = values.next().ok_or_else(invalid)?;
        *component = token.parse::<u32>().map_err(|_| invalid())?;
        if component.to_string() != token {
            return Err(invalid());
        }
    }
    if values.next().is_some() {
        return Err(invalid());
    }
    Ok(release)
}

fn installation(launcher: &str, target: &str) -> io::Result<(Prefix, [u32; 3])> {
    let (family, base) = match launcher {
        "/opt/homebrew/bin/codex" => (Prefix::Homebrew, "/opt/homebrew/Caskroom/codex/"),
        "/usr/local/bin/codex" => (Prefix::Local, "/usr/local/Caskroom/codex/"),
        _ => return Err(invalid()),
    };
    let label = target
        .strip_prefix(base)
        .and_then(|s| s.strip_suffix("/bin/codex"))
        .ok_or_else(invalid)?;
    Ok((family, version(format!("codex-cli {label}\n").as_bytes())?))
}
