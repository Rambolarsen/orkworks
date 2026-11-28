#![cfg(target_os = "macos")]
//! Native macOS qualification tests for Step 4 (#2304): dormant fixed
//! five-resource Codex physical observer and `home/.orkworks/harnesses.json`
//! absence witness over the startup-sealed custody pool.

#[path = "../src/taskmaster/codex_capture_owner/mod.rs"]
mod codex_capture_owner;

use std::ffi::CString;
use std::fs;
use std::io;
use std::os::fd::{AsFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use codex_capture_owner::framing::{
    self, BindStatus, ControlFrame, ObservedResourceRecord, RootIdentity, MAX_PAYLOAD_BYTES,
};
use codex_capture_owner::lease::{
    LeaseError, LeasePool, RevalidateOutcome, CONTROLLER_DESCRIPTORS_PER_SLOT, DEFAULT_LEASE_TTL,
    DEFAULT_OP_DEADLINE, GLOBAL_DESCRIPTOR_CAP, MAX_RESOURCE_DESCRIPTORS_PER_SLOT,
    SLOT_DESCRIPTOR_RESERVATION,
};
use codex_capture_owner::observer::{
    DenialCategory, ResourceTag, MAX_AGGREGATE_LEAF_BYTES, MAX_FILE_BYTES,
    MAX_PROJECTED_FRAGMENT_BYTES, RUNNING_BUILD_REPORT_HARNESS_EVENT_SH,
    RUNNING_BUILD_SESSION_METADATA_PY,
};
use codex_capture_owner::pool::{CustodyPool, OwnedChild, MAX_SLOTS, STARTUP_BUDGET};

fn fd_table_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn orkworksd_bin() -> &'static Path {
    static WARMED: OnceLock<()> = OnceLock::new();
    let bin = Path::new(env!("CARGO_BIN_EXE_orkworksd"));
    WARMED.get_or_init(|| {
        let _ = Command::new(bin)
            .arg("--codex-custody-worker")
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    });
    bin
}

fn canonical_posix_fragment() -> &'static str {
    static CANONICAL: OnceLock<String> = OnceLock::new();
    CANONICAL.get_or_init(|| {
        let vectors: serde_json::Value = serde_json::from_str(include_str!(
            "../src/harness/integrations/codex_fragment_vectors.json"
        ))
        .unwrap();
        vectors["posix"]["canonical"].as_str().unwrap().to_string()
    })
}

fn carrier_with_unrelated_user_hooks(secret_token: &str) -> String {
    let mut doc: serde_json::Value = serde_json::from_str(canonical_posix_fragment()).unwrap();
    doc["hooks"]["Stop"].as_array_mut().unwrap().insert(
        0,
        serde_json::json!({
            "hooks": [{
                "type": "command",
                "command": format!("echo {secret_token}")
            }]
        }),
    );
    doc["userOnlySetting"] = serde_json::json!(secret_token);
    serde_json::to_string_pretty(&doc).unwrap()
}

struct FiveResourceFixture {
    base: PathBuf,
    workspace: PathBuf,
    home: PathBuf,
    packaged: PathBuf,
}

impl FiveResourceFixture {
    fn create(label: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "orkworks-five-resource-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        let workspace = base.join("workspace");
        let home = base.join("home");
        let packaged = base.join("packaged");
        fs::create_dir_all(workspace.join(".codex")).unwrap();
        fs::create_dir_all(home.join(".orkworks/hook-scripts")).unwrap();
        fs::create_dir_all(&packaged).unwrap();

        fs::write(
            workspace.join(".codex/hooks.json"),
            carrier_with_unrelated_user_hooks("SECRET-USER-HOOK-TOKEN-NEVER-LEAK"),
        )
        .unwrap();
        fs::write(
            home.join(".orkworks/hook-scripts/session-metadata.py"),
            RUNNING_BUILD_SESSION_METADATA_PY,
        )
        .unwrap();
        fs::write(
            home.join(".orkworks/hook-scripts/report-harness-event.sh"),
            RUNNING_BUILD_REPORT_HARNESS_EVENT_SH,
        )
        .unwrap();
        fs::write(
            packaged.join("session-metadata.py"),
            RUNNING_BUILD_SESSION_METADATA_PY,
        )
        .unwrap();
        fs::write(
            packaged.join("report-harness-event.sh"),
            RUNNING_BUILD_REPORT_HARNESS_EVENT_SH,
        )
        .unwrap();

        Self {
            base,
            workspace,
            home,
            packaged,
        }
    }

    fn bind(
        &self,
        pool: &mut LeasePool,
        ttl: Duration,
        op_deadline: Duration,
    ) -> Result<
        (
            codex_capture_owner::lease::LeaseHandle,
            codex_capture_owner::lease::FiveResourceObservation,
        ),
        LeaseError,
    > {
        pool.bind_and_observe_five_resources(
            &self.workspace,
            &self.home,
            &self.packaged,
            ttl,
            op_deadline,
        )
    }

    fn hooks_path(&self) -> PathBuf {
        self.workspace.join(".codex/hooks.json")
    }

    fn installed_meta_path(&self) -> PathBuf {
        self.home.join(".orkworks/hook-scripts/session-metadata.py")
    }

    fn installed_rep_path(&self) -> PathBuf {
        self.home
            .join(".orkworks/hook-scripts/report-harness-event.sh")
    }

    fn source_meta_path(&self) -> PathBuf {
        self.packaged.join("session-metadata.py")
    }

    fn source_rep_path(&self) -> PathBuf {
        self.packaged.join("report-harness-event.sh")
    }

    fn harnesses_path(&self) -> PathBuf {
        self.home.join(".orkworks/harnesses.json")
    }
}

impl Drop for FiveResourceFixture {
    fn drop(&mut self) {
        // Restore permissions on any chmod(0o000) negative test paths before cleanup.
        let _ = fs::set_permissions(&self.home, fs::Permissions::from_mode(0o755));
        let _ = fs::set_permissions(
            self.home.join(".orkworks"),
            fs::Permissions::from_mode(0o755),
        );
        let _ = fs::set_permissions(
            self.home.join(".orkworks/hook-scripts"),
            fs::Permissions::from_mode(0o755),
        );
        let _ = fs::set_permissions(
            self.workspace.join(".codex"),
            fs::Permissions::from_mode(0o755),
        );
        let _ = fs::set_permissions(self.hooks_path(), fs::Permissions::from_mode(0o644));
        let _ = fs::set_permissions(self.installed_rep_path(), fs::Permissions::from_mode(0o644));
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn process_open_fds(pid: i32) -> io::Result<Vec<RawFd>> {
    // SAFETY: proc_pidinfo with null buffer queries required byte length.
    let bytes_needed =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
    if bytes_needed <= 0 {
        return Err(io::Error::last_os_error());
    }
    let entry_size = std::mem::size_of::<libc::proc_fdinfo>();
    let capacity = (bytes_needed as usize / entry_size).saturating_add(16);
    let mut entries = vec![
        libc::proc_fdinfo {
            proc_fd: 0,
            proc_fdtype: 0,
        };
        capacity
    ];
    let buf_bytes = (entries.len() * entry_size) as libc::c_int;
    // SAFETY: entries is valid writable storage of `buf_bytes`.
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDLISTFDS,
            0,
            entries.as_mut_ptr().cast(),
            buf_bytes,
        )
    };
    if written <= 0 {
        return Err(io::Error::last_os_error());
    }
    let count = (written as usize) / entry_size;
    let mut fds: Vec<RawFd> = entries[..count].iter().map(|e| e.proc_fd).collect();
    fds.sort_unstable();
    Ok(fds)
}

#[repr(C)]
struct ProcFileInfo {
    fi_openflags: u32,
    fi_status: u32,
    fi_offset: libc::off_t,
    fi_type: i32,
    fi_guardflags: u32,
}

#[repr(C)]
struct VnodeFdInfo {
    pfi: ProcFileInfo,
    pvi: libc::vnode_info,
}

const PROC_PIDFDVNODEINFO: libc::c_int = 1;

fn process_has_inode(pid: i32, target_dev: u64, target_ino: u64) -> bool {
    let Ok(fds) = process_open_fds(pid) else {
        return false;
    };
    for fd in fds {
        let mut info = std::mem::MaybeUninit::<VnodeFdInfo>::zeroed();
        // SAFETY: proc_pidfdinfo writes a vnode_fdinfo for vnode descriptors.
        let ret = unsafe {
            libc::proc_pidfdinfo(
                pid,
                fd,
                PROC_PIDFDVNODEINFO,
                info.as_mut_ptr().cast(),
                std::mem::size_of::<VnodeFdInfo>() as libc::c_int,
            )
        };
        if ret == std::mem::size_of::<VnodeFdInfo>() as libc::c_int {
            // SAFETY: proc_pidfdinfo populated the full VnodeFdInfo struct.
            let info = unsafe { info.assume_init() };
            let st = info.pvi.vi_stat;
            if st.vst_dev as u64 == target_dev && st.vst_ino == target_ino {
                return true;
            }
        }
    }
    false
}

fn child_process_count(pid: i32) -> i32 {
    let mut buf = [0i32; 16];
    // SAFETY: proc_listchildpids writes at most buf size bytes of PIDs.
    unsafe {
        libc::proc_listchildpids(
            pid,
            buf.as_mut_ptr().cast(),
            std::mem::size_of_val(&buf) as libc::c_int,
        )
    }
}

fn path_identity(path: &Path) -> RootIdentity {
    let meta = fs::symlink_metadata(path).unwrap();
    RootIdentity {
        dev: meta.dev(),
        ino: meta.ino(),
    }
}

fn mkfifo_at(path: &Path) {
    let c = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: valid NUL-terminated path for mkfifo.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
}

fn sample_five_records() -> Vec<ObservedResourceRecord> {
    vec![
        ObservedResourceRecord {
            tag: ResourceTag::CodexHookFragment,
            dev: 1,
            ino: 101,
            bytes: canonical_posix_fragment().as_bytes().to_vec(),
        },
        ObservedResourceRecord {
            tag: ResourceTag::InstalledMetadataHelper,
            dev: 1,
            ino: 102,
            bytes: RUNNING_BUILD_SESSION_METADATA_PY.to_vec(),
        },
        ObservedResourceRecord {
            tag: ResourceTag::InstalledReporter,
            dev: 1,
            ino: 103,
            bytes: RUNNING_BUILD_REPORT_HARNESS_EVENT_SH.to_vec(),
        },
        ObservedResourceRecord {
            tag: ResourceTag::SourceMetadataHelper,
            dev: 1,
            ino: 104,
            bytes: RUNNING_BUILD_SESSION_METADATA_PY.to_vec(),
        },
        ObservedResourceRecord {
            tag: ResourceTag::SourceReporter,
            dev: 1,
            ino: 105,
            bytes: RUNNING_BUILD_REPORT_HARNESS_EVENT_SH.to_vec(),
        },
    ]
}

#[test]
fn five_resource_wire_codec_round_trips_and_rejects_malformed_frames() {
    assert_eq!(SLOT_DESCRIPTOR_RESERVATION, 18);
    assert_eq!(CONTROLLER_DESCRIPTORS_PER_SLOT, 4);
    assert_eq!(MAX_RESOURCE_DESCRIPTORS_PER_SLOT, 14);
    assert_eq!(GLOBAL_DESCRIPTOR_CAP, 256);

    let lease_id = [0x42u8; 16];
    let roots = [
        RootIdentity { dev: 1, ino: 10 },
        RootIdentity { dev: 1, ino: 20 },
        RootIdentity { dev: 1, ino: 30 },
    ];
    let req = ControlFrame::BindAndObserveFive {
        lease_id,
        lease_seq: 7,
        op_seq: 1,
        ttl_ms: 30_000,
    };
    let req_wire = framing::encode_control_frame(&req);
    assert_eq!(framing::decode_wire_frame(&req_wire).unwrap(), req);

    let observed = ControlFrame::FiveObserved {
        lease_id,
        lease_seq: 7,
        op_seq: 1,
        status: BindStatus::Observed,
        denial: DenialCategory::None,
        root_identities: roots,
        absence_ancestor: Some(RootIdentity { dev: 1, ino: 40 }),
        resources: sample_five_records(),
    };
    let obs_wire = framing::encode_control_frame(&observed);
    assert_eq!(framing::decode_wire_frame(&obs_wire).unwrap(), observed);

    let denied = ControlFrame::FiveObserved {
        lease_id,
        lease_seq: 7,
        op_seq: 1,
        status: BindStatus::Rejected,
        denial: DenialCategory::MissingCarrier,
        root_identities: roots,
        absence_ancestor: None,
        resources: Vec::new(),
    };
    let denied_wire = framing::encode_control_frame(&denied);
    assert_eq!(framing::decode_wire_frame(&denied_wire).unwrap(), denied);

    // 1. Trailing bytes on Observed or Denied rejected.
    let mut trailing = obs_wire.clone();
    trailing.push(0xFF);
    assert!(framing::decode_wire_frame(&trailing).is_err());
    let mut denied_extra = denied_wire.clone();
    let new_len = ((denied_extra.len() - 10 + 1) as u32).to_be_bytes();
    denied_extra[6..10].copy_from_slice(&new_len);
    denied_extra.push(0x00);
    assert!(framing::decode_wire_frame(&denied_extra).is_err());

    // 2. Observed with non-zero denial rejected.
    let bad_obs_denial = framing::encode_control_frame(&ControlFrame::FiveObserved {
        lease_id,
        lease_seq: 7,
        op_seq: 1,
        status: BindStatus::Observed,
        denial: DenialCategory::SymlinkRejected,
        root_identities: roots,
        absence_ancestor: Some(RootIdentity { dev: 1, ino: 40 }),
        resources: sample_five_records(),
    });
    assert!(framing::decode_wire_frame(&bad_obs_denial).is_err());

    // 3. Denied with denial == None (0) or unknown denial code (99) rejected.
    let bad_denied_none = framing::encode_control_frame(&ControlFrame::FiveObserved {
        lease_id,
        lease_seq: 7,
        op_seq: 1,
        status: BindStatus::Rejected,
        denial: DenialCategory::None,
        root_identities: roots,
        absence_ancestor: None,
        resources: Vec::new(),
    });
    assert!(framing::decode_wire_frame(&bad_denied_none).is_err());
    let mut unknown_denial = denied_wire.clone();
    unknown_denial[10 + 33] = 99;
    assert!(framing::decode_wire_frame(&unknown_denial).is_err());

    // 4. Bad tag order and duplicate tag rejected.
    let mut swapped = sample_five_records();
    swapped.swap(1, 2);
    let swapped_wire = framing::encode_control_frame(&ControlFrame::FiveObserved {
        lease_id,
        lease_seq: 7,
        op_seq: 1,
        status: BindStatus::Observed,
        denial: DenialCategory::None,
        root_identities: roots,
        absence_ancestor: Some(RootIdentity { dev: 1, ino: 40 }),
        resources: swapped,
    });
    assert!(framing::decode_wire_frame(&swapped_wire).is_err());

    let mut dup_tag = sample_five_records();
    dup_tag[1].tag = ResourceTag::CodexHookFragment;
    let dup_wire = framing::encode_control_frame(&ControlFrame::FiveObserved {
        lease_id,
        lease_seq: 7,
        op_seq: 1,
        status: BindStatus::Observed,
        denial: DenialCategory::None,
        root_identities: roots,
        absence_ancestor: Some(RootIdentity { dev: 1, ino: 40 }),
        resources: dup_tag,
    });
    assert!(framing::decode_wire_frame(&dup_wire).is_err());

    // 5. > 16 KiB projected fragment rejected.
    let mut big_frag = sample_five_records();
    big_frag[0].bytes = vec![b'x'; MAX_PROJECTED_FRAGMENT_BYTES + 1];
    let big_frag_wire = framing::encode_control_frame(&ControlFrame::FiveObserved {
        lease_id,
        lease_seq: 7,
        op_seq: 1,
        status: BindStatus::Observed,
        denial: DenialCategory::None,
        root_identities: roots,
        absence_ancestor: Some(RootIdentity { dev: 1, ino: 40 }),
        resources: big_frag,
    });
    assert!(framing::decode_wire_frame(&big_frag_wire).is_err());

    // 6. > 256 KiB single file rejected.
    let mut big_file = sample_five_records();
    big_file[1].bytes = vec![b'a'; MAX_FILE_BYTES + 1];
    let big_file_wire = framing::encode_control_frame(&ControlFrame::FiveObserved {
        lease_id,
        lease_seq: 7,
        op_seq: 1,
        status: BindStatus::Observed,
        denial: DenialCategory::None,
        root_identities: roots,
        absence_ancestor: Some(RootIdentity { dev: 1, ino: 40 }),
        resources: big_file,
    });
    assert!(framing::decode_wire_frame(&big_file_wire).is_err());

    // 7. > 512 KiB aggregate across valid <= 256 KiB files rejected.
    let mut big_agg = sample_five_records();
    big_agg[0].bytes = vec![b'f'; 100];
    big_agg[1].bytes = vec![b'a'; 200 * 1024];
    big_agg[2].bytes = vec![b'b'; 200 * 1024];
    big_agg[3].bytes = vec![b'c'; 200 * 1024];
    big_agg[4].bytes = vec![b'd'; 1024];
    assert!(big_agg.iter().map(|r| r.bytes.len()).sum::<usize>() > MAX_AGGREGATE_LEAF_BYTES);
    let big_agg_wire = framing::encode_control_frame(&ControlFrame::FiveObserved {
        lease_id,
        lease_seq: 7,
        op_seq: 1,
        status: BindStatus::Observed,
        denial: DenialCategory::None,
        root_identities: roots,
        absence_ancestor: Some(RootIdentity { dev: 1, ino: 40 }),
        resources: big_agg,
    });
    assert!(framing::decode_wire_frame(&big_agg_wire).is_err());

    // 8. > MAX_PAYLOAD_BYTES (1 MiB) header rejected.
    let mut huge_header = obs_wire[..10].to_vec();
    huge_header[6..10].copy_from_slice(&((MAX_PAYLOAD_BYTES + 1) as u32).to_be_bytes());
    assert!(framing::decode_wire_frame(&huge_header).is_err());

    // 9. Empty Tag 0 (byte_len == 0), unknown resource tag (5), and truncated record bytes rejected.
    let mut empty_frag = sample_five_records();
    empty_frag[0].bytes.clear();
    let empty_frag_wire = framing::encode_control_frame(&ControlFrame::FiveObserved {
        lease_id,
        lease_seq: 7,
        op_seq: 1,
        status: BindStatus::Observed,
        denial: DenialCategory::None,
        root_identities: roots,
        absence_ancestor: Some(RootIdentity { dev: 1, ino: 40 }),
        resources: empty_frag,
    });
    assert!(framing::decode_wire_frame(&empty_frag_wire).is_err());

    let mut unknown_tag_wire = obs_wire.clone();
    // Header (10) + base (82) + absence_ancestor (16) = 108 is Tag 0 byte.
    unknown_tag_wire[108] = 5;
    assert!(framing::decode_wire_frame(&unknown_tag_wire).is_err());

    let mut truncated_record = obs_wire[..obs_wire.len() - 4].to_vec();
    let trunc_payload_len = ((truncated_record.len() - 10) as u32).to_be_bytes();
    truncated_record[6..10].copy_from_slice(&trunc_payload_len);
    assert!(framing::decode_wire_frame(&truncated_record).is_err());
}

#[test]
fn positive_five_resource_bind_revalidate_release_and_reuse_against_real_worker() {
    let _guard = fd_table_lock().lock().unwrap_or_else(|e| e.into_inner());
    let bin = orkworksd_bin();
    let fixture = FiveResourceFixture::create("positive");

    let mut pool =
        LeasePool::start_for_executable(bin, codex_capture_owner::build_identity(), STARTUP_BUDGET);
    assert_eq!(pool.accounting().idle, MAX_SLOTS);
    assert_eq!(pool.accounting().controller_fds, 16);

    let (handle1, obs1) = fixture
        .bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE)
        .expect("five-resource bind must succeed");
    assert_eq!(handle1.lease_seq(), 1);
    assert!(pool.is_handle_usable(&handle1));

    // Verify exact 5 leaf bytes & absence ancestor, and zero unrelated user secret leakage.
    assert_eq!(
        obs1.absence_ancestor(),
        path_identity(&fixture.home.join(".orkworks"))
    );
    assert_eq!(
        obs1.leaf_bytes(ResourceTag::CodexHookFragment),
        canonical_posix_fragment().as_bytes()
    );
    assert_eq!(
        obs1.leaf_bytes(ResourceTag::InstalledMetadataHelper),
        RUNNING_BUILD_SESSION_METADATA_PY
    );
    assert_eq!(
        obs1.leaf_bytes(ResourceTag::InstalledReporter),
        RUNNING_BUILD_REPORT_HARNESS_EVENT_SH
    );
    assert_eq!(
        obs1.leaf_bytes(ResourceTag::SourceMetadataHelper),
        RUNNING_BUILD_SESSION_METADATA_PY
    );
    assert_eq!(
        obs1.leaf_bytes(ResourceTag::SourceReporter),
        RUNNING_BUILD_REPORT_HARNESS_EVENT_SH
    );
    for tag in ResourceTag::ALL {
        let leaf = String::from_utf8_lossy(obs1.leaf_bytes(tag));
        assert!(
            !leaf.contains("SECRET-USER-HOOK-TOKEN-NEVER-LEAK"),
            "unrelated user carrier secret must never appear in {}",
            tag.leaf_id()
        );
    }
    let _digests = obs1.into_digests();

    // Ledger accounting: 16 controller + 12 steady-state resource = 28 total.
    let acct = pool.accounting();
    assert_eq!(acct.bound, 1);
    assert_eq!(acct.idle, 3);
    assert_eq!(acct.resource_fds, 12);
    assert_eq!(acct.total_fds, 28);

    // Worker must hold exact 14 FDs (5 baseline + 3 roots + 1 .orkworks + 5 regular files)
    // and zero child processes.
    let worker_pid = handle1.worker_pid() as i32;
    assert_eq!(process_open_fds(worker_pid).unwrap().len(), 14);
    assert_eq!(child_process_count(worker_pid), 0);

    // Positive controls: parent holds all 3 root dir inodes; worker holds all 3 roots +
    // `.orkworks` + all 5 regular resource file inodes.
    let parent_pid = std::process::id() as i32;
    let root_paths = [&fixture.workspace, &fixture.home, &fixture.packaged];
    for path in root_paths {
        let id = path_identity(path);
        assert!(
            process_has_inode(parent_pid, id.dev, id.ino),
            "positive control: parent must hold root inode for {}",
            path.display()
        );
        assert!(
            process_has_inode(worker_pid, id.dev, id.ino),
            "positive control: worker must hold root inode for {}",
            path.display()
        );
    }
    let worker_retained_paths = [
        fixture.home.join(".orkworks"),
        fixture.hooks_path(),
        fixture.installed_meta_path(),
        fixture.installed_rep_path(),
        fixture.source_meta_path(),
        fixture.source_rep_path(),
    ];
    for path in &worker_retained_paths {
        let id = path_identity(path);
        assert!(
            process_has_inode(worker_pid, id.dev, id.ino),
            "positive control: worker must hold retained inode for {}",
            path.display()
        );
    }

    // Negative controls: parent must NEVER hold any of the 5 resource file inodes or intermediate dirs.
    for path in [
        fixture.hooks_path(),
        fixture.installed_meta_path(),
        fixture.installed_rep_path(),
        fixture.source_meta_path(),
        fixture.source_rep_path(),
        fixture.workspace.join(".codex"),
        fixture.home.join(".orkworks"),
        fixture.home.join(".orkworks/hook-scripts"),
    ] {
        let id = path_identity(&path);
        assert!(
            !process_has_inode(parent_pid, id.dev, id.ino),
            "parent must never retain resource/intermediate inode for {}",
            path.display()
        );
    }

    // Revalidate returns Fresh without extending expiry and resets ledger back to 12.
    let original_expiry = handle1.expires_at();
    assert_eq!(
        pool.revalidate(&handle1, DEFAULT_OP_DEADLINE),
        Ok(RevalidateOutcome::Fresh)
    );
    assert_eq!(handle1.expires_at(), original_expiry);
    assert_eq!(pool.accounting().resource_fds, 12);
    assert_eq!(process_open_fds(worker_pid).unwrap().len(), 14);

    // Release closes all 9 worker FDs back to exact 5 baseline FDs before ReleaseAck,
    // and parent drops all 3 LeaseRoots.
    pool.release(handle1, DEFAULT_OP_DEADLINE).unwrap();
    assert_eq!(process_open_fds(worker_pid).unwrap().len(), 5);
    assert_eq!(pool.accounting().idle, 4);
    assert_eq!(pool.accounting().resource_fds, 0);
    for path in root_paths {
        let id = path_identity(path);
        assert!(!process_has_inode(parent_pid, id.dev, id.ino));
        assert!(!process_has_inode(worker_pid, id.dev, id.ino));
    }
    for path in &worker_retained_paths {
        let id = path_identity(path);
        assert!(!process_has_inode(worker_pid, id.dev, id.ino));
    }

    // Reuse the exact same worker PID cleanly for lease_seq = 2.
    let (handle2, _obs2) = fixture
        .bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE)
        .unwrap();
    assert_eq!(handle2.worker_pid() as i32, worker_pid);
    assert_eq!(handle2.lease_seq(), 2);
    pool.release(handle2, DEFAULT_OP_DEADLINE).unwrap();

    let report = pool.shutdown(Duration::from_secs(2));
    assert_eq!(report.cleanup_unconfirmed, 0);
}

#[test]
fn no_follow_symlinks_hard_links_non_regular_and_unreadable_paths_all_deny() {
    let _guard = fd_table_lock().lock().unwrap_or_else(|e| e.into_inner());
    let bin = orkworksd_bin();
    let mut pool =
        LeasePool::start_for_executable(bin, codex_capture_owner::build_identity(), STARTUP_BUDGET);
    let slot0_pid = pool.slot_pid(0).unwrap() as i32;

    // 1. Symlink at every intermediate dir and every leaf file -> SymlinkRejected.
    let symlink_targets: [&str; 8] = [
        "dir:.codex",
        "dir:.orkworks",
        "dir:hook-scripts",
        "file:hooks",
        "file:inst-meta",
        "file:inst-rep",
        "file:src-meta",
        "file:src-rep",
    ];
    for case in symlink_targets {
        let f = FiveResourceFixture::create(case);
        let decoy_dir = f.base.join("decoy-dir");
        fs::create_dir_all(&decoy_dir).unwrap();
        let decoy_file = f.base.join("decoy-file");
        fs::write(&decoy_file, b"decoy").unwrap();
        match case {
            "dir:.codex" => {
                fs::remove_dir_all(f.workspace.join(".codex")).unwrap();
                symlink(&decoy_dir, f.workspace.join(".codex")).unwrap();
            }
            "dir:.orkworks" => {
                fs::remove_dir_all(f.home.join(".orkworks")).unwrap();
                symlink(&decoy_dir, f.home.join(".orkworks")).unwrap();
            }
            "dir:hook-scripts" => {
                fs::remove_dir_all(f.home.join(".orkworks/hook-scripts")).unwrap();
                symlink(&decoy_dir, f.home.join(".orkworks/hook-scripts")).unwrap();
            }
            "file:hooks" => {
                fs::remove_file(f.hooks_path()).unwrap();
                symlink(&decoy_file, f.hooks_path()).unwrap();
            }
            "file:inst-meta" => {
                fs::remove_file(f.installed_meta_path()).unwrap();
                symlink(&decoy_file, f.installed_meta_path()).unwrap();
            }
            "file:inst-rep" => {
                fs::remove_file(f.installed_rep_path()).unwrap();
                symlink(&decoy_file, f.installed_rep_path()).unwrap();
            }
            "file:src-meta" => {
                fs::remove_file(f.source_meta_path()).unwrap();
                symlink(&decoy_file, f.source_meta_path()).unwrap();
            }
            "file:src-rep" => {
                fs::remove_file(f.source_rep_path()).unwrap();
                symlink(&decoy_file, f.source_rep_path()).unwrap();
            }
            _ => unreachable!(),
        }
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(
                DenialCategory::SymlinkRejected
            )),
            "symlink case {case} must deny with SymlinkRejected"
        );
        assert_eq!(process_open_fds(slot0_pid).unwrap().len(), 5);
        assert_eq!(pool.accounting().idle, MAX_SLOTS);
    }

    // 2. Hard-link (st_nlink == 2) on every leaf file -> HardLinkRejected.
    for case in ["hooks", "inst-meta", "inst-rep", "src-meta", "src-rep"] {
        let f = FiveResourceFixture::create(&format!("hardlink-{case}"));
        let target = match case {
            "hooks" => f.hooks_path(),
            "inst-meta" => f.installed_meta_path(),
            "inst-rep" => f.installed_rep_path(),
            "src-meta" => f.source_meta_path(),
            "src-rep" => f.source_rep_path(),
            _ => unreachable!(),
        };
        fs::hard_link(&target, f.base.join("extra-hard-link")).unwrap();
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(
                DenialCategory::HardLinkRejected
            )),
            "hard-link case {case} must deny with HardLinkRejected"
        );
        assert_eq!(process_open_fds(slot0_pid).unwrap().len(), 5);
    }

    // 3. FIFO at leaf paths must NOT hang (O_NONBLOCK) and must deny NonRegularRejected.
    for case in ["fifo-hooks", "fifo-inst-rep"] {
        let f = FiveResourceFixture::create(case);
        let target = if case == "fifo-hooks" {
            f.hooks_path()
        } else {
            f.installed_rep_path()
        };
        fs::remove_file(&target).unwrap();
        mkfifo_at(&target);
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(
                DenialCategory::NonRegularRejected
            )),
            "FIFO case {case} must deny without blocking"
        );
        assert_eq!(process_open_fds(slot0_pid).unwrap().len(), 5);
    }

    // 4. Directory at a leaf path -> NonRegularRejected.
    {
        let f = FiveResourceFixture::create("dir-as-leaf");
        fs::remove_file(f.hooks_path()).unwrap();
        fs::create_dir(f.hooks_path()).unwrap();
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(
                DenialCategory::NonRegularRejected
            ))
        );
    }

    // 5. Unreadable (0o000) directory or file -> IoOrPermissionDenied (never treated as absence).
    {
        let f = FiveResourceFixture::create("chmod-file");
        fs::set_permissions(f.hooks_path(), fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(
                DenialCategory::IoOrPermissionDenied
            ))
        );
    }
    {
        let f = FiveResourceFixture::create("chmod-dir");
        fs::set_permissions(f.home.join(".orkworks"), fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(
                DenialCategory::IoOrPermissionDenied
            ))
        );
    }

    assert_eq!(pool.shutdown(Duration::from_secs(2)).cleanup_unconfirmed, 0);
}

#[test]
fn root_and_directory_aliasing_refusals() {
    let _guard = fd_table_lock().lock().unwrap_or_else(|e| e.into_inner());
    let bin = orkworksd_bin();
    let mut pool =
        LeasePool::start_for_executable(bin, codex_capture_owner::build_identity(), STARTUP_BUDGET);
    let f = FiveResourceFixture::create("aliasing");

    // 1. workspace == home
    assert_eq!(
        pool.bind_and_observe_five_resources(
            &f.home,
            &f.home,
            &f.packaged,
            DEFAULT_LEASE_TTL,
            DEFAULT_OP_DEADLINE,
        ),
        Err(LeaseError::ObservationDenied(DenialCategory::RootAliased))
    );
    // 2. packaged == workspace
    assert_eq!(
        pool.bind_and_observe_five_resources(
            &f.workspace,
            &f.home,
            &f.workspace,
            DEFAULT_LEASE_TTL,
            DEFAULT_OP_DEADLINE,
        ),
        Err(LeaseError::ObservationDenied(DenialCategory::RootAliased))
    );
    // 3. packaged == home
    assert_eq!(
        pool.bind_and_observe_five_resources(
            &f.workspace,
            &f.home,
            &f.home,
            DEFAULT_LEASE_TTL,
            DEFAULT_OP_DEADLINE,
        ),
        Err(LeaseError::ObservationDenied(DenialCategory::RootAliased))
    );
    // 4. packaged == home/.orkworks/hook-scripts
    assert_eq!(
        pool.bind_and_observe_five_resources(
            &f.workspace,
            &f.home,
            &f.home.join(".orkworks/hook-scripts"),
            DEFAULT_LEASE_TTL,
            DEFAULT_OP_DEADLINE,
        ),
        Err(LeaseError::ObservationDenied(DenialCategory::RootAliased))
    );
    // 5. workspace == home/.orkworks (with valid .codex/hooks.json nested inside .orkworks)
    fs::create_dir_all(f.home.join(".orkworks/.codex")).unwrap();
    fs::write(
        f.home.join(".orkworks/.codex/hooks.json"),
        canonical_posix_fragment(),
    )
    .unwrap();
    assert_eq!(
        pool.bind_and_observe_five_resources(
            &f.home.join(".orkworks"),
            &f.home,
            &f.packaged,
            DEFAULT_LEASE_TTL,
            DEFAULT_OP_DEADLINE,
        ),
        Err(LeaseError::ObservationDenied(DenialCategory::RootAliased))
    );

    assert_eq!(pool.accounting().idle, MAX_SLOTS);
    assert_eq!(pool.shutdown(Duration::from_secs(2)).cleanup_unconfirmed, 0);
}

#[test]
fn absence_witness_controls_and_post_bind_appearance_invalidation() {
    let _guard = fd_table_lock().lock().unwrap_or_else(|e| e.into_inner());
    let bin = orkworksd_bin();
    let mut pool =
        LeasePool::start_for_executable(bin, codex_capture_owner::build_identity(), STARTUP_BUDGET);

    // 1. Present empty `{}` harnesses.json -> AbsenceTargetPresent.
    {
        let f = FiveResourceFixture::create("harnesses-empty");
        fs::write(f.harnesses_path(), "{}").unwrap();
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(
                DenialCategory::AbsenceTargetPresent
            ))
        );
    }
    // 2. Directory at harnesses.json -> AbsenceTargetPresent.
    {
        let f = FiveResourceFixture::create("harnesses-dir");
        fs::create_dir(f.harnesses_path()).unwrap();
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(
                DenialCategory::AbsenceTargetPresent
            ))
        );
    }
    // 3. Dangling symlink at harnesses.json -> SymlinkRejected (never treated as absence).
    {
        let f = FiveResourceFixture::create("harnesses-dangling");
        symlink(f.base.join("does-not-exist"), f.harnesses_path()).unwrap();
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(
                DenialCategory::SymlinkRejected
            ))
        );
    }
    // 4. Missing `.orkworks` denies MissingAsset without creating `.orkworks`.
    {
        let f = FiveResourceFixture::create("missing-orkworks");
        fs::remove_dir_all(f.home.join(".orkworks")).unwrap();
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(DenialCategory::MissingAsset))
        );
        assert!(!f.home.join(".orkworks").exists());
    }
    // 5. Read-only (0o400, no search bit) `.orkworks` opens via O_DIRECTORY, then fails
    //    `fstatat("harnesses.json")` with EACCES -> AbsenceCheckFailed (never absence).
    {
        let f = FiveResourceFixture::create("unsearchable-orkworks");
        fs::set_permissions(f.home.join(".orkworks"), fs::Permissions::from_mode(0o400)).unwrap();
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(
                DenialCategory::AbsenceCheckFailed
            ))
        );
    }
    // 6. Creating harnesses.json after bind invalidates via Revalidate -> Changed,
    //    and deleting it again cannot resurrect the invalidated handle.
    {
        let f = FiveResourceFixture::create("harnesses-post-bind");
        let (handle, _obs) = f
            .bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE)
            .unwrap();
        fs::write(f.harnesses_path(), "{}").unwrap();
        assert_eq!(
            pool.revalidate(&handle, DEFAULT_OP_DEADLINE),
            Ok(RevalidateOutcome::Changed)
        );
        assert!(!pool.is_handle_usable(&handle));
        fs::remove_file(f.harnesses_path()).unwrap();
        assert_eq!(
            pool.revalidate(&handle, DEFAULT_OP_DEADLINE),
            Err(LeaseError::InvalidHandle)
        );
        assert_eq!(pool.accounting().idle, MAX_SLOTS);
    }

    assert_eq!(pool.shutdown(Duration::from_secs(2)).cleanup_unconfirmed, 0);
}

#[test]
fn projection_and_carrier_hygiene_denials() {
    let _guard = fd_table_lock().lock().unwrap_or_else(|e| e.into_inner());
    let bin = orkworksd_bin();
    let mut pool =
        LeasePool::start_for_executable(bin, codex_capture_owner::build_identity(), STARTUP_BUDGET);

    // 1. Missing hooks.json -> MissingCarrier.
    {
        let f = FiveResourceFixture::create("missing-carrier");
        fs::remove_file(f.hooks_path()).unwrap();
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(
                DenialCategory::MissingCarrier
            ))
        );
    }
    // 2. Valid JSON with zero OrkWorks entries -> MissingOwnedFragment (distinct from MissingCarrier).
    {
        let f = FiveResourceFixture::create("missing-fragment");
        fs::write(
            f.hooks_path(),
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"echo user-secret"}]}]}}"#,
        )
        .unwrap();
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(
                DenialCategory::MissingOwnedFragment
            ))
        );
    }
    // 3. Malformed JSON -> MalformedOrUnsupportedCarrier.
    {
        let f = FiveResourceFixture::create("malformed");
        fs::write(f.hooks_path(), "{not valid json with secret_key").unwrap();
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(
                DenialCategory::MalformedOrUnsupportedCarrier
            ))
        );
    }
    // 4. Partial 5-event bundle -> MalformedOrUnsupportedCarrier.
    {
        let f = FiveResourceFixture::create("partial-bundle");
        let mut doc: serde_json::Value = serde_json::from_str(canonical_posix_fragment()).unwrap();
        doc["hooks"].as_object_mut().unwrap().remove("Stop");
        fs::write(f.hooks_path(), serde_json::to_vec(&doc).unwrap()).unwrap();
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(
                DenialCategory::MalformedOrUnsupportedCarrier
            ))
        );
    }
    // 5. Customized matcher -> MalformedOrUnsupportedCarrier.
    {
        let f = FiveResourceFixture::create("custom-matcher");
        let mut doc: serde_json::Value = serde_json::from_str(canonical_posix_fragment()).unwrap();
        doc["hooks"]["SessionStart"][0]["matcher"] = serde_json::json!("resume");
        fs::write(f.hooks_path(), serde_json::to_vec(&doc).unwrap()).unwrap();
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(
                DenialCategory::MalformedOrUnsupportedCarrier
            ))
        );
    }
    // 6. Foreign namespace marker -> MalformedOrUnsupportedCarrier.
    {
        let f = FiveResourceFixture::create("foreign-marker");
        let mut doc: serde_json::Value = serde_json::from_str(canonical_posix_fragment()).unwrap();
        doc["extra"] = serde_json::json!("orkworks:harness-integration:v2:claude-code");
        fs::write(f.hooks_path(), serde_json::to_vec(&doc).unwrap()).unwrap();
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(
                DenialCategory::MalformedOrUnsupportedCarrier
            ))
        );
    }
    // 7. Oversized > 256 KiB carrier -> FileLimitExceeded.
    {
        let f = FiveResourceFixture::create("oversized-carrier");
        let padding = " ".repeat(MAX_FILE_BYTES + 64);
        fs::write(f.hooks_path(), format!("{padding}{{}}")).unwrap();
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(
                DenialCategory::FileLimitExceeded
            ))
        );
    }

    assert_eq!(pool.accounting().idle, MAX_SLOTS);
    assert_eq!(pool.shutdown(Duration::from_secs(2)).cleanup_unconfirmed, 0);
}

#[test]
fn source_byte_mismatches_and_post_bind_mutations_invalidate() {
    let _guard = fd_table_lock().lock().unwrap_or_else(|e| e.into_inner());
    let bin = orkworksd_bin();
    let mut pool =
        LeasePool::start_for_executable(bin, codex_capture_owner::build_identity(), STARTUP_BUDGET);

    // 1. Modified installed-* -> PairwiseByteMismatch.
    {
        let f = FiveResourceFixture::create("drift-installed");
        fs::write(f.installed_rep_path(), b"#!/bin/sh\necho drifted\n").unwrap();
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(
                DenialCategory::PairwiseByteMismatch
            ))
        );
    }
    // 2. Modified source-* -> SourceByteMismatch.
    {
        let f = FiveResourceFixture::create("drift-source");
        fs::write(f.source_meta_path(), b"# drifted source\n").unwrap();
        assert_eq!(
            f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
            Err(LeaseError::ObservationDenied(
                DenialCategory::SourceByteMismatch
            ))
        );
    }
    // 3. Unrelated user hook edit in hooks.json -> conservative Changed.
    {
        let f = FiveResourceFixture::create("edit-hooks-unrelated");
        let (handle, _obs) = f
            .bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE)
            .unwrap();
        fs::write(
            f.hooks_path(),
            carrier_with_unrelated_user_hooks("DIFFERENT-USER-SECRET-VALUE-LONGER"),
        )
        .unwrap();
        assert_eq!(
            pool.revalidate(&handle, DEFAULT_OP_DEADLINE),
            Ok(RevalidateOutcome::Changed)
        );
        assert!(!pool.is_handle_usable(&handle));
    }
    // 4. Atomic rename-replace of hooks.json with identical bytes -> inode change -> Changed.
    {
        let f = FiveResourceFixture::create("rename-hooks");
        let (handle, _obs) = f
            .bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE)
            .unwrap();
        let tmp = f.workspace.join(".codex/hooks.json.tmp");
        fs::write(
            &tmp,
            carrier_with_unrelated_user_hooks("SECRET-USER-HOOK-TOKEN-NEVER-LEAK"),
        )
        .unwrap();
        fs::rename(&tmp, f.hooks_path()).unwrap();
        assert_eq!(
            pool.revalidate(&handle, DEFAULT_OP_DEADLINE),
            Ok(RevalidateOutcome::Changed)
        );
    }
    // 5. In-place edit of installed and source scripts -> Changed.
    for target in ["inst-meta", "inst-rep", "src-meta", "src-rep"] {
        let f = FiveResourceFixture::create(&format!("mutate-{target}"));
        let (handle, _obs) = f
            .bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE)
            .unwrap();
        let path = match target {
            "inst-meta" => f.installed_meta_path(),
            "inst-rep" => f.installed_rep_path(),
            "src-meta" => f.source_meta_path(),
            "src-rep" => f.source_rep_path(),
            _ => unreachable!(),
        };
        fs::write(&path, b"mutated").unwrap();
        assert_eq!(
            pool.revalidate(&handle, DEFAULT_OP_DEADLINE),
            Ok(RevalidateOutcome::Changed),
            "mutation of {target} must invalidate"
        );
    }
    // 6. Directory swaps of `.codex`, `hook-scripts`, and `.orkworks` -> Changed.
    for dir_case in ["swap-codex", "swap-hook-scripts", "swap-orkworks"] {
        let f = FiveResourceFixture::create(dir_case);
        let (handle, _obs) = f
            .bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE)
            .unwrap();
        match dir_case {
            "swap-codex" => {
                fs::rename(f.workspace.join(".codex"), f.workspace.join(".codex-old")).unwrap();
                fs::create_dir(f.workspace.join(".codex")).unwrap();
                fs::write(
                    f.hooks_path(),
                    carrier_with_unrelated_user_hooks("SECRET-USER-HOOK-TOKEN-NEVER-LEAK"),
                )
                .unwrap();
            }
            "swap-hook-scripts" => {
                fs::rename(
                    f.home.join(".orkworks/hook-scripts"),
                    f.home.join(".orkworks/hook-scripts-old"),
                )
                .unwrap();
                fs::create_dir(f.home.join(".orkworks/hook-scripts")).unwrap();
                fs::write(f.installed_meta_path(), RUNNING_BUILD_SESSION_METADATA_PY).unwrap();
                fs::write(
                    f.installed_rep_path(),
                    RUNNING_BUILD_REPORT_HARNESS_EVENT_SH,
                )
                .unwrap();
            }
            "swap-orkworks" => {
                fs::rename(f.home.join(".orkworks"), f.home.join(".orkworks-old")).unwrap();
                fs::create_dir_all(f.home.join(".orkworks/hook-scripts")).unwrap();
                fs::write(f.installed_meta_path(), RUNNING_BUILD_SESSION_METADATA_PY).unwrap();
                fs::write(
                    f.installed_rep_path(),
                    RUNNING_BUILD_REPORT_HARNESS_EVENT_SH,
                )
                .unwrap();
            }
            _ => unreachable!(),
        }
        assert_eq!(
            pool.revalidate(&handle, DEFAULT_OP_DEADLINE),
            Ok(RevalidateOutcome::Changed),
            "directory swap {dir_case} must invalidate"
        );
    }

    assert_eq!(pool.accounting().idle, MAX_SLOTS);
    assert_eq!(pool.shutdown(Duration::from_secs(2)).cleanup_unconfirmed, 0);
}

#[test]
fn parent_quarantines_slot_on_tampered_or_aliased_five_observed_reply() {
    let _guard = fd_table_lock().lock().unwrap_or_else(|e| e.into_inner());
    let build = codex_capture_owner::build_identity();
    for mode in ["tampered-script", "aliased-file-inode"] {
        let f = FiveResourceFixture::create(&format!("synthetic-{mode}"));
        let expected_roots = [
            path_identity(&f.workspace),
            path_identity(&f.home),
            path_identity(&f.packaged),
        ];
        let peer_mode = mode;
        let (peer_tx, peer_rx) = std::sync::mpsc::channel();
        let custody = CustodyPool::start_with_slot_hook(
            build,
            Duration::from_secs(3),
            Duration::from_millis(250),
            move |slot, request_rx_fd, response_tx_fd| {
                if slot != 0 {
                    return Err(io::Error::other("unused test slot"));
                }
                // SAFETY: request_rx_fd and response_tx_fd are open during hook invocation.
                let dup_req = unsafe { libc::fcntl(request_rx_fd, libc::F_DUPFD_CLOEXEC, 3) };
                let dup_res = unsafe { libc::fcntl(response_tx_fd, libc::F_DUPFD_CLOEXEC, 3) };
                assert!(dup_req >= 3 && dup_res >= 3);
                // SAFETY: dup_req and dup_res are newly allocated FDs owned here.
                let req_stream = UnixStream::from(unsafe { OwnedFd::from_raw_fd(dup_req) });
                let res_fd = unsafe { OwnedFd::from_raw_fd(dup_res) };

                let child = Command::new("/bin/sleep")
                    .arg("30")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()?;
                let pid = child.id() as libc::pid_t;
                std::mem::forget(child);
                let owned_child = OwnedChild::try_from_pid(pid)?;

                let join = thread::spawn(move || {
                    let deadline = Instant::now() + Duration::from_secs(3);
                    let challenge =
                        framing::read_bootstrap_frame(req_stream.as_fd(), deadline).unwrap();
                    let mut ready = challenge;
                    ready[5] = 2;
                    framing::write_bootstrap_frame(res_fd.as_fd(), &ready, deadline).unwrap();

                    let Some((frame, received_fds)) =
                        framing::recv_request_frame_or_eof(req_stream.as_fd(), Some(deadline))
                            .unwrap()
                    else {
                        panic!("expected BindAndObserveFive");
                    };
                    assert_eq!(received_fds.len(), 3);
                    let ControlFrame::BindAndObserveFive {
                        lease_id,
                        lease_seq,
                        op_seq,
                        ..
                    } = frame
                    else {
                        panic!("unexpected frame");
                    };
                    let mut records = sample_five_records();
                    if peer_mode == "tampered-script" {
                        records[3].bytes = b"tampered-source-bytes".to_vec();
                        records[1].bytes = b"tampered-source-bytes".to_vec();
                    } else {
                        // Alias source-metadata-helper inode to installed-metadata-helper inode.
                        records[3].dev = records[1].dev;
                        records[3].ino = records[1].ino;
                    }
                    let reply = ControlFrame::FiveObserved {
                        lease_id,
                        lease_seq,
                        op_seq,
                        status: BindStatus::Observed,
                        denial: DenialCategory::None,
                        root_identities: expected_roots,
                        absence_ancestor: Some(RootIdentity { dev: 99, ino: 999 }),
                        resources: records,
                    };
                    framing::write_control_frame(res_fd.as_fd(), &reply, deadline).unwrap();
                    thread::sleep(Duration::from_millis(50));
                    drop(received_fds);
                });
                let _ = peer_tx.send(join);
                Ok(owned_child)
            },
        );
        let mut pool = LeasePool::from_custody_pool(custody);

        let err = f
            .bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE)
            .unwrap_err();
        assert_eq!(err, LeaseError::ProtocolViolation);
        // Slot must be permanently retired/quarantined (never returned to Idle or Bound),
        // and parent must have closed all 3 LeaseRoots descriptors. Join the in-process
        // synthetic peer thread first so its own received_fds copies are dropped.
        let acct = pool.accounting();
        assert_eq!(acct.idle, 0);
        assert_eq!(acct.bound, 0);
        assert_eq!(acct.retired + acct.cleanup_unconfirmed, MAX_SLOTS);
        peer_rx.recv().unwrap().join().unwrap();
        let parent_pid = std::process::id() as i32;
        for root in expected_roots {
            assert!(
                !process_has_inode(parent_pid, root.dev, root.ino),
                "parent must drop LeaseRoots on FiveObserved mismatch quarantine"
            );
        }
        assert_eq!(pool.shutdown(Duration::from_secs(2)).cleanup_unconfirmed, 0);
    }
}

#[test]
fn global_256_cap_denies_five_resource_bind_and_revalidate_cleanly() {
    let _guard = fd_table_lock().lock().unwrap_or_else(|e| e.into_inner());
    let bin = orkworksd_bin();
    let f = FiveResourceFixture::create("global-cap");
    let mut pool =
        LeasePool::start_for_executable(bin, codex_capture_owner::build_identity(), STARTUP_BUDGET);
    // 16 controller + 229 external = 245; +12 bind = 257 > 256 -> denied before opening roots.
    pool.set_external_fd_charge_for_test(229).unwrap();
    assert_eq!(
        f.bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE),
        Err(LeaseError::GlobalDescriptorCapExceeded)
    );
    assert_eq!(pool.accounting().resource_fds, 0);
    assert_eq!(pool.accounting().idle, MAX_SLOTS);

    // 16 controller + 228 external = 244; +12 bind = 256 exact -> succeeds!
    pool.set_external_fd_charge_for_test(228).unwrap();
    let (handle, _obs) = f
        .bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE)
        .unwrap();
    assert_eq!(pool.accounting().total_fds, 256);
    assert_eq!(pool.accounting().resource_fds, 12);

    // Revalidate needs +1 transient FD (256 + 1 = 257 > 256) -> denied without corrupting Bound(12).
    assert_eq!(
        pool.revalidate(&handle, DEFAULT_OP_DEADLINE),
        Err(LeaseError::GlobalDescriptorCapExceeded)
    );
    assert!(pool.is_handle_usable(&handle));
    assert_eq!(pool.accounting().bound, 1);
    assert_eq!(pool.accounting().resource_fds, 12);

    // Free 1 external FD (227) -> Revalidate succeeds (243 + 13 = 256) and resets back to 12.
    pool.set_external_fd_charge_for_test(227).unwrap();
    assert_eq!(
        pool.revalidate(&handle, DEFAULT_OP_DEADLINE),
        Ok(RevalidateOutcome::Fresh)
    );
    assert_eq!(pool.accounting().resource_fds, 12);
    pool.release(handle, DEFAULT_OP_DEADLINE).unwrap();
    assert_eq!(pool.shutdown(Duration::from_secs(2)).cleanup_unconfirmed, 0);
}

#[test]
fn sigstop_mid_bind_and_mid_revalidate_retain_exact_unconfirmed_charges_until_reap() {
    let _guard = fd_table_lock().lock().unwrap_or_else(|e| e.into_inner());
    let bin = orkworksd_bin();

    // Case 1: SIGSTOP before BindAndObserveFive -> timeout + zero-wait quarantine retains
    // 9 worker resource FDs (12 bind peak - 3 closed parent roots) until reconciled.
    {
        let f = FiveResourceFixture::create("sigstop-bind");
        let mut pool = LeasePool::start_for_executable(
            bin,
            codex_capture_owner::build_identity(),
            STARTUP_BUDGET,
        );
        pool.set_quarantine_cleanup_wait_for_test(Duration::ZERO);
        let pid0 = pool.slot_pid(0).unwrap() as i32;
        // SAFETY: sending SIGSTOP to our own test worker child.
        assert_eq!(unsafe { libc::kill(pid0, libc::SIGSTOP) }, 0);

        let err = f
            .bind(&mut pool, DEFAULT_LEASE_TTL, Duration::from_millis(120))
            .unwrap_err();
        assert_eq!(err, LeaseError::OperationTimedOut);
        let acct = pool.accounting();
        if acct.cleanup_unconfirmed == 1 {
            // 3 closed parent roots released from 12 -> 9 worker resource FDs retained.
            assert_eq!(acct.resource_fds, 9);
            assert_eq!(acct.controller_fds, 16);
        } else {
            // If SIGKILL reaped immediately on fast host, slot must already be Retired with 0 FDs.
            assert_eq!(acct.retired, 1);
            assert_eq!(acct.resource_fds, 0);
            assert_eq!(acct.controller_fds, 12);
        }
        // Poll reconcile until reaped.
        let start = std::time::Instant::now();
        while pool.accounting().cleanup_unconfirmed > 0 && start.elapsed() < Duration::from_secs(2)
        {
            pool.reconcile_unconfirmed();
            thread::sleep(Duration::from_millis(10));
        }
        let final_acct = pool.accounting();
        assert_eq!(final_acct.cleanup_unconfirmed, 0);
        assert_eq!(final_acct.retired, 1);
        assert_eq!(final_acct.idle, 3);
        assert_eq!(final_acct.resource_fds, 0);
        assert_eq!(final_acct.controller_fds, 12);
        assert_eq!(pool.shutdown(Duration::from_secs(2)).cleanup_unconfirmed, 0);
    }

    // Case 2: SIGSTOP before Revalidate -> timeout + zero-wait quarantine retains
    // 10 worker resource FDs (13 revalidate peak - 3 closed parent roots) until reconciled.
    {
        let f = FiveResourceFixture::create("sigstop-revalidate");
        let mut pool = LeasePool::start_for_executable(
            bin,
            codex_capture_owner::build_identity(),
            STARTUP_BUDGET,
        );
        pool.set_quarantine_cleanup_wait_for_test(Duration::ZERO);
        let (handle, _obs) = f
            .bind(&mut pool, DEFAULT_LEASE_TTL, DEFAULT_OP_DEADLINE)
            .unwrap();
        let pid0 = handle.worker_pid() as i32;
        // SAFETY: sending SIGSTOP to our own test worker child.
        assert_eq!(unsafe { libc::kill(pid0, libc::SIGSTOP) }, 0);

        let err = pool
            .revalidate(&handle, Duration::from_millis(120))
            .unwrap_err();
        assert_eq!(err, LeaseError::OperationTimedOut);
        assert!(!pool.is_handle_usable(&handle));
        let acct = pool.accounting();
        if acct.cleanup_unconfirmed == 1 {
            // 3 closed parent roots released from 13 -> 10 worker resource FDs retained.
            assert_eq!(acct.resource_fds, 10);
            assert_eq!(acct.controller_fds, 16);
        } else {
            assert_eq!(acct.retired, 1);
            assert_eq!(acct.resource_fds, 0);
            assert_eq!(acct.controller_fds, 12);
        }
        let start = std::time::Instant::now();
        while pool.accounting().cleanup_unconfirmed > 0 && start.elapsed() < Duration::from_secs(2)
        {
            pool.reconcile_unconfirmed();
            thread::sleep(Duration::from_millis(10));
        }
        let final_acct = pool.accounting();
        assert_eq!(final_acct.cleanup_unconfirmed, 0);
        assert_eq!(final_acct.retired, 1);
        assert_eq!(final_acct.idle, 3);
        assert_eq!(final_acct.resource_fds, 0);
        assert_eq!(final_acct.controller_fds, 12);
        assert_eq!(pool.shutdown(Duration::from_secs(2)).cleanup_unconfirmed, 0);
    }
}
