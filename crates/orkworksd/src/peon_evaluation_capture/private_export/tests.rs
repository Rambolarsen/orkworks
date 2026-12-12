use super::*;
use std::{
    fs,
    io::Seek,
    os::unix::fs::{symlink, MetadataExt, PermissionsExt},
    process::Command,
};
use tempfile::TempDir;

const PACKET: &[u8] = br#"{"synthetic":"unrelated evaluation fixture"}"#;

fn destination() -> (TempDir, std::path::PathBuf) {
    let dir = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let target = dir.path().join("capture.json");
    (dir, target)
}

fn entries(dir: &Path) -> Vec<std::path::PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect()
}

#[test]
fn exact_private_file_published_only_after_authorization() {
    let (dir, target) = destination();
    let prepared = PreparedExport::prepare(&target).unwrap();
    assert!(!target.exists());
    let staged = entries(dir.path());
    assert_eq!(staged.len(), 1);
    let stage_file = File::open(&staged[0]).unwrap();
    let stage_metadata = stage_file.metadata().unwrap();
    assert_eq!(stage_metadata.len(), 0);
    // SAFETY: geteuid has no pointer arguments or preconditions.
    assert_eq!(stage_metadata.uid(), unsafe { libc::geteuid() });
    assert_eq!(stage_metadata.mode() & 0o777, 0o600);
    assert_eq!(stage_metadata.nlink(), 1);
    assert!(no_extended_acl(&stage_file).is_ok());
    prepared
        .publish(PACKET, || {
            assert!(!target.exists());
            assert_eq!(stage_file.metadata().unwrap().len(), 0);
            true
        })
        .unwrap();
    assert_eq!(fs::read(&target).unwrap(), PACKET);
    let metadata = fs::metadata(&target).unwrap();
    assert_eq!(metadata.mode() & 0o777, 0o600);
    assert_eq!(metadata.nlink(), 1);
    assert_eq!(metadata.uid(), stage_metadata.uid());
    assert!(no_extended_acl(&File::open(&target).unwrap()).is_ok());
    assert_eq!(entries(dir.path()), vec![target]);
}

#[test]
fn existing_file_or_dangling_symlink_is_never_replaced() {
    let (_dir, target) = destination();
    fs::write(&target, b"already there").unwrap();
    assert!(PreparedExport::prepare(&target).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"already there");
    fs::remove_file(&target).unwrap();
    let missing = target.with_extension("missing");
    symlink(&missing, &target).unwrap();
    assert!(PreparedExport::prepare(&target).is_err());
    assert_eq!(fs::read_link(&target).unwrap(), missing);
}

#[test]
fn collision_during_authorization_stops_before_the_packet_write() {
    let (dir, target) = destination();
    let prepared = PreparedExport::prepare(&target).unwrap();
    let mut stage = prepared.file.try_clone().unwrap();
    assert!(prepared
        .publish(PACKET, || {
            fs::write(&target, b"racing owner file").unwrap();
            true
        })
        .is_err());
    // Cleanup truncates the inode but leaves the shared write offset alone.
    assert_eq!(stage.stream_position().unwrap(), 0);
    assert_eq!(fs::read(&target).unwrap(), b"racing owner file");
    assert_eq!(entries(dir.path()), vec![target]);
}

#[test]
fn exclusive_rename_preserves_a_destination_created_after_validation() {
    let (dir, target) = destination();
    let mut prepared = PreparedExport::prepare(&target).unwrap();
    prepared.file.write_all(PACKET).unwrap();
    prepared.file.sync_all().unwrap();
    prepared.verify(PACKET.len() as u64).unwrap();

    fs::write(&target, b"racing owner file").unwrap();
    assert!(prepared.rename_exclusive().is_err());
    drop(prepared);
    assert_eq!(fs::read(&target).unwrap(), b"racing owner file");
    assert_eq!(entries(dir.path()), vec![target]);
}

#[test]
fn cancellation_drop_and_bounds_leave_no_copy() {
    let (dir, target) = destination();
    drop(PreparedExport::prepare(&target).unwrap());
    assert!(entries(dir.path()).is_empty());
    assert!(PreparedExport::prepare(&target)
        .unwrap()
        .publish(PACKET, || false)
        .is_err());
    assert!(entries(dir.path()).is_empty());
    let oversized = vec![b'x'; super::super::MAX_PACKET_BYTES + 1];
    assert!(PreparedExport::prepare(&target)
        .unwrap()
        .publish(&oversized, || panic!(
            "oversize must fail before authorization"
        ))
        .is_err());
    assert!(entries(dir.path()).is_empty());
}

#[test]
fn public_directory_and_symlink_parent_refused() {
    let (dir, target) = destination();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(PreparedExport::prepare(&target).is_err());
    assert!(entries(dir.path()).is_empty());
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let other = tempfile::tempdir().unwrap();
    let parent_link = other.path().join("link");
    symlink(dir.path(), &parent_link).unwrap();
    assert!(PreparedExport::prepare(&parent_link.join("capture.json")).is_err());
    assert!(entries(dir.path()).is_empty());
}

fn add_read_acl(path: &Path, inherit: bool) {
    let ace = if inherit {
        "everyone allow read,list,search,file_inherit,directory_inherit"
    } else {
        "everyone allow read"
    };
    assert!(Command::new("/bin/chmod")
        .args(["+a", ace])
        .arg(path)
        .status()
        .unwrap()
        .success());
}

#[test]
fn inherited_acl_and_acl_on_staged_file_are_refused() {
    let (dir, target) = destination();
    add_read_acl(dir.path(), true);
    // Prove the real filesystem inherited this ACL, not just that the
    // fixture changed the directory's displayed mode.
    let witness = dir.path().join("inherits");
    fs::write(&witness, b"synthetic, not capture").unwrap();
    assert!(no_extended_acl(&File::open(&witness).unwrap()).is_err());
    fs::remove_file(&witness).unwrap();
    assert!(PreparedExport::prepare(&target).is_err());
    assert!(entries(dir.path()).is_empty());

    let (dir, target) = destination();
    let prepared = PreparedExport::prepare(&target).unwrap();
    let staged = entries(dir.path());
    add_read_acl(&staged[0], false);
    assert!(prepared
        .publish(PACKET, || panic!("ACL must fail before authorization"))
        .is_err());
    assert!(entries(dir.path()).is_empty());
}

#[test]
fn replaced_parent_does_not_publish_in_either_directory() {
    let (dir, target) = destination();
    let prepared = PreparedExport::prepare(&target).unwrap();
    let moved = dir.path().with_extension("moved");
    fs::rename(dir.path(), &moved).unwrap();
    fs::create_dir(dir.path()).unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let result = prepared.publish(PACKET, || {
        panic!("changed destination must fail before authorization")
    });
    let replacement_empty = entries(dir.path()).is_empty();
    let moved_empty = entries(&moved).is_empty();
    fs::remove_dir_all(&moved).unwrap();
    assert!(result.is_err());
    assert!(replacement_empty);
    assert!(moved_empty);
}

#[test]
fn tampered_stage_is_not_a_valid_packet_destination() {
    let (dir, target) = destination();
    let prepared = PreparedExport::prepare(&target).unwrap();
    let staged = entries(dir.path()).pop().unwrap();
    fs::write(&staged, vec![b'z'; PACKET.len() * 2]).unwrap();
    assert!(prepared
        .publish(PACKET, || panic!(
            "nonempty stage must fail before authorization"
        ))
        .is_err());
    assert!(entries(dir.path()).is_empty());
}

#[test]
fn replaced_stage_is_not_removed_or_published() {
    let (dir, target) = destination();
    let prepared = PreparedExport::prepare(&target).unwrap();
    let staged = entries(dir.path()).pop().unwrap();
    fs::remove_file(&staged).unwrap();
    fs::write(&staged, b"other file").unwrap();
    assert!(prepared
        .publish(PACKET, || panic!(
            "substituted stage must fail before authorization"
        ))
        .is_err());
    assert_eq!(fs::read(&staged).unwrap(), b"other file");
    assert_eq!(entries(dir.path()), vec![staged]);
}

#[test]
fn exact_packet_bound_is_accepted() {
    let (dir, target) = destination();
    let mut packet = vec![b' '; super::super::MAX_PACKET_BYTES];
    packet[..PACKET.len()].copy_from_slice(PACKET);
    PreparedExport::prepare(&target)
        .unwrap()
        .publish(&packet, || true)
        .unwrap();
    assert_eq!(fs::read(&target).unwrap(), packet);
    assert_eq!(entries(dir.path()), vec![target]);
}

#[test]
fn stage_identity_must_still_match_after_authorization() {
    let (dir, target) = destination();
    let prepared = PreparedExport::prepare(&target).unwrap();
    let staged = entries(dir.path()).pop().unwrap();
    let detached = dir.path().join("detached-stage");
    let result = prepared.publish(PACKET, || {
        // Synthetic owner-local filesystem change while the callback runs.
        fs::rename(&staged, &detached).unwrap();
        fs::write(&staged, b"unrelated fixture").unwrap();
        true
    });
    assert!(result.is_err());
    assert!(!target.exists());
    assert_eq!(fs::read(&staged).unwrap(), b"unrelated fixture");
    // The exact retained inode was cleared on failure; the unrelated entry
    // is not touched by cleanup.
    assert_eq!(fs::metadata(&detached).unwrap().len(), 0);
}
