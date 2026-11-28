//! Fixed five-resource Codex physical observer and `home/.orkworks/harnesses.json`
//! absence witness for macOS custody workers.
//!
//! Dormant during normal sidecar startup. Standalone from `crate::harness::*` so
//! integration tests can include `codex_capture_owner/mod.rs` directly while the
//! real `orkworksd` worker injects the `#1959` standard POSIX projector callback.

use std::ffi::CStr;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::time::Instant;

use sha2::{Digest, Sha256};

use super::framing::{ObservedResourceRecord, RootIdentity, ROOT_ROLE_COUNT};

pub(crate) const FIVE_RESOURCE_COUNT: usize = 5;
pub(crate) const MAX_FILE_BYTES: usize = 256 * 1024;
pub(crate) const MAX_PROJECTED_FRAGMENT_BYTES: usize = 16 * 1024;
pub(crate) const MAX_AGGREGATE_LEAF_BYTES: usize = 512 * 1024;
pub(crate) const MAX_RAW_READ_BUDGET_BYTES: usize = 2 * 1024 * 1024;
/// Worker-retained descriptors for a bound five-resource lease:
/// 3 root directories + 1 `home/.orkworks` absence-ancestor directory + 5 opened regular files.
pub(crate) const FIVE_RESOURCE_WORKER_RETAINED_FDS: usize = 9;

/// Immutable running-build source bytes compiled into `orkworksd`.
pub(crate) const RUNNING_BUILD_SESSION_METADATA_PY: &[u8] =
    include_bytes!("../../../scripts/session-metadata.py");
pub(crate) const RUNNING_BUILD_REPORT_HARNESS_EVENT_SH: &[u8] =
    include_bytes!("../../../scripts/report-harness-event.sh");

const DOT_CODEX_CSTR: &CStr = c".codex";
const HOOKS_JSON_CSTR: &CStr = c"hooks.json";
const DOT_ORKWORKS_CSTR: &CStr = c".orkworks";
const HARNESSES_JSON_CSTR: &CStr = c"harnesses.json";
const HOOK_SCRIPTS_CSTR: &CStr = c"hook-scripts";
const SESSION_METADATA_PY_CSTR: &CStr = c"session-metadata.py";
const REPORT_HARNESS_EVENT_SH_CSTR: &CStr = c"report-harness-event.sh";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum ResourceTag {
    CodexHookFragment = 0,
    InstalledMetadataHelper = 1,
    InstalledReporter = 2,
    SourceMetadataHelper = 3,
    SourceReporter = 4,
}

impl ResourceTag {
    pub(crate) const ALL: [Self; FIVE_RESOURCE_COUNT] = [
        Self::CodexHookFragment,
        Self::InstalledMetadataHelper,
        Self::InstalledReporter,
        Self::SourceMetadataHelper,
        Self::SourceReporter,
    ];

    pub(crate) fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::CodexHookFragment),
            1 => Some(Self::InstalledMetadataHelper),
            2 => Some(Self::InstalledReporter),
            3 => Some(Self::SourceMetadataHelper),
            4 => Some(Self::SourceReporter),
            _ => None,
        }
    }

    pub(crate) const fn as_u8(self) -> u8 {
        self as u8
    }

    pub(crate) const fn leaf_id(self) -> &'static str {
        match self {
            Self::CodexHookFragment => "codex-hook-fragment",
            Self::InstalledMetadataHelper => "installed-metadata-helper",
            Self::InstalledReporter => "installed-reporter",
            Self::SourceMetadataHelper => "source-metadata-helper",
            Self::SourceReporter => "source-reporter",
        }
    }
}

/// Closed, non-leaking internal denial categories (zero raw paths, carrier text,
/// or parser diagnostics).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum DenialCategory {
    None = 0,
    RootAliased = 1,
    SymlinkRejected = 2,
    NonRegularRejected = 3,
    HardLinkRejected = 4,
    AbsenceTargetPresent = 5,
    AbsenceCheckFailed = 6,
    MissingCarrier = 7,
    MissingOwnedFragment = 8,
    MalformedOrUnsupportedCarrier = 9,
    MissingAsset = 10,
    SourceByteMismatch = 11,
    PairwiseByteMismatch = 12,
    FileLimitExceeded = 13,
    ReadBudgetExceeded = 14,
    AggregateLimitExceeded = 15,
    ConcurrentChangeObserved = 16,
    IoOrPermissionDenied = 17,
    DeadlineExceeded = 18,
}

impl DenialCategory {
    pub(crate) fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::None),
            1 => Some(Self::RootAliased),
            2 => Some(Self::SymlinkRejected),
            3 => Some(Self::NonRegularRejected),
            4 => Some(Self::HardLinkRejected),
            5 => Some(Self::AbsenceTargetPresent),
            6 => Some(Self::AbsenceCheckFailed),
            7 => Some(Self::MissingCarrier),
            8 => Some(Self::MissingOwnedFragment),
            9 => Some(Self::MalformedOrUnsupportedCarrier),
            10 => Some(Self::MissingAsset),
            11 => Some(Self::SourceByteMismatch),
            12 => Some(Self::PairwiseByteMismatch),
            13 => Some(Self::FileLimitExceeded),
            14 => Some(Self::ReadBudgetExceeded),
            15 => Some(Self::AggregateLimitExceeded),
            16 => Some(Self::ConcurrentChangeObserved),
            17 => Some(Self::IoOrPermissionDenied),
            18 => Some(Self::DeadlineExceeded),
            _ => None,
        }
    }

    pub(crate) const fn as_u8(self) -> u8 {
        self as u8
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FragmentProjectionError {
    InputTooLarge,
    MalformedCarrier,
    UnsupportedFragment,
    OutputTooLarge,
}

/// Pure `#1959` standard POSIX projector callback injected by `main.rs`.
pub(crate) type FragmentProjector = fn(&[u8]) -> Result<Option<Vec<u8>>, FragmentProjectionError>;

/// Shared raw-byte read budget for one `BindAndObserveFive` or `Revalidate`
/// operation, charging every read byte plus `1` byte per EOF confirmation probe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ReadBudget {
    limit: usize,
    used: usize,
}

impl ReadBudget {
    pub(crate) const fn new(limit: usize) -> Self {
        Self { limit, used: 0 }
    }

    pub(crate) fn charge(&mut self, bytes: usize) -> Result<(), DenialCategory> {
        let next = self
            .used
            .checked_add(bytes)
            .ok_or(DenialCategory::ReadBudgetExceeded)?;
        if next > self.limit {
            return Err(DenialCategory::ReadBudgetExceeded);
        }
        self.used = next;
        Ok(())
    }

    pub(crate) const fn used(&self) -> usize {
        self.used
    }

    pub(crate) const fn remaining(&self) -> usize {
        self.limit - self.used
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FileIdentity {
    pub dev: u64,
    pub ino: u64,
    pub size: u64,
    pub mtime_sec: i64,
    pub mtime_nsec: i64,
    pub ctime_sec: i64,
    pub ctime_nsec: i64,
}

/// Private carrier receipt retained by the worker: custody identity plus
/// projected fragment length/digest only — never raw carrier bytes or a
/// whole-carrier digest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CarrierReceipt {
    file_identity: FileIdentity,
    projected_len: u32,
    projected_sha256: [u8; 32],
}

/// Existing-ancestor + missing-suffix witness for the stock user harness
/// document (`home/.orkworks/harnesses.json`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AbsenceAnchor {
    HomeRootMissingOrkworks(RootIdentity),
    OrkworksDirMissingHarnesses(RootIdentity),
}

enum StockHarnessAbsenceWitness {
    HomeRootMissingOrkworks(RootIdentity),
    OrkworksDir { fd: OwnedFd, id: RootIdentity },
}

/// Single shared non-mutating absence witness for `home/.orkworks/harnesses.json`.
/// Never creates directories; only `ENOENT` under validated parent custody
/// counts as absence. Returns the retained `.orkworks` directory descriptor when
/// present so `FiveResourceCustody::observe_and_bind` reuses the exact same
/// security-critical witness path without duplicate traversal or extra syscalls.
fn open_stock_harness_absence_witness(
    home_fd: BorrowedFd<'_>,
) -> Result<StockHarnessAbsenceWitness, DenialCategory> {
    let home_id = fstat_directory(home_fd)?;
    match open_dir_nofollow(home_fd, DOT_ORKWORKS_CSTR) {
        Ok((orkworks_fd, orkworks_id)) => {
            if orkworks_id == home_id {
                return Err(DenialCategory::RootAliased);
            }
            verify_harnesses_absent(orkworks_fd.as_fd())?;
            Ok(StockHarnessAbsenceWitness::OrkworksDir {
                fd: orkworks_fd,
                id: orkworks_id,
            })
        }
        Err(OpenDirError::NotFound) => {
            Ok(StockHarnessAbsenceWitness::HomeRootMissingOrkworks(home_id))
        }
        Err(OpenDirError::Denied(denial)) => Err(denial),
    }
}

/// Pure non-mutating absence probe for `home/.orkworks/harnesses.json`.
pub(crate) fn probe_stock_harness_absence(
    home_fd: BorrowedFd<'_>,
) -> Result<AbsenceAnchor, DenialCategory> {
    match open_stock_harness_absence_witness(home_fd)? {
        StockHarnessAbsenceWitness::HomeRootMissingOrkworks(home_id) => {
            Ok(AbsenceAnchor::HomeRootMissingOrkworks(home_id))
        }
        StockHarnessAbsenceWitness::OrkworksDir { fd: _, id } => {
            Ok(AbsenceAnchor::OrkworksDirMissingHarnesses(id))
        }
    }
}

pub(crate) struct FiveObservedPayload {
    pub absence_ancestor: RootIdentity,
    pub resources: Vec<ObservedResourceRecord>,
}

/// Live worker-owned custody for a bound five-resource lease.
///
/// Retains exact 9 descriptors (`3` root directories + `home/.orkworks` + `5`
/// opened regular files) and bounded identity/projection receipts without
/// caching raw carrier bytes, whole-carrier digests, or script byte copies.
pub(crate) struct FiveResourceCustody {
    roots: [OwnedFd; ROOT_ROLE_COUNT],
    orkworks_dir: OwnedFd,
    files: [OwnedFd; FIVE_RESOURCE_COUNT],
    orkworks_id: RootIdentity,
    hook_scripts_id: RootIdentity,
    codex_dir_id: RootIdentity,
    carrier_receipt: CarrierReceipt,
    asset_identities: [FileIdentity; 4],
}

impl FiveResourceCustody {
    /// Executes complete single-component `O_NOFOLLOW` traversal, absence
    /// verification, 6-directory / 5-file aliasing checks, bounded `pread`
    /// with pre/post-read verification, `#1959` projection, and pairwise +
    /// running-build source-byte validation.
    ///
    /// Traversal order (`home` -> `workspace` -> `packaged`) opens the single
    /// transient directory only while worker-retained FDs are `<= 7` (Bind
    /// peak `11` during traversal, `12` combined resource FDs on completion).
    pub(crate) fn observe_and_bind(
        roots: [OwnedFd; ROOT_ROLE_COUNT],
        root_identities: [RootIdentity; ROOT_ROLE_COUNT],
        projector: FragmentProjector,
        deadline: Instant,
    ) -> Result<(Self, FiveObservedPayload), DenialCategory> {
        check_deadline(deadline)?;
        // Reject root aliasing immediately before opening any child directories.
        if root_identities[0] == root_identities[1]
            || root_identities[0] == root_identities[2]
            || root_identities[1] == root_identities[2]
        {
            return Err(DenialCategory::RootAliased);
        }

        let mut budget = ReadBudget::new(MAX_RAW_READ_BUDGET_BYTES);

        // 1. `home` subtree FIRST via the shared absence witness (worker retained so far: 3 roots).
        let (orkworks_dir, orkworks_id) =
            match open_stock_harness_absence_witness(roots[1].as_fd())? {
                StockHarnessAbsenceWitness::OrkworksDir { fd, id } => (fd, id),
                StockHarnessAbsenceWitness::HomeRootMissingOrkworks(_) => {
                    return Err(DenialCategory::MissingAsset);
                }
            };

        // Open `home/.orkworks/hook-scripts` transiently (worker FDs: 4 retained + 1 transient).
        let (hook_scripts_dir, hook_scripts_id) =
            match open_dir_nofollow(orkworks_dir.as_fd(), HOOK_SCRIPTS_CSTR) {
                Ok(pair) => pair,
                Err(OpenDirError::NotFound) => return Err(DenialCategory::MissingAsset),
                Err(OpenDirError::Denied(denial)) => return Err(denial),
            };
        let inst_meta_fd = open_regular_nofollow(
            hook_scripts_dir.as_fd(),
            SESSION_METADATA_PY_CSTR,
            DenialCategory::MissingAsset,
        )?;
        let (inst_meta_bytes, inst_meta_id) = read_bounded_file_verified(
            inst_meta_fd.as_fd(),
            hook_scripts_dir.as_fd(),
            SESSION_METADATA_PY_CSTR,
            MAX_FILE_BYTES,
            &mut budget,
            deadline,
            None,
        )?;
        let inst_rep_fd = open_regular_nofollow(
            hook_scripts_dir.as_fd(),
            REPORT_HARNESS_EVENT_SH_CSTR,
            DenialCategory::MissingAsset,
        )?;
        let (inst_rep_bytes, inst_rep_id) = read_bounded_file_verified(
            inst_rep_fd.as_fd(),
            hook_scripts_dir.as_fd(),
            REPORT_HARNESS_EVENT_SH_CSTR,
            MAX_FILE_BYTES,
            &mut budget,
            deadline,
            None,
        )?;
        // Close transient `hook-scripts` before touching `workspace` (worker FDs: 6 retained).
        drop(hook_scripts_dir);

        // 2. `workspace` subtree (worker FDs: 6 retained + 1 transient `.codex` -> +1 hooks file).
        let (codex_dir, codex_dir_id) = match open_dir_nofollow(roots[0].as_fd(), DOT_CODEX_CSTR) {
            Ok(pair) => pair,
            Err(OpenDirError::NotFound) => return Err(DenialCategory::MissingCarrier),
            Err(OpenDirError::Denied(denial)) => return Err(denial),
        };
        let hooks_fd = open_regular_nofollow(
            codex_dir.as_fd(),
            HOOKS_JSON_CSTR,
            DenialCategory::MissingCarrier,
        )?;
        let (carrier_bytes, hooks_id) = read_bounded_file_verified(
            hooks_fd.as_fd(),
            codex_dir.as_fd(),
            HOOKS_JSON_CSTR,
            MAX_FILE_BYTES,
            &mut budget,
            deadline,
            None,
        )?;
        // Close transient `.codex` before opening `packaged/*` (worker FDs: 7 retained).
        drop(codex_dir);

        // Project transient carrier once and drop raw carrier bytes immediately.
        let projected_fragment = project_carrier(projector, carrier_bytes)?;
        let projected_sha256: [u8; 32] = Sha256::digest(&projected_fragment).into();
        let projected_len = u32::try_from(projected_fragment.len())
            .map_err(|_| DenialCategory::FileLimitExceeded)?;
        let carrier_receipt = CarrierReceipt {
            file_identity: hooks_id,
            projected_len,
            projected_sha256,
        };

        // 3. `packaged` subtree (0 transient FDs; worker retained reaches 9).
        let src_meta_fd = open_regular_nofollow(
            roots[2].as_fd(),
            SESSION_METADATA_PY_CSTR,
            DenialCategory::MissingAsset,
        )?;
        let (src_meta_bytes, src_meta_id) = read_bounded_file_verified(
            src_meta_fd.as_fd(),
            roots[2].as_fd(),
            SESSION_METADATA_PY_CSTR,
            MAX_FILE_BYTES,
            &mut budget,
            deadline,
            None,
        )?;
        let src_rep_fd = open_regular_nofollow(
            roots[2].as_fd(),
            REPORT_HARNESS_EVENT_SH_CSTR,
            DenialCategory::MissingAsset,
        )?;
        let (src_rep_bytes, src_rep_id) = read_bounded_file_verified(
            src_rep_fd.as_fd(),
            roots[2].as_fd(),
            REPORT_HARNESS_EVENT_SH_CSTR,
            MAX_FILE_BYTES,
            &mut budget,
            deadline,
            None,
        )?;

        // Require pairwise distinct (dev, ino) across all 6 directories and all 5 regular files.
        let all_dirs = [
            root_identities[0],
            root_identities[1],
            root_identities[2],
            orkworks_id,
            hook_scripts_id,
            codex_dir_id,
        ];
        if !all_identities_distinct(&all_dirs) {
            return Err(DenialCategory::RootAliased);
        }
        let all_files = [
            RootIdentity {
                dev: hooks_id.dev,
                ino: hooks_id.ino,
            },
            RootIdentity {
                dev: inst_meta_id.dev,
                ino: inst_meta_id.ino,
            },
            RootIdentity {
                dev: inst_rep_id.dev,
                ino: inst_rep_id.ino,
            },
            RootIdentity {
                dev: src_meta_id.dev,
                ino: src_meta_id.ino,
            },
            RootIdentity {
                dev: src_rep_id.dev,
                ino: src_rep_id.ino,
            },
        ];
        if !all_identities_distinct(&all_files) {
            return Err(DenialCategory::RootAliased);
        }

        // Source bytes must match the compiled-in immutable running-build assets,
        // and installed bytes must match source bytes pairwise.
        if src_meta_bytes.as_slice() != RUNNING_BUILD_SESSION_METADATA_PY
            || src_rep_bytes.as_slice() != RUNNING_BUILD_REPORT_HARNESS_EVENT_SH
        {
            return Err(DenialCategory::SourceByteMismatch);
        }
        if inst_meta_bytes != src_meta_bytes || inst_rep_bytes != src_rep_bytes {
            return Err(DenialCategory::PairwiseByteMismatch);
        }

        let aggregate_bytes = projected_fragment
            .len()
            .saturating_add(inst_meta_bytes.len())
            .saturating_add(inst_rep_bytes.len())
            .saturating_add(src_meta_bytes.len())
            .saturating_add(src_rep_bytes.len());
        if aggregate_bytes > MAX_AGGREGATE_LEAF_BYTES {
            return Err(DenialCategory::AggregateLimitExceeded);
        }
        check_deadline(deadline)?;

        let records = vec![
            ObservedResourceRecord {
                tag: ResourceTag::CodexHookFragment,
                dev: hooks_id.dev,
                ino: hooks_id.ino,
                bytes: projected_fragment,
            },
            ObservedResourceRecord {
                tag: ResourceTag::InstalledMetadataHelper,
                dev: inst_meta_id.dev,
                ino: inst_meta_id.ino,
                bytes: inst_meta_bytes,
            },
            ObservedResourceRecord {
                tag: ResourceTag::InstalledReporter,
                dev: inst_rep_id.dev,
                ino: inst_rep_id.ino,
                bytes: inst_rep_bytes,
            },
            ObservedResourceRecord {
                tag: ResourceTag::SourceMetadataHelper,
                dev: src_meta_id.dev,
                ino: src_meta_id.ino,
                bytes: src_meta_bytes,
            },
            ObservedResourceRecord {
                tag: ResourceTag::SourceReporter,
                dev: src_rep_id.dev,
                ino: src_rep_id.ino,
                bytes: src_rep_bytes,
            },
        ];

        let custody = Self {
            roots,
            orkworks_dir,
            files: [hooks_fd, inst_meta_fd, inst_rep_fd, src_meta_fd, src_rep_fd],
            orkworks_id,
            hook_scripts_id,
            codex_dir_id,
            carrier_receipt,
            asset_identities: [inst_meta_id, inst_rep_id, src_meta_id, src_rep_id],
        };
        Ok((
            custody,
            FiveObservedPayload {
                absence_ancestor: orkworks_id,
                resources: records,
            },
        ))
    }

    /// Revalidates all 3 intermediate directory bindings, `harnesses.json`
    /// absence, all 5 retained opened regular-file descriptors, pre/post-read
    /// metadata + parent/name bindings, fresh full script byte equality, and
    /// carrier re-projection under a single shared `2 MiB` read budget and
    /// deadline. Peak transient worker FDs: `1` (`13` combined resource FDs).
    pub(crate) fn revalidate(
        &self,
        projector: FragmentProjector,
        deadline: Instant,
    ) -> Result<(), DenialCategory> {
        check_deadline(deadline)?;
        let mut budget = ReadBudget::new(MAX_RAW_READ_BUDGET_BYTES);

        // 1. Verify `home -> .orkworks` binding and `harnesses.json` absence (0 extra FDs).
        let orkworks_entry = fstatat_directory(self.roots[1].as_fd(), DOT_ORKWORKS_CSTR)?;
        let orkworks_live = fstat_directory(self.orkworks_dir.as_fd())?;
        if orkworks_entry != self.orkworks_id || orkworks_live != self.orkworks_id {
            return Err(DenialCategory::ConcurrentChangeObserved);
        }
        verify_harnesses_absent(self.orkworks_dir.as_fd())?;

        // 2. Verify `home/.orkworks -> hook-scripts` and both installed assets (+1 transient FD).
        let (hook_scripts_dir, hook_scripts_live) =
            match open_dir_nofollow(self.orkworks_dir.as_fd(), HOOK_SCRIPTS_CSTR) {
                Ok(pair) => pair,
                Err(OpenDirError::NotFound) => return Err(DenialCategory::MissingAsset),
                Err(OpenDirError::Denied(denial)) => return Err(denial),
            };
        if hook_scripts_live != self.hook_scripts_id {
            return Err(DenialCategory::ConcurrentChangeObserved);
        }
        revalidate_asset(
            self.files[1].as_fd(),
            hook_scripts_dir.as_fd(),
            SESSION_METADATA_PY_CSTR,
            self.asset_identities[0],
            RUNNING_BUILD_SESSION_METADATA_PY,
            &mut budget,
            deadline,
        )?;
        revalidate_asset(
            self.files[2].as_fd(),
            hook_scripts_dir.as_fd(),
            REPORT_HARNESS_EVENT_SH_CSTR,
            self.asset_identities[1],
            RUNNING_BUILD_REPORT_HARNESS_EVENT_SH,
            &mut budget,
            deadline,
        )?;
        drop(hook_scripts_dir);

        // 3. Verify `workspace -> .codex` and re-project `hooks.json` (+1 transient FD).
        let (codex_dir, codex_live) = match open_dir_nofollow(self.roots[0].as_fd(), DOT_CODEX_CSTR)
        {
            Ok(pair) => pair,
            Err(OpenDirError::NotFound) => return Err(DenialCategory::MissingCarrier),
            Err(OpenDirError::Denied(denial)) => return Err(denial),
        };
        if codex_live != self.codex_dir_id {
            return Err(DenialCategory::ConcurrentChangeObserved);
        }
        let (carrier_bytes, current_hooks_id) = read_bounded_file_verified(
            self.files[0].as_fd(),
            codex_dir.as_fd(),
            HOOKS_JSON_CSTR,
            MAX_FILE_BYTES,
            &mut budget,
            deadline,
            None,
        )?;
        if current_hooks_id != self.carrier_receipt.file_identity {
            return Err(DenialCategory::ConcurrentChangeObserved);
        }
        let projected = project_carrier(projector, carrier_bytes)?;
        let projected_sha256: [u8; 32] = Sha256::digest(&projected).into();
        if projected.len() != self.carrier_receipt.projected_len as usize
            || projected_sha256 != self.carrier_receipt.projected_sha256
        {
            return Err(DenialCategory::ConcurrentChangeObserved);
        }
        drop(codex_dir);

        // 4. Verify `packaged` source assets (0 transient FDs).
        revalidate_asset(
            self.files[3].as_fd(),
            self.roots[2].as_fd(),
            SESSION_METADATA_PY_CSTR,
            self.asset_identities[2],
            RUNNING_BUILD_SESSION_METADATA_PY,
            &mut budget,
            deadline,
        )?;
        revalidate_asset(
            self.files[4].as_fd(),
            self.roots[2].as_fd(),
            REPORT_HARNESS_EVENT_SH_CSTR,
            self.asset_identities[3],
            RUNNING_BUILD_REPORT_HARNESS_EVENT_SH,
            &mut budget,
            deadline,
        )?;

        check_deadline(deadline)?;
        Ok(())
    }
}

/// Parent-side independent verification of `FiveObserved(Observed)` records
/// before publishing `Bound`. Any failure forces parent-side quarantine of the
/// worker slot (`ProtocolViolation`).
pub(crate) fn verify_parent_five_observed(
    root_identities: &[RootIdentity; ROOT_ROLE_COUNT],
    absence_ancestor: RootIdentity,
    resources: &[ObservedResourceRecord],
) -> bool {
    if resources.len() != FIVE_RESOURCE_COUNT {
        return false;
    }
    let dirs = [
        root_identities[0],
        root_identities[1],
        root_identities[2],
        absence_ancestor,
    ];
    if !all_identities_distinct(&dirs) {
        return false;
    }

    let mut file_ids = [RootIdentity { dev: 0, ino: 0 }; FIVE_RESOURCE_COUNT];
    let mut total_bytes = 0usize;
    for (idx, record) in resources.iter().enumerate() {
        if record.tag.as_u8() as usize != idx {
            return false;
        }
        let id = RootIdentity {
            dev: record.dev,
            ino: record.ino,
        };
        if dirs.contains(&id) {
            return false;
        }
        file_ids[idx] = id;
        total_bytes = match total_bytes.checked_add(record.bytes.len()) {
            Some(n) => n,
            None => return false,
        };
    }
    if !all_identities_distinct(&file_ids) || total_bytes > MAX_AGGREGATE_LEAF_BYTES {
        return false;
    }
    // Tag 0: projected canonical fragment (1..=16 KiB).
    if resources[0].bytes.is_empty() || resources[0].bytes.len() > MAX_PROJECTED_FRAGMENT_BYTES {
        return false;
    }
    // Tags 1..=4: installed and source scripts must match immutable running-build bytes.
    if resources[3].bytes.as_slice() != RUNNING_BUILD_SESSION_METADATA_PY
        || resources[4].bytes.as_slice() != RUNNING_BUILD_REPORT_HARNESS_EVENT_SH
    {
        return false;
    }
    if resources[1].bytes != resources[3].bytes || resources[2].bytes != resources[4].bytes {
        return false;
    }
    true
}

fn revalidate_asset(
    file_fd: BorrowedFd<'_>,
    parent_dir_fd: BorrowedFd<'_>,
    leaf_name: &CStr,
    expected_id: FileIdentity,
    expected_bytes: &[u8],
    budget: &mut ReadBudget,
    deadline: Instant,
) -> Result<(), DenialCategory> {
    let (bytes, current_id) = read_bounded_file_verified(
        file_fd,
        parent_dir_fd,
        leaf_name,
        MAX_FILE_BYTES,
        budget,
        deadline,
        None,
    )?;
    if current_id != expected_id || bytes.as_slice() != expected_bytes {
        return Err(DenialCategory::ConcurrentChangeObserved);
    }
    Ok(())
}

fn project_carrier(
    projector: FragmentProjector,
    carrier_bytes: Vec<u8>,
) -> Result<Vec<u8>, DenialCategory> {
    let result = projector(&carrier_bytes);
    // Explicitly drop raw carrier bytes immediately after projection.
    drop(carrier_bytes);
    match result {
        Ok(Some(projected)) => {
            if projected.is_empty() {
                return Err(DenialCategory::MalformedOrUnsupportedCarrier);
            }
            if projected.len() > MAX_PROJECTED_FRAGMENT_BYTES {
                return Err(DenialCategory::FileLimitExceeded);
            }
            Ok(projected)
        }
        Ok(None) => Err(DenialCategory::MissingOwnedFragment),
        Err(FragmentProjectionError::InputTooLarge | FragmentProjectionError::OutputTooLarge) => {
            Err(DenialCategory::FileLimitExceeded)
        }
        Err(
            FragmentProjectionError::MalformedCarrier
            | FragmentProjectionError::UnsupportedFragment,
        ) => Err(DenialCategory::MalformedOrUnsupportedCarrier),
    }
}

fn all_identities_distinct(ids: &[RootIdentity]) -> bool {
    for i in 0..ids.len() {
        for j in (i + 1)..ids.len() {
            if ids[i] == ids[j] {
                return false;
            }
        }
    }
    true
}

fn check_deadline(deadline: Instant) -> Result<(), DenialCategory> {
    if Instant::now() >= deadline {
        return Err(DenialCategory::DeadlineExceeded);
    }
    Ok(())
}

enum OpenDirError {
    NotFound,
    Denied(DenialCategory),
}

fn open_dir_nofollow(
    parent_fd: BorrowedFd<'_>,
    component: &CStr,
) -> Result<(OwnedFd, RootIdentity), OpenDirError> {
    // SAFETY: `parent_fd` is an open directory FD and `component` is a NUL-terminated single segment.
    let raw = unsafe {
        libc::openat(
            parent_fd.as_raw_fd(),
            component.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if raw < 0 {
        let errno = io::Error::last_os_error().raw_os_error();
        return Err(match errno {
            Some(libc::ENOENT) => OpenDirError::NotFound,
            Some(libc::ELOOP) => OpenDirError::Denied(DenialCategory::SymlinkRejected),
            Some(libc::ENOTDIR) => {
                // On macOS, openat(O_DIRECTORY | O_NOFOLLOW) on a symlink returns ENOTDIR.
                // Inspect via lstat-equivalent fstatat to classify symlinks accurately.
                if is_symlink_entry(parent_fd, component) {
                    OpenDirError::Denied(DenialCategory::SymlinkRejected)
                } else {
                    OpenDirError::Denied(DenialCategory::NonRegularRejected)
                }
            }
            _ => OpenDirError::Denied(DenialCategory::IoOrPermissionDenied),
        });
    }
    // SAFETY: `raw` is newly opened with O_CLOEXEC and owned exclusively here.
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    let id = fstat_directory(fd.as_fd()).map_err(OpenDirError::Denied)?;
    Ok((fd, id))
}

fn open_regular_nofollow(
    parent_fd: BorrowedFd<'_>,
    leaf: &CStr,
    missing_denial: DenialCategory,
) -> Result<OwnedFd, DenialCategory> {
    // SAFETY: `parent_fd` is an open directory FD and `leaf` is a NUL-terminated single segment.
    let raw = unsafe {
        libc::openat(
            parent_fd.as_raw_fd(),
            leaf.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if raw < 0 {
        let errno = io::Error::last_os_error().raw_os_error();
        return Err(match errno {
            Some(libc::ENOENT) => missing_denial,
            Some(libc::ELOOP) => DenialCategory::SymlinkRejected,
            Some(libc::EOPNOTSUPP) | Some(libc::ENXIO) => DenialCategory::NonRegularRejected,
            _ => DenialCategory::IoOrPermissionDenied,
        });
    }
    // SAFETY: `raw` is newly opened with O_CLOEXEC and owned exclusively here.
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    let _ = fstat_regular_single_link(fd.as_fd(), MAX_FILE_BYTES)?;
    Ok(fd)
}

fn verify_harnesses_absent(orkworks_fd: BorrowedFd<'_>) -> Result<(), DenialCategory> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: fstatat writes only to `stat` on success; AT_SYMLINK_NOFOLLOW catches dangling symlinks.
    let ret = unsafe {
        libc::fstatat(
            orkworks_fd.as_raw_fd(),
            HARNESSES_JSON_CSTR.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if ret == 0 {
        // SAFETY: fstatat succeeded.
        let stat = unsafe { stat.assume_init() };
        if (stat.st_mode & libc::S_IFMT) == libc::S_IFLNK {
            return Err(DenialCategory::SymlinkRejected);
        }
        return Err(DenialCategory::AbsenceTargetPresent);
    }
    match io::Error::last_os_error().raw_os_error() {
        Some(libc::ENOENT) => Ok(()),
        _ => Err(DenialCategory::AbsenceCheckFailed),
    }
}

fn is_symlink_entry(parent_fd: BorrowedFd<'_>, component: &CStr) -> bool {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: fstatat writes only to `stat` on success.
    let ret = unsafe {
        libc::fstatat(
            parent_fd.as_raw_fd(),
            component.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if ret != 0 {
        return false;
    }
    // SAFETY: fstatat succeeded.
    let stat = unsafe { stat.assume_init() };
    (stat.st_mode & libc::S_IFMT) == libc::S_IFLNK
}

fn fstat_directory(fd: BorrowedFd<'_>) -> Result<RootIdentity, DenialCategory> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: fstat writes only to `stat` on success.
    if unsafe { libc::fstat(fd.as_raw_fd(), stat.as_mut_ptr()) } != 0 {
        return Err(DenialCategory::IoOrPermissionDenied);
    }
    // SAFETY: fstat succeeded.
    let stat = unsafe { stat.assume_init() };
    if (stat.st_mode & libc::S_IFMT) != libc::S_IFDIR {
        return Err(DenialCategory::NonRegularRejected);
    }
    Ok(RootIdentity {
        dev: stat.st_dev as u64,
        ino: stat.st_ino,
    })
}

fn fstatat_directory(
    parent_fd: BorrowedFd<'_>,
    component: &CStr,
) -> Result<RootIdentity, DenialCategory> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: fstatat writes only to `stat` on success.
    if unsafe {
        libc::fstatat(
            parent_fd.as_raw_fd(),
            component.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        return Err(DenialCategory::ConcurrentChangeObserved);
    }
    // SAFETY: fstatat succeeded.
    let stat = unsafe { stat.assume_init() };
    match stat.st_mode & libc::S_IFMT {
        libc::S_IFDIR => Ok(RootIdentity {
            dev: stat.st_dev as u64,
            ino: stat.st_ino,
        }),
        libc::S_IFLNK => Err(DenialCategory::SymlinkRejected),
        _ => Err(DenialCategory::NonRegularRejected),
    }
}

fn fstat_regular_single_link(
    fd: BorrowedFd<'_>,
    max_bytes: usize,
) -> Result<FileIdentity, DenialCategory> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: fstat writes only to `stat` on success.
    if unsafe { libc::fstat(fd.as_raw_fd(), stat.as_mut_ptr()) } != 0 {
        return Err(DenialCategory::IoOrPermissionDenied);
    }
    // SAFETY: fstat succeeded.
    let stat = unsafe { stat.assume_init() };
    classify_regular_stat(&stat, max_bytes)
}

fn fstatat_regular_single_link(
    parent_fd: BorrowedFd<'_>,
    leaf: &CStr,
    max_bytes: usize,
) -> Result<FileIdentity, DenialCategory> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: fstatat writes only to `stat` on success.
    if unsafe {
        libc::fstatat(
            parent_fd.as_raw_fd(),
            leaf.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        return Err(DenialCategory::ConcurrentChangeObserved);
    }
    // SAFETY: fstatat succeeded.
    let stat = unsafe { stat.assume_init() };
    classify_regular_stat(&stat, max_bytes)
}

fn classify_regular_stat(
    stat: &libc::stat,
    max_bytes: usize,
) -> Result<FileIdentity, DenialCategory> {
    let kind = stat.st_mode & libc::S_IFMT;
    if kind == libc::S_IFLNK {
        return Err(DenialCategory::SymlinkRejected);
    }
    if kind != libc::S_IFREG {
        return Err(DenialCategory::NonRegularRejected);
    }
    if stat.st_nlink == 0 {
        return Err(DenialCategory::ConcurrentChangeObserved);
    }
    if stat.st_nlink != 1 {
        return Err(DenialCategory::HardLinkRejected);
    }
    if stat.st_size < 0 || (stat.st_size as usize) > max_bytes {
        return Err(DenialCategory::FileLimitExceeded);
    }
    Ok(FileIdentity {
        dev: stat.st_dev as u64,
        ino: stat.st_ino,
        size: stat.st_size as u64,
        mtime_sec: stat.st_mtime,
        mtime_nsec: stat.st_mtime_nsec,
        ctime_sec: stat.st_ctime,
        ctime_nsec: stat.st_ctime_nsec,
    })
}

pub(crate) fn read_bounded_file_verified(
    fd: BorrowedFd<'_>,
    parent_dir_fd: BorrowedFd<'_>,
    leaf_name: &CStr,
    max_bytes: usize,
    budget: &mut ReadBudget,
    deadline: Instant,
    before_post_stat: Option<&dyn Fn()>,
) -> Result<(Vec<u8>, FileIdentity), DenialCategory> {
    check_deadline(deadline)?;
    let pre = fstat_regular_single_link(fd, max_bytes)?;
    let mut out = Vec::with_capacity((pre.size as usize).min(max_bytes));
    let mut offset: libc::off_t = 0;
    let mut buf = [0u8; 8192];

    loop {
        check_deadline(deadline)?;
        let remaining_cap = max_bytes
            .saturating_add(1)
            .saturating_sub(out.len())
            .min(buf.len());
        // SAFETY: `fd` is open and `buf[..remaining_cap]` is valid writable storage.
        let n = unsafe {
            libc::pread(
                fd.as_raw_fd(),
                buf.as_mut_ptr().cast(),
                remaining_cap,
                offset,
            )
        };
        if n == 0 {
            // Charge 1 byte for the EOF confirmation probe against the shared 2 MiB budget.
            budget.charge(1)?;
            break;
        }
        if n < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(DenialCategory::IoOrPermissionDenied);
        }
        let n = n as usize;
        budget.charge(n)?;
        if out.len().saturating_add(n) > max_bytes {
            return Err(DenialCategory::FileLimitExceeded);
        }
        out.extend_from_slice(&buf[..n]);
        offset = offset
            .checked_add(n as libc::off_t)
            .ok_or(DenialCategory::FileLimitExceeded)?;
    }

    if let Some(hook) = before_post_stat {
        hook();
    }

    let post = fstat_regular_single_link(fd, max_bytes)?;
    let entry = fstatat_regular_single_link(parent_dir_fd, leaf_name, max_bytes)?;
    if pre != post || out.len() as u64 != post.size || entry != post {
        return Err(DenialCategory::ConcurrentChangeObserved);
    }
    Ok((out, post))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::time::Duration;

    fn open_dir_fd(path: &Path) -> OwnedFd {
        let c = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: valid NUL-terminated path with O_CLOEXEC.
        let raw = unsafe {
            libc::open(
                c.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        assert!(raw >= 0);
        // SAFETY: newly opened OwnedFd.
        unsafe { OwnedFd::from_raw_fd(raw) }
    }

    #[test]
    fn read_budget_enforces_2_mib_cap_and_eof_probe_charge() {
        let mut budget = ReadBudget::new(MAX_RAW_READ_BUDGET_BYTES);
        assert_eq!(budget.remaining(), 2 * 1024 * 1024);
        budget.charge(2 * 1024 * 1024 - 1).unwrap();
        // 1-byte EOF confirmation probe fits exactly at 2 MiB.
        budget.charge(1).unwrap();
        assert_eq!(budget.used(), MAX_RAW_READ_BUDGET_BYTES);
        assert_eq!(budget.charge(1), Err(DenialCategory::ReadBudgetExceeded));
    }

    #[test]
    fn absence_witness_distinguishes_missing_orkworks_from_missing_harnesses_without_mutating() {
        let dir = tempfile::tempdir().unwrap();
        let home = open_dir_fd(dir.path());
        let home_id = fstat_directory(home.as_fd()).unwrap();

        // Missing `.orkworks` returns HomeRootMissingOrkworks and does not create `.orkworks`.
        let anchor = probe_stock_harness_absence(home.as_fd()).unwrap();
        assert_eq!(anchor, AbsenceAnchor::HomeRootMissingOrkworks(home_id));
        assert!(!dir.path().join(".orkworks").exists());

        // Present `.orkworks` with absent `harnesses.json` returns OrkworksDirMissingHarnesses.
        fs::create_dir(dir.path().join(".orkworks")).unwrap();
        let orkworks = open_dir_fd(&dir.path().join(".orkworks"));
        let orkworks_id = fstat_directory(orkworks.as_fd()).unwrap();
        let anchor = probe_stock_harness_absence(home.as_fd()).unwrap();
        assert_eq!(
            anchor,
            AbsenceAnchor::OrkworksDirMissingHarnesses(orkworks_id)
        );

        // Present empty file or dangling symlink denies availability.
        fs::write(dir.path().join(".orkworks/harnesses.json"), "{}").unwrap();
        assert_eq!(
            probe_stock_harness_absence(home.as_fd()),
            Err(DenialCategory::AbsenceTargetPresent)
        );
        fs::remove_file(dir.path().join(".orkworks/harnesses.json")).unwrap();
        std::os::unix::fs::symlink(
            dir.path().join("nonexistent-target"),
            dir.path().join(".orkworks/harnesses.json"),
        )
        .unwrap();
        assert_eq!(
            probe_stock_harness_absence(home.as_fd()),
            Err(DenialCategory::SymlinkRejected)
        );
    }

    #[test]
    fn read_bounded_file_verified_detects_concurrent_mutation_and_eof_charge() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.txt");
        fs::write(&path, b"hello").unwrap();
        let dir_fd = open_dir_fd(dir.path());
        let leaf = c"sample.txt";
        let file_fd =
            open_regular_nofollow(dir_fd.as_fd(), leaf, DenialCategory::MissingAsset).unwrap();

        let mut budget = ReadBudget::new(6); // exact 5 data bytes + 1 EOF probe byte.
        let (bytes, _id) = read_bounded_file_verified(
            file_fd.as_fd(),
            dir_fd.as_fd(),
            leaf,
            MAX_FILE_BYTES,
            &mut budget,
            Instant::now() + Duration::from_secs(3),
            None,
        )
        .unwrap();
        assert_eq!(bytes, b"hello");
        assert_eq!(budget.used(), 6);

        // Budget of 5 denies the 1-byte EOF confirmation probe.
        let mut tight = ReadBudget::new(5);
        assert_eq!(
            read_bounded_file_verified(
                file_fd.as_fd(),
                dir_fd.as_fd(),
                leaf,
                MAX_FILE_BYTES,
                &mut tight,
                Instant::now() + Duration::from_secs(3),
                None,
            ),
            Err(DenialCategory::ReadBudgetExceeded)
        );

        // Mutating the file between pre-stat/read and post-stat triggers ConcurrentChangeObserved.
        let mut budget2 = ReadBudget::new(MAX_RAW_READ_BUDGET_BYTES);
        let err = read_bounded_file_verified(
            file_fd.as_fd(),
            dir_fd.as_fd(),
            leaf,
            MAX_FILE_BYTES,
            &mut budget2,
            Instant::now() + Duration::from_secs(3),
            Some(&|| {
                fs::write(&path, b"mutated-in-place").unwrap();
            }),
        )
        .unwrap_err();
        assert_eq!(err, DenialCategory::ConcurrentChangeObserved);
    }
}
