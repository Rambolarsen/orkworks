//! Read-only qualification of the OS-managed default system package store.
use super::*;
use std::{ffi::c_void, path::Component, ptr::NonNull};
use windows_sys::core::{IInspectable_Vtbl, IUnknown_Vtbl, GUID, HRESULT, HSTRING};

// Windows SDK roapi.h/winstring.h and Windows.Management.Deployment ABI.
// Keep the frozen Cargo manifest and build script unchanged. Only the named
// methods are called; preceding unused vtable slots occupy one pointer each.
#[link(name = "runtimeobject")]
unsafe extern "system" {
    fn RoInitialize(kind: i32) -> HRESULT;
    fn RoUninitialize();
    fn WindowsCreateString(source: *const u16, len: u32, value: *mut HSTRING) -> HRESULT;
    fn WindowsDeleteString(value: HSTRING) -> HRESULT;
    fn WindowsGetStringRawBuffer(value: HSTRING, len: *mut u32) -> *const u16;
    fn RoActivateInstance(class_id: HSTRING, instance: *mut *mut c_void) -> HRESULT;
}

#[repr(C)]
struct PackageManager3Vtbl {
    base: IInspectable_Vtbl,
    _earlier_methods: [usize; 6],
    get_default_package_volume: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
}

#[repr(C)]
struct PackageVolumeVtbl {
    base: IInspectable_Vtbl,
    get_is_offline: unsafe extern "system" fn(*mut c_void, *mut u8) -> HRESULT,
    get_is_system_volume: unsafe extern "system" fn(*mut c_void, *mut u8) -> HRESULT,
    _get_mount_point_and_name: [usize; 2],
    get_package_store_path: unsafe extern "system" fn(*mut c_void, *mut HSTRING) -> HRESULT,
}

const PACKAGE_MANAGER_3: GUID = GUID::from_u128(0xdaad9948_36f1_41a7_9188_bc263e0dcb72);

fn check(hr: HRESULT) -> io::Result<()> {
    if hr < 0 {
        Err(io::Error::other(format!(
            "native volume query failed (HRESULT {hr:#x})"
        )))
    } else {
        Ok(())
    }
}

struct Apartment;
impl Apartment {
    fn enter() -> io::Result<Self> {
        // SAFETY: this thread owns the matching successful initialization.
        check(unsafe { RoInitialize(1) })?;
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: balances the successful RoInitialize on this thread.
        unsafe { RoUninitialize() };
    }
}

struct WinString(HSTRING);
impl WinString {
    fn new(value: &str) -> io::Result<Self> {
        let units: Vec<u16> = value.encode_utf16().collect();
        let mut result = Self(null_mut());
        // SAFETY: source slice and output storage are valid for the call.
        check(unsafe { WindowsCreateString(units.as_ptr(), units.len() as u32, &mut result.0) })?;
        Ok(result)
    }
    fn path(&self) -> io::Result<PathBuf> {
        let mut len = 0;
        // SAFETY: owned HSTRING stays alive during this copy.
        let ptr = unsafe { WindowsGetStringRawBuffer(self.0, &mut len) };
        if ptr.is_null() || len == 0 || len as usize >= MAX_PATH_UNITS {
            return Err(invalid("invalid native package store path"));
        }
        // SAFETY: Windows supplies len readable UTF-16 code units, bounded above.
        let units = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
        if units.contains(&0) {
            return Err(invalid("embedded NUL in package store path"));
        }
        Ok(PathBuf::from(OsString::from_wide(units)))
    }
}
impl Drop for WinString {
    fn drop(&mut self) {
        // SAFETY: owned HSTRING, including null empty value.
        unsafe { WindowsDeleteString(self.0) };
    }
}

struct Interface(NonNull<c_void>);
impl Interface {
    fn from_output(hr: HRESULT, ptr: *mut c_void) -> io::Result<Self> {
        check(hr)?;
        NonNull::new(ptr)
            .map(Self)
            .ok_or_else(|| invalid("native volume interface unavailable"))
    }
    // SAFETY: caller must select the vtable type of this exact queried interface.
    unsafe fn vtable<T>(&self) -> &T {
        unsafe { &**self.0.as_ptr().cast::<*const T>() }
    }
    fn query(&self, id: &GUID) -> io::Result<Self> {
        let mut ptr = null_mut();
        // SAFETY: all WinRT interfaces start with IUnknown; output is writable.
        let hr = unsafe {
            (self.vtable::<IUnknown_Vtbl>().QueryInterface)(self.0.as_ptr(), id, &mut ptr)
        };
        Self::from_output(hr, ptr)
    }
}
impl Drop for Interface {
    fn drop(&mut self) {
        // SAFETY: one owned COM reference; IUnknown is the common base.
        unsafe { (self.vtable::<IUnknown_Vtbl>().Release)(self.0.as_ptr()) };
    }
}

fn verify_volume_binding(
    anchor: &Path,
    offline: bool,
    system: bool,
    root: &Path,
    full_name: &str,
) -> io::Result<()> {
    let mut parts = Path::new(full_name).components();
    if offline
        || !system
        || !anchor.is_absolute()
        || !matches!(parts.next(), Some(Component::Normal(_)))
        || parts.next().is_some()
        || root != anchor.join(full_name)
    {
        return Err(invalid(
            "package registration is not on the online default system volume",
        ));
    }
    Ok(())
}

pub(super) fn verify_registered_store_volume(name: &OsString, root: &Path) -> io::Result<()> {
    let name = name
        .to_str()
        .ok_or_else(|| invalid("invalid package name"))?;
    let _apartment = Apartment::enter()?;
    let class = WinString::new("Windows.Management.Deployment.PackageManager")?;
    let mut instance = null_mut();
    // SAFETY: HSTRING valid and output writable; success yields IInspectable.
    let hr = unsafe { RoActivateInstance(class.0, &mut instance) };
    let instance = Interface::from_output(hr, instance)?;
    let manager = instance.query(&PACKAGE_MANAGER_3)?;
    let mut volume = null_mut();
    // SAFETY: manager was queried for the exact SDK IPackageManager3 IID.
    let hr = unsafe {
        (manager
            .vtable::<PackageManager3Vtbl>()
            .get_default_package_volume)(manager.0.as_ptr(), &mut volume)
    };
    let volume = Interface::from_output(hr, volume)?;
    let mut offline = 0;
    let mut system = 0;
    let mut path = WinString(null_mut());
    // SAFETY: GetDefaultPackageVolume returns IPackageVolume; outputs are valid.
    unsafe {
        let methods = volume.vtable::<PackageVolumeVtbl>();
        check((methods.get_is_offline)(volume.0.as_ptr(), &mut offline))?;
        check((methods.get_is_system_volume)(
            volume.0.as_ptr(),
            &mut system,
        ))?;
        check((methods.get_package_store_path)(
            volume.0.as_ptr(),
            &mut path.0,
        ))?;
    }
    if offline > 1 || system > 1 {
        return Err(invalid("invalid native volume flags"));
    }
    verify_volume_binding(&path.path()?, offline != 0, system != 0, root, name)
}

#[test]
fn store_volume_requires_online_system_and_exact_direct_registration() {
    let anchor = Path::new(r"C:\Program Files\WindowsApps");
    let full_name = "synthetic_package_name";
    let package = anchor.join(full_name);
    assert!(verify_volume_binding(anchor, false, true, &package, full_name).is_ok());
    assert!(verify_volume_binding(anchor, true, true, &package, full_name).is_err());
    assert!(verify_volume_binding(anchor, false, false, &package, full_name).is_err());
    assert!(verify_volume_binding(
        anchor,
        false,
        true,
        &anchor.join("other").join(full_name),
        full_name
    )
    .is_err());
    assert!(verify_volume_binding(anchor, false, true, &anchor.join("wrong"), full_name).is_err());
    assert!(
        verify_volume_binding(Path::new("relative"), false, true, &package, full_name).is_err()
    );
}

#[test]
#[ignore = "read-only native system default Store volume qualification; no Codex process or request"]
fn registered_store_volume_is_verified_by_native_api() {
    let (name, root) = current_registered_package(FAMILY).unwrap();
    require_store_origin(&name).unwrap();
    verify_registered_store_volume(&name, &root).unwrap();
    assert!(verify_registered_store_volume(&name, &root.join("wrong")).is_err());
}
