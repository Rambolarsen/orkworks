use super::*;

#[test]
fn stable_versions_are_unambiguous_and_ordered_numerically() {
    assert!(version(b"codex-cli 0.177.10\n").unwrap() > version(b"codex-cli 0.177.9\n").unwrap());
    for text in [
        "0.177.3",
        "codex-cli 01.2.3",
        "codex-cli 1.2",
        "codex-cli 1.2.3-alpha",
        "codex-cli +1.2.3",
        "codex-cli 4294967296.2.3",
        "codex-cli 1.2.3\nextra",
        "codex-cli 1.2.3.4",
    ] {
        assert!(version(format!("{text}\n").as_bytes()).is_err(), "{text}");
    }
}

#[test]
fn rollback_and_same_version_rebuild_require_review() {
    let a = Release {
        version: [0, 177, 3],
        digest: [1; 32],
    };
    let b = Release {
        version: [0, 177, 4],
        digest: [2; 32],
    };
    assert!(a.accepts(&a));
    assert!(a.accepts(&b));
    assert!(!b.accepts(&a));
    assert!(!b.accepts(&Release {
        digest: [3; 32],
        ..b
    }));
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[tokio::test]
#[ignore = "requires both reviewed macOS arm64 release directories"]
async fn two_native_releases() {
    native::qualify().await.unwrap();
}

#[test]
fn only_exact_homebrew_links_identify_a_release() {
    use crate::privacy_authority::codex_updates::Prefix;
    for (prefix, family) in [
        ("/opt/homebrew", Prefix::Homebrew),
        ("/usr/local", Prefix::Local),
    ] {
        let launcher = format!("{prefix}/bin/codex");
        let target = format!("{prefix}/Caskroom/codex/0.179.0/bin/codex");
        assert_eq!(
            installation(&launcher, &target).unwrap(),
            (family, [0, 179, 0])
        );
        for invalid in [
            target.replace("/bin/", "/./bin/"),
            target.replace("/bin/", "//bin/"),
            target.replace("0.179.0", "0.179.0-beta"),
            target.replace("0.179.0", "../0.179.0"),
            format!("{target}/"),
            format!("{target}-exec-server"),
        ] {
            assert!(installation(&launcher, &invalid).is_err());
        }
        for invalid in [
            "codex",
            "/tmp/bin/codex",
            "/opt/homebrew/./bin/codex",
            "/usr/local//bin/codex",
        ] {
            assert!(installation(invalid, &target).is_err());
        }
    }
    assert!(installation(
        "/usr/local/bin/codex",
        "/opt/homebrew/Caskroom/codex/0.179.0/bin/codex"
    )
    .is_err());
}
