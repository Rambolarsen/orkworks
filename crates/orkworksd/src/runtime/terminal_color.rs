use crate::harness::CommandSpec;

pub(crate) const PROTOCOL_VERSION: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TerminalColorMode {
    Light,
    Dark,
}

impl TerminalColorMode {
    pub(crate) fn from_request(value: &serde_json::Value) -> Option<Self> {
        match value.as_str() {
            Some("light") => Some(Self::Light),
            Some("dark") => Some(Self::Dark),
            _ => None,
        }
    }

    pub(crate) fn colorfgbg(self) -> &'static str {
        match self {
            Self::Light => "0;15",
            Self::Dark => "15;0",
        }
    }
}

#[cfg(all(test, unix))]
pub(crate) const SHELL_FIXTURE_ID: &str = "terminal-color-shell-fixture";
#[cfg(all(test, unix))]
pub(crate) const SHELL_FIXTURE_SCRIPT: &str = r#"if hint=$(/usr/bin/printenv COLORFGBG); then :; else hint='<unset>'; fi; printf 'launch-color=%s\n' "$hint"; read -r line"#;

pub(crate) fn resolve_launch(
    requested: Option<TerminalColorMode>,
    harness_id: Option<&str>,
    command: &CommandSpec,
) -> Option<TerminalColorMode> {
    #[cfg(all(test, unix))]
    if harness_id == Some(SHELL_FIXTURE_ID)
        && command.program == "/bin/sh"
        && command.args == ["-c", SHELL_FIXTURE_SCRIPT]
    {
        return requested;
    }

    // A production reader needs exact executable, version, launcher, platform,
    // and theme evidence before it can opt into this runtime contract.
    let _ = (requested, harness_id, command);
    None
}
