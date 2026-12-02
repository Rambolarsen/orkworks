//! Native Authenticode qualification while the exact file is held.
use super::*;
use std::ffi::c_void;
use windows_sys::core::{BOOL, GUID};
use windows_sys::Win32::Foundation::{HANDLE, HWND, INVALID_HANDLE_VALUE};

// SDK wintrust.h/wincrypt.h; data and file info match the complete x64
// WINTRUST_DATA and WINTRUST_FILE_INFO layout. The provider certificate prefix
// contains its documented cbStruct and certificate context pointer.
#[repr(C)]
struct TrustFile {
    size: u32,
    path: *const u16,
    file: HANDLE,
    known_subject: *mut GUID,
}
#[repr(C)]
struct TrustData {
    size: u32,
    policy_callback: *mut c_void,
    sip_client: *mut c_void,
    ui_choice: u32,
    revocation_checks: u32,
    union_choice: u32,
    file_info: *mut TrustFile,
    state_action: u32,
    state: HANDLE,
    url_reference: *mut u16,
    provider_flags: u32,
    ui_context: u32,
    signature_settings: *mut c_void,
}
#[repr(C)]
struct ProviderCertificatePrefix {
    size: u32,
    certificate: *const c_void,
}

#[link(name = "wintrust")]
unsafe extern "system" {
    fn WinVerifyTrust(hwnd: HWND, action: *mut GUID, data: *mut c_void) -> i32;
    fn WTHelperProvDataFromStateData(data: HANDLE) -> *mut c_void;
    fn WTHelperGetProvSignerFromChain(
        data: *mut c_void,
        signer: u32,
        countersigner: BOOL,
        counter: u32,
    ) -> *mut c_void;
    fn WTHelperGetProvCertFromChain(
        signer: *mut c_void,
        cert: u32,
    ) -> *mut ProviderCertificatePrefix;
}
#[link(name = "crypt32")]
unsafe extern "system" {
    fn CertGetCertificateContextProperty(
        cert: *const c_void,
        property: u32,
        data: *mut c_void,
        len: *mut u32,
    ) -> BOOL;
}

const GENERIC_VERIFY_V2: GUID = GUID::from_u128(0x00aac56b_cd44_11d0_8cc2_00c04fc295ee);
const WTD_UI_NONE: u32 = 2;
const WTD_REVOKE_WHOLECHAIN: u32 = 1;
const WTD_CHOICE_FILE: u32 = 1;
const WTD_STATEACTION_VERIFY: u32 = 1;
const WTD_STATEACTION_CLOSE: u32 = 2;
const WTD_CACHE_ONLY_URL_RETRIEVAL: u32 = 0x1000;
const WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT: u32 = 0x80;
const CERT_SHA1_HASH_PROP_ID: u32 = 3;

struct TrustState<'a> {
    data: TrustData,
    action: GUID,
    _file_info: std::marker::PhantomData<&'a mut TrustFile>,
}
impl<'a> TrustState<'a> {
    fn verify(file_info: &'a mut TrustFile) -> io::Result<Box<Self>> {
        let mut result = Box::new(Self {
            data: TrustData {
                size: std::mem::size_of::<TrustData>() as u32,
                policy_callback: null_mut(),
                sip_client: null_mut(),
                ui_choice: WTD_UI_NONE,
                revocation_checks: WTD_REVOKE_WHOLECHAIN,
                union_choice: WTD_CHOICE_FILE,
                file_info,
                state_action: WTD_STATEACTION_VERIFY,
                state: null_mut(),
                url_reference: null_mut(),
                provider_flags: WTD_CACHE_ONLY_URL_RETRIEVAL
                    | WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT,
                ui_context: 0,
                signature_settings: null_mut(),
            },
            action: GENERIC_VERIFY_V2,
            _file_info: std::marker::PhantomData,
        });
        // SAFETY: complete SDK structure, file info and path/handle remain live.
        let result_code = unsafe {
            WinVerifyTrust(
                INVALID_HANDLE_VALUE,
                &mut result.action,
                (&mut result.data as *mut TrustData).cast(),
            )
        };
        // WinVerifyTrust is not HRESULT: only zero denotes trust.
        if result_code != 0 || result.data.state.is_null() {
            return Err(io::Error::other(format!(
                "native Authenticode trust unavailable (status {result_code:#x})"
            )));
        }
        Ok(result)
    }
    fn signer_thumbprint(&self) -> io::Result<[u8; 20]> {
        // SAFETY: successful verification retained provider state. All returned
        // pointers are borrowed from it, are checked for null, and are not freed.
        unsafe {
            let provider = WTHelperProvDataFromStateData(self.data.state);
            if provider.is_null() {
                return Err(invalid("trusted provider data unavailable"));
            }
            let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
            if signer.is_null() {
                return Err(invalid("trusted signer unavailable"));
            }
            let certificate = WTHelperGetProvCertFromChain(signer, 0);
            if certificate.is_null()
                || (*certificate).size < std::mem::size_of::<ProviderCertificatePrefix>() as u32
                || (*certificate).certificate.is_null()
            {
                return Err(invalid("trusted signer certificate unavailable"));
            }
            let mut hash = [0u8; 20];
            let mut length = hash.len() as u32;
            if CertGetCertificateContextProperty(
                (*certificate).certificate,
                CERT_SHA1_HASH_PROP_ID,
                hash.as_mut_ptr().cast(),
                &mut length,
            ) == 0
                || length != hash.len() as u32
            {
                return Err(invalid("trusted signer thumbprint unavailable"));
            }
            Ok(hash)
        }
    }
}
impl Drop for TrustState<'_> {
    fn drop(&mut self) {
        self.data.state_action = WTD_STATEACTION_CLOSE;
        // SAFETY: balances the verify call before file info/path are dropped,
        // including a failed verification that allocated provider state.
        unsafe {
            WinVerifyTrust(
                INVALID_HANDLE_VALUE,
                &mut self.action,
                (&mut self.data as *mut TrustData).cast(),
            )
        };
    }
}

fn verify_signer(file: &File, path: &Path, expected: &[u8; 20]) -> io::Result<()> {
    let mut units: Vec<u16> = path.as_os_str().encode_wide().collect();
    if !path.is_absolute() || units.contains(&0) || units.len() >= MAX_PATH_UNITS {
        return Err(invalid("invalid bound signature path"));
    }
    units.push(0);
    let mut info = TrustFile {
        size: std::mem::size_of::<TrustFile>() as u32,
        path: units.as_ptr(),
        file: file.as_raw_handle(),
        known_subject: null_mut(),
    };
    let trust = TrustState::verify(&mut info)?;
    if &trust.signer_thumbprint()? != expected {
        return Err(invalid(
            "bound signer identity differs from reviewed identity",
        ));
    }
    Ok(())
}

#[test]
fn unsigned_fixture_has_no_trusted_signer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("unsigned.exe");
    fs::write(&path, b"not a signed executable").unwrap();
    let file = File::open(&path).unwrap();
    assert!(verify_signer(&file, &path, &[0; 20]).is_err());
}

#[test]
#[ignore = "read-only Authenticode qualification of exact installed Codex member; no process or request"]
fn registered_store_member_has_reviewed_authenticode_signer() {
    let (name, root) = current_registered_package(FAMILY).unwrap();
    assert_eq!(name, "OpenAI.Codex_26.1117.4957.0_x64__2p2nqsd0c76g0");
    require_store_origin(&name).unwrap();
    volume::verify_registered_store_volume(&name, &root).unwrap();
    let pin = Pin::open_with(&root, pin_package_members).unwrap();
    assert_eq!(
        pin.digest().unwrap(),
        "4069acdd8d101830f63ea5e2775883bfecf8a152ae87ee1b0ef9f14204f850f9"
    );
    let expected: [u8; 20] = hex::decode("E8B926C6E564CC8F9019432D787757E61922D0B9")
        .unwrap()
        .try_into()
        .unwrap();
    verify_signer(&pin.file, &pin.path, &expected).unwrap();
    assert_eq!(
        verify_signer(&pin.file, &pin.path, &[0; 20])
            .unwrap_err()
            .to_string(),
        "bound signer identity differs from reviewed identity"
    );
    assert_eq!(
        current_registered_package(FAMILY).unwrap(),
        (name.clone(), root.clone())
    );
    require_store_origin(&name).unwrap();
    volume::verify_registered_store_volume(&name, &root).unwrap();
}
