use super::ordinary_io::{Entry, OrdinaryIo};
use crate::workspace_runtime::WorkspaceLease;
use std::{fs, io::ErrorKind, sync::Arc};

fn fixture() -> (tempfile::TempDir, Arc<WorkspaceLease>, OrdinaryIo) {
    let root = tempfile::tempdir().unwrap();
    let lease = Arc::new(WorkspaceLease::acquire(root.path()).unwrap());
    fs::create_dir(root.path().join("workflow-observations")).unwrap();
    let io = OrdinaryIo::open(root.path(), lease.clone()).unwrap();
    (root, lease, io)
}

#[test]
fn ordinary_file_effects_preserve_bytes_and_directory_identity() {
    let (root, _lease, io) = fixture();
    let identity = io.identity();
    let counter = Entry::Counter;
    let segment = Entry::Segment("synthetic-session");
    io.replace(counter, b"1").unwrap();
    io.append(segment, b"first\n").unwrap();
    io.append(segment, b"second\n").unwrap();
    assert_eq!(io.read(counter, 16).unwrap(), b"1");
    assert_eq!(io.read(segment, 32).unwrap(), b"first\nsecond\n");

    io.replace(counter, b"2").unwrap();
    io.truncate(segment, 6).unwrap();
    assert_eq!(io.read(segment, 16).unwrap(), b"first\n");
    io.replace(segment, b"retained\n").unwrap();
    assert_eq!(io.read(counter, 16).unwrap(), b"2");
    assert_eq!(io.read(segment, 16).unwrap(), b"retained\n");
    assert_eq!(io.identity(), identity);
    io.validate().unwrap();

    let dir = root.path().join("workflow-observations");
    assert_eq!(fs::read(dir.join("sequence")).unwrap(), b"2");
    assert_eq!(
        fs::read(dir.join("synthetic-session.ndjson")).unwrap(),
        b"retained\n"
    );
    io.remove(segment).unwrap();
    io.remove(segment).unwrap();
    assert_eq!(
        io.read(segment, 16).unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert_eq!(fs::read(dir.join("sequence")).unwrap(), b"2");
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
}

#[test]
fn ordinary_reads_are_bounded_and_reject_unsupported_operands() {
    let (root, _lease, io) = fixture();
    io.replace(Entry::Counter, b"1234").unwrap();
    assert!(io.read(Entry::Counter, 3).is_err());
    assert_eq!(io.read(Entry::Counter, 4).unwrap(), b"1234");
    assert!(io.append(Entry::Segment(""), b"").is_err());
    assert!(io.replace(Entry::Segment("not/a/component"), b"").is_err());
    assert!(io.truncate(Entry::Counter, 5).is_err());
    assert!(io.append(Entry::Counter, b"5").is_err());
    assert!(io.remove(Entry::Counter).is_err());
    assert_eq!(io.read(Entry::Counter, 4).unwrap(), b"1234");
    let dir = root.path().join("workflow-observations");
    fs::create_dir(dir.join("not-a-file.ndjson")).unwrap();
    let entry = Entry::Segment("not-a-file");
    assert!(io.read(entry, 16).is_err());
    assert!(io.append(entry, b"").is_err());
    assert!(io.replace(entry, b"").is_err());
    assert!(io.remove(entry).is_err());
    assert!(dir.join("not-a-file.ndjson").is_dir());
}

#[test]
fn physical_binding_rejects_an_unrelated_lease_and_replaced_directory() {
    let (root, _lease, io) = fixture();
    let other = tempfile::tempdir().unwrap();
    let other_lease = Arc::new(WorkspaceLease::acquire(other.path()).unwrap());
    assert!(OrdinaryIo::open(root.path(), other_lease).is_err());
    io.replace(Entry::Counter, b"1").unwrap();
    let directory = root.path().join("workflow-observations");
    let original = root.path().join("original-observations");
    fs::rename(&directory, &original).unwrap();
    fs::create_dir(&directory).unwrap();
    fs::write(directory.join("sequence"), b"9").unwrap();

    assert!(io.validate().is_err());
    assert!(io.read(Entry::Counter, 16).is_err());
    assert!(io.replace(Entry::Counter, b"2").is_err());
    assert_eq!(fs::read(directory.join("sequence")).unwrap(), b"9");
    assert_eq!(fs::read(original.join("sequence")).unwrap(), b"1");
}

#[test]
fn physical_binding_rejects_reopened_metadata_root() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("workspace");
    let lease = Arc::new(WorkspaceLease::acquire(&root).unwrap());
    fs::create_dir(root.join("workflow-observations")).unwrap();
    let io = OrdinaryIo::open(&root, lease).unwrap();
    io.replace(Entry::Counter, b"1").unwrap();

    let original = parent.path().join("retired-workspace");
    fs::rename(&root, &original).unwrap();
    fs::create_dir_all(root.join("workflow-observations")).unwrap();
    let replacement_lease = Arc::new(WorkspaceLease::acquire(&root).unwrap());
    let replacement = OrdinaryIo::open(&root, replacement_lease).unwrap();
    replacement.replace(Entry::Counter, b"9").unwrap();

    assert_ne!(io.identity(), replacement.identity());
    assert!(io.validate().is_err());
    assert!(io.replace(Entry::Counter, b"2").is_err());
    assert_eq!(replacement.read(Entry::Counter, 16).unwrap(), b"9");
    assert_eq!(
        fs::read(original.join("workflow-observations/sequence")).unwrap(),
        b"1"
    );
}

#[test]
fn ordinary_replacement_preserves_existing_posix_mode() {
    use std::os::unix::fs::PermissionsExt;
    let (root, _lease, io) = fixture();
    let entry = Entry::Segment("metadata-mode");
    io.replace(entry, b"initial").unwrap();
    let path = root
        .path()
        .join("workflow-observations/metadata-mode.ndjson");
    let initial = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    let restricted = if initial == 0o600 { 0o400 } else { 0o600 };
    fs::set_permissions(&path, fs::Permissions::from_mode(restricted)).unwrap();

    io.replace(entry, b"updated").unwrap();
    assert_eq!(io.read(entry, 16).unwrap(), b"updated");
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        restricted
    );
}

#[test]
fn ordinary_filename_limit_includes_segment_suffix() {
    let (root, _lease, io) = fixture();
    let dir = root.path().join("workflow-observations");
    use std::os::fd::AsRawFd;
    let parent = fs::File::open(&dir).unwrap();
    // SAFETY: live directory descriptor and fixed component-limit selector.
    let limit = usize::try_from(unsafe { libc::fpathconf(parent.as_raw_fd(), libc::_PC_NAME_MAX) })
        .unwrap();
    let max_id = limit.checked_sub(".ndjson".len()).unwrap().min(256);
    let boundary = "a".repeat(max_id);
    io.replace(Entry::Segment(&boundary), b"valid").unwrap();
    io.remove(Entry::Segment(&boundary)).unwrap();
    let id = "a".repeat(max_id + 1);
    let error = io.replace(Entry::Segment(&id), b"invalid").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
    assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
}
