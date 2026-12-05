//! Direct Windows identity probes for #2376. These fixtures exercise native
//! behavior while the repository identity adapter stays unsupported on Windows.

use super::super::MAX_NATIVE_PATH_BYTES;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::mem::size_of_val;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::{symlink_dir, MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::null_mut;
use windows_sys::Win32::Storage::FileSystem::{
    FileIdInfo, GetDriveTypeW, GetFileInformationByHandleEx, GetFinalPathNameByHandleW,
    GetVolumeInformationByHandleW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_NAME_NORMALIZED,
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, VOLUME_NAME_DOS,
};

#[derive(Debug, PartialEq, Eq)]
struct NativeIdentity {
    locator: Vec<u16>,
    volume: u64,
    file_id: [u8; 16],
}

fn open_directory(path: &Path, extra_flags: u32) -> File {
    let file = OpenOptions::new()
        .read(true)
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | extra_flags)
        .open(path)
        .expect("open fixture directory");
    // A directory reparse point still carries the native directory attribute.
    assert_ne!(
        file.metadata().unwrap().file_attributes() & FILE_ATTRIBUTE_DIRECTORY,
        0,
        "expected a native directory handle"
    );
    file
}

fn inspect(file: &File) -> NativeIdentity {
    let handle = file.as_raw_handle();
    let mut path = [0u16; MAX_NATIVE_PATH_BYTES / 2 + 1];
    let mut file_id = FILE_ID_INFO::default();
    let mut filesystem = [0u16; 16];
    // SAFETY: All outputs are writable for the given sizes. The open File
    // owns the handle for the duration of these metadata queries.
    unsafe {
        let len = GetFinalPathNameByHandleW(
            handle,
            path.as_mut_ptr(),
            path.len() as u32,
            FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
        ) as usize;
        assert!(len > 0, "native path query: {}", io::Error::last_os_error());
        assert!(len < path.len(), "canonical path exceeds the v1 byte bound");
        assert_ne!(
            GetFileInformationByHandleEx(
                handle,
                FileIdInfo,
                (&mut file_id as *mut FILE_ID_INFO).cast(),
                size_of_val(&file_id) as u32,
            ),
            0,
            "FileIdInfo: {}",
            io::Error::last_os_error()
        );
        assert_ne!(
            GetVolumeInformationByHandleW(
                handle,
                null_mut(),
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                filesystem.as_mut_ptr(),
                filesystem.len() as u32,
            ),
            0,
            "volume query: {}",
            io::Error::last_os_error()
        );
        assert_eq!(&filesystem[..5], &[78, 84, 70, 83, 0], "expected NTFS");
        let locator = &path[..len];
        assert!(
            locator.starts_with(&[92, 92, 63, 92]),
            "expected verbatim path"
        );
        assert!(matches!(locator.get(4), Some(65..=90 | 97..=122)));
        assert_eq!(
            locator.get(5..7),
            Some(&[58, 92][..]),
            "expected drive path"
        );
        let drive_root = [path[4], 58, 92, 0];
        assert_eq!(
            GetDriveTypeW(drive_root.as_ptr()),
            3,
            "expected fixed drive"
        );
        assert_ne!(file_id.FileId.Identifier, [0; 16]);
        NativeIdentity {
            locator: locator.to_vec(),
            volume: file_id.VolumeSerialNumber,
            file_id: file_id.FileId.Identifier,
        }
    }
}

fn observe(path: &Path) -> NativeIdentity {
    inspect(&open_directory(path, 0))
}

#[test]
#[ignore = "native evidence fixture requires a fixed local NTFS temporary directory"]
fn primary_and_linked_share_common_directory_but_clone_is_distinct() {
    let root = tempfile::tempdir().unwrap();
    let primary_path = root.path().join("primary");
    let linked_path = root.path().join("linked");
    let cloned_path = root.path().join("clone");
    let primary = git2::Repository::init(&primary_path).unwrap();
    let tree = primary
        .find_tree(primary.treebuilder(None).unwrap().write().unwrap())
        .unwrap();
    let author = git2::Signature::now("OrkWorks fixture", "fixture@example.invalid").unwrap();
    let commit = primary
        .commit(Some("HEAD"), &author, &author, "fixture", &tree, &[])
        .unwrap();
    let worktree = primary
        .worktree("fixture-linked", &linked_path, None)
        .unwrap();
    let linked = git2::Repository::open(&linked_path).unwrap();
    let clone = git2::Repository::clone(primary_path.to_str().unwrap(), &cloned_path).unwrap();
    assert_eq!(linked.head().unwrap().target(), Some(commit));
    assert_eq!(clone.head().unwrap().target(), Some(commit));

    let common = observe(primary.commondir());
    assert_eq!(common, observe(linked.commondir()));
    assert_ne!(common.file_id, observe(clone.commondir()).file_id);
    assert_ne!(
        observe(primary.path()).file_id,
        observe(linked.path()).file_id
    );

    drop(tree);
    drop((worktree, primary, linked, clone));
    root.close().unwrap();
}

#[test]
#[ignore = "native evidence fixture requires a fixed local NTFS temporary directory"]
fn case_alias_and_long_unicode_locator_reopen_exactly() {
    let root = tempfile::tempdir().unwrap();
    let mixed = root.path().join("MiXeD");
    fs::create_dir(&mixed).unwrap();
    assert_eq!(observe(&mixed), observe(&root.path().join("mixed")));

    let part = "répertoire".repeat(18);
    let deep = mixed.join(&part).join(&part);
    fs::create_dir_all(&deep).unwrap();
    let kept = open_directory(&deep, 0);
    let original = inspect(&kept);
    assert!(original.locator.len() > 260);
    assert!(original.locator.contains(&('é' as u16)));
    let canonical = PathBuf::from(OsString::from_wide(&original.locator));
    let reopened = open_directory(&canonical, FILE_FLAG_OPEN_REPARSE_POINT);
    assert_eq!(original, inspect(&reopened));

    drop((kept, reopened));
    root.close().unwrap();
}

#[test]
#[ignore = "native evidence fixture requires a fixed local NTFS temporary directory"]
fn retained_handle_distinguishes_relocation_from_same_path_replacement() {
    let root = tempfile::tempdir().unwrap();
    let original_path = root.path().join("original");
    let moved_path = root.path().join("moved");
    fs::create_dir(&original_path).unwrap();
    let kept = open_directory(&original_path, 0);
    let original = inspect(&kept);

    fs::rename(&original_path, &moved_path).unwrap();
    fs::create_dir(&original_path).unwrap();
    let moved = inspect(&kept);
    assert_eq!(moved, observe(&moved_path));
    assert_eq!(original.file_id, moved.file_id);
    assert_ne!(original.locator, moved.locator);
    let replacement = observe(&original_path);
    assert_eq!(original.locator, replacement.locator);
    assert_ne!(original.file_id, replacement.file_id);

    drop(kept);
    root.close().unwrap();
}

fn assert_reparse_alias(create_alias: impl Fn(&Path, &str, &str)) {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("original");
    fs::create_dir(&target).unwrap();
    create_alias(root.path(), "alias", "original");

    let retained = open_directory(&root.path().join("alias"), 0);
    let original = inspect(&retained);
    assert_eq!(original, observe(&target));

    let canonical = PathBuf::from(OsString::from_wide(&original.locator));
    let reopened = open_directory(&canonical, FILE_FLAG_OPEN_REPARSE_POINT);
    assert_eq!(original, inspect(&reopened));
    drop(reopened);

    let relocated = root.path().join("relocated");
    fs::rename(&target, &relocated).unwrap();
    create_alias(root.path(), "original", "relocated");

    let moved = inspect(&retained);
    assert_eq!(original.file_id, moved.file_id);
    assert_eq!(original.volume, moved.volume);
    assert_ne!(original.locator, moved.locator);
    assert_eq!(moved, observe(&relocated));
    assert_eq!(moved, observe(&canonical));

    let replacement = open_directory(&canonical, FILE_FLAG_OPEN_REPARSE_POINT);
    assert_ne!(
        replacement.metadata().unwrap().file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT,
        0,
        "the canonical reopen must expose the reparse point"
    );
    let junction_or_symlink = inspect(&replacement);
    assert_eq!(original.volume, junction_or_symlink.volume);
    assert_ne!(original.file_id, junction_or_symlink.file_id);

    drop((replacement, retained));
    fs::remove_dir(&canonical).unwrap();
    fs::remove_dir(root.path().join("alias")).unwrap();
    root.close().unwrap();
}

#[test]
#[ignore = "native evidence fixture requires a fixed local NTFS temporary directory"]
fn junction_alias_resolves_but_a_replaced_canonical_path_exposes_the_junction() {
    assert_reparse_alias(|root, link, target| {
        // mklink is a cmd built-in. Only fixed fixture names enter the command;
        // the actual scratch path is passed as the native process directory.
        let output = Command::new("cmd.exe")
            .current_dir(root)
            .args(["/d", "/c", "mklink", "/j", link, target])
            .output()
            .expect("run the directory junction fixture");
        assert!(
            output.status.success(),
            "create directory junction: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    });
}

#[test]
#[ignore = "native evidence fixture requires local NTFS and permission to create symlinks"]
fn symlink_alias_resolves_but_a_replaced_canonical_path_exposes_the_symlink() {
    assert_reparse_alias(|root, link, target| {
        symlink_dir(root.join(target), root.join(link)).expect("create directory symlink");
    });
}
