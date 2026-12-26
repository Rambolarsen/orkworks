//! Compares the JSON files from before the switch with the import manifest.
//!
//! The manifest names every file. With 100,000 sessions, holding it in memory cost
//! more than everything else the sidecar does, so its entries are read one by one.
use super::activation::MAX_RETAINED_MANIFEST_BYTES;
use super::activation::{open_regular_bounded_file, validate_inventory_entry};
use super::activation::{FormatActivationMarker, LegacyWriteDiagnostic, SOURCE_PREFIXES};
use super::activation::{EXTERNAL_PREFIXES, IMPORT_MANIFEST_FILE, SESSION_STORE_DIR};
use super::org_parity_staging::{hash_regular_file_entry, ImportDigest, InventoryFileEntry};
use serde::de::{DeserializeSeed, Deserializer, Error, IgnoredAny, MapAccess, SeqAccess, Visitor};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::Read;
use std::path::Path;

/// Stands in for a path, so that all of them fit in a few MiB.
type PathKey = [u8; 16];

fn path_key(path: &str) -> PathKey {
    let digest = Sha256::digest(path.as_bytes());
    std::array::from_fn(|index| digest[index])
}

pub(super) fn compare_with_import(
    root: &Path,
    workspace: &str,
    marker: &FormatActivationMarker,
) -> Result<LegacyWriteDiagnostic, String> {
    let manifest = root.join(SESSION_STORE_DIR).join(IMPORT_MANIFEST_FILE);
    let (file, byte_len) = open_regular_bounded_file(&manifest, MAX_RETAINED_MANIFEST_BYTES)
        .map_err(|error| format!("retained import manifest: {error}"))?;
    // It may grow while it is read.
    let file = file.take(byte_len);
    let mut check = Check {
        root,
        marker,
        workspace,
        digest: ImportDigest::new(workspace),
        next: Some(Files::Source),
        listed: HashSet::new(),
        found: LegacyWriteDiagnostic {
            changed_or_added_paths: Vec::new(),
            missing_paths: Vec::new(),
        },
    };
    let mut reader = serde_json::Deserializer::from_reader(std::io::BufReader::new(file));
    Fields(&mut check, Level::Record)
        .deserialize(&mut reader)
        .and_then(|()| reader.end())
        .map_err(|error| format!("retained import manifest: {error}"))?;
    if check.next.is_some() || check.digest.finish() != marker.import_digest {
        return Err("retained import manifest importDigest does not match inventory".into());
    }
    for prefix in SOURCE_PREFIXES {
        let folder = prefix.trim_end_matches('/');
        match std::fs::symlink_metadata(root.join(folder)) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(format!("{folder} must be a regular directory")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("unable to scan {folder}: {error}")),
        }
        add_unlisted(root, folder, &check.listed, &mut check.found)
            .map_err(|error| format!("unable to scan {folder}: {error}"))?;
    }
    check.found.changed_or_added_paths.sort();
    Ok(check.found)
}

fn add_unlisted(
    root: &Path,
    folder: &str,
    listed: &HashSet<PathKey>,
    found: &mut LegacyWriteDiagnostic,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(root.join(folder))? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return Err(std::io::Error::other("a file name is not valid UTF-8"));
        };
        let path = format!("{folder}/{name}");
        let kind = entry.file_type()?;
        if kind.is_dir() {
            add_unlisted(root, &path, listed, found)?;
        } else if !kind.is_file() {
            return Err(std::io::Error::other(format!(
                "{path} is not a regular file"
            )));
        } else if !listed.contains(&path_key(&path)) {
            found.changed_or_added_paths.push(path);
        }
    }
    Ok(())
}

fn is_gone(error: &std::io::Error) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    matches!(error.kind(), NotFound | NotADirectory)
}

fn is_folder(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

#[derive(Clone, Copy, PartialEq)]
enum Files {
    Source,
    External,
}

struct Check<'a> {
    root: &'a Path,
    marker: &'a FormatActivationMarker,
    workspace: &'a str,
    digest: ImportDigest,
    /// The digest covers the source files first, so they must also come first.
    next: Option<Files>,
    listed: HashSet<PathKey>,
    found: LegacyWriteDiagnostic,
}

impl Check<'_> {
    fn entry(
        &mut self,
        files: Files,
        entry: &InventoryFileEntry,
        previous: Option<&str>,
    ) -> Result<(), String> {
        let (prefixes, label) = match files {
            Files::Source => (SOURCE_PREFIXES, "source file"),
            Files::External => (EXTERNAL_PREFIXES, "external file"),
        };
        validate_inventory_entry(entry, previous, prefixes, label)?;
        self.digest.entry(entry);
        if files == Files::External {
            return Ok(());
        }
        let path = &entry.relative_path;
        self.listed.insert(path_key(path));
        match hash_regular_file_entry(self.root, path) {
            Ok(actual) if actual == *entry => {}
            Ok(_) => self.found.changed_or_added_paths.push(path.clone()),
            Err(error) if is_gone(&error) || is_folder(&self.root.join(path)) => {
                self.found.missing_paths.push(path.clone())
            }
            Err(error) => return Err(format!("unable to hash {path}: {error}")),
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Level {
    Record,
    Manifest,
}

struct Fields<'c, 'a>(&'c mut Check<'a>, Level);

impl<'de> DeserializeSeed<'de> for Fields<'_, '_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Fields<'_, '_> {
    type Value = ();
    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("an import record")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let Self(check, level) = self;
        while let Some(field) = map.next_key::<String>()? {
            let expected = match (level, field.as_str()) {
                (Level::Record, "manifest") => {
                    map.next_value_seed(Fields(&mut *check, Level::Manifest))?;
                    continue;
                }
                (Level::Manifest, "sourceFiles") => {
                    map.next_value_seed(Entries(&mut *check, Files::Source))?;
                    continue;
                }
                (Level::Manifest, "externalFiles") => {
                    map.next_value_seed(Entries(&mut *check, Files::External))?;
                    continue;
                }
                (Level::Manifest, "workspace") => check.workspace,
                (Level::Manifest, "epoch") => &check.marker.epoch,
                (Level::Manifest, "importDigest") => &check.marker.import_digest,
                _ => {
                    map.next_value::<IgnoredAny>()?;
                    continue;
                }
            };
            if map.next_value::<String>()? != expected {
                return Err(A::Error::custom(format!(
                    "{field} does not match the active format.json marker"
                )));
            }
        }
        Ok(())
    }
}

struct Entries<'c, 'a>(&'c mut Check<'a>, Files);

impl<'de> DeserializeSeed<'de> for Entries<'_, '_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for Entries<'_, '_> {
    type Value = ();
    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a list of files")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut entries: A) -> Result<(), A::Error> {
        let Self(check, files) = self;
        if check.next != Some(files) {
            return Err(A::Error::custom("the file lists are out of order"));
        }
        let mut previous: Option<String> = None;
        while let Some(entry) = entries.next_element::<InventoryFileEntry>()? {
            check
                .entry(files, &entry, previous.as_deref())
                .map_err(A::Error::custom)?;
            previous = Some(entry.relative_path);
        }
        check.next = (files == Files::Source).then_some(Files::External);
        if check.next.is_some() {
            check.digest.externals();
        }
        Ok(())
    }
}
