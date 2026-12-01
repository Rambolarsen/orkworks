"""Owner-only native ACL checks for the disposable #2376 fixture."""

import ctypes as c
from ctypes import wintypes as w
from struct import unpack_from


READ_CONTROL = 0x00020000
FILE_ALL_ACCESS = 0x001F01FF
DACL_PRESENT_AND_PROTECTED = 0x1004
OWNER_AND_DACL_SECURITY_INFORMATION = 5
SE_FILE_OBJECT = 1
TOKEN_QUERY = 8
TOKEN_USER = 1
ERROR_INSUFFICIENT_BUFFER = 122


def _invalid():
    return ValueError("fixture requires a protected owner-only ACL")


def _checked(value):
    if not value:
        raise c.WinError(c.get_last_error())


def _bound_bytes(begin, length, address, size):
    if not address or size < 0 or not begin <= address <= begin + length - size:
        raise _invalid()
    return c.string_at(address, size)


def _sid_bytes(begin, length, address):
    header = _bound_bytes(begin, length, address, 8)
    if header[0] != 1 or header[1] > 15:
        raise _invalid()
    return _bound_bytes(begin, length, address, 8 + 4 * header[1])


def owner_only(expected, owner, control, acl):
    if (owner != expected or control & DACL_PRESENT_AND_PROTECTED != DACL_PRESENT_AND_PROTECTED
            or acl is None or len(acl) < 16):
        return False
    revision, _, size, count, _ = unpack_from("<BBHHH", acl)
    kind, flags, ace_size, mask = unpack_from("<BBHI", acl, 8)
    return (
        revision in (2, 4) and size == len(acl) and size % 4 == 0 and count == 1
        and kind == 0 and flags == 0 and mask == FILE_ALL_ACCESS
        and ace_size == 8 + len(expected) and 8 + ace_size <= size
        and acl[16:8 + ace_size] == expected
    )


class _SecurityAttributes(c.Structure):
    _fields_ = [("length", w.DWORD), ("descriptor", c.c_void_p), ("inherit", w.BOOL)]


class OwnerAcl:
    def __init__(self):
        kernel = c.WinDLL("kernel32", use_last_error=True)
        security = c.WinDLL("advapi32", use_last_error=True)
        ptr, dword, handle = c.c_void_p, w.DWORD, w.HANDLE
        ptr_out = c.POINTER(ptr)
        dword_out = c.POINTER(dword)

        def bind(library, name, result, *args):
            fn = getattr(library, name)
            fn.restype, fn.argtypes = result, args
            return fn

        self.current_process = bind(kernel, "GetCurrentProcess", handle)
        self.close = bind(kernel, "CloseHandle", w.BOOL, handle)
        self.free = bind(kernel, "LocalFree", ptr, ptr)
        self.open_token = bind(security, "OpenProcessToken", w.BOOL, handle, dword, ptr_out)
        self.token_info = bind(security, "GetTokenInformation", w.BOOL, handle, c.c_int,
                               ptr, dword, dword_out)
        self.sid_text = bind(security, "ConvertSidToStringSidW", w.BOOL, ptr, ptr_out)
        self.make_descriptor = bind(security,
                                    "ConvertStringSecurityDescriptorToSecurityDescriptorW",
                                    w.BOOL, w.LPCWSTR, dword, ptr_out, dword_out)
        self.get_security = bind(security, "GetSecurityInfo", dword, handle, c.c_int, dword,
                                 ptr_out, ptr, ptr_out, ptr, ptr_out)
        self.valid_descriptor = bind(security, "IsValidSecurityDescriptor", w.BOOL, ptr)
        self.valid_acl = bind(security, "IsValidAcl", w.BOOL, ptr)
        self.descriptor_size = bind(security, "GetSecurityDescriptorLength", dword, ptr)
        self.get_control = bind(security, "GetSecurityDescriptorControl", w.BOOL, ptr,
                                c.POINTER(w.WORD), dword_out)
        self.sid, sid_text = self._current_user()
        self.descriptor = self._creation_descriptor(sid_text)
        self.attributes = _SecurityAttributes(c.sizeof(_SecurityAttributes),
                                              c.addressof(self.descriptor), False)

    def _current_user(self):
        token = w.HANDLE()
        _checked(self.open_token(self.current_process(), TOKEN_QUERY, c.byref(token)))
        try:
            size = w.DWORD()
            if (self.token_info(token, TOKEN_USER, None, 0, c.byref(size))
                    or c.get_last_error() != ERROR_INSUFFICIENT_BUFFER
                    or size.value < c.sizeof(c.c_void_p)):
                raise _invalid()
            buf = c.create_string_buffer(size.value)
            _checked(self.token_info(token, TOKEN_USER, buf, len(buf), c.byref(size)))
            address = c.c_void_p.from_buffer(buf).value
            sid = _sid_bytes(c.addressof(buf), size.value, address)
            text = c.c_void_p()
            _checked(self.sid_text(address, c.byref(text)))
            try:
                return sid, c.wstring_at(text.value)
            finally:
                self.free(text)
        finally:
            _checked(self.close(token))

    def _creation_descriptor(self, sid_text):
        descriptor, size = c.c_void_p(), w.DWORD()
        sddl = f"O:{sid_text}D:P(A;;FA;;;{sid_text})"
        _checked(self.make_descriptor(sddl, 1, c.byref(descriptor), c.byref(size)))
        try:
            return c.create_string_buffer(c.string_at(descriptor, size.value), size.value)
        finally:
            self.free(descriptor)

    def descriptor_parts(self, handle):
        owner, acl, descriptor = c.c_void_p(), c.c_void_p(), c.c_void_p()
        status = self.get_security(handle, SE_FILE_OBJECT, OWNER_AND_DACL_SECURITY_INFORMATION,
                                   c.byref(owner), None, c.byref(acl), None, c.byref(descriptor))
        if status:
            raise c.WinError(status)
        try:
            address = descriptor.value
            if not address or not self.valid_descriptor(address):
                raise _invalid()
            length = self.descriptor_size(address)
            control, revision = w.WORD(), w.DWORD()
            _checked(self.get_control(address, c.byref(control), c.byref(revision)))
            owner_bytes = _sid_bytes(address, length, owner.value)
            acl_bytes = None
            if acl.value:
                header = _bound_bytes(address, length, acl.value, 8)
                size = unpack_from("<H", header, 2)[0]
                acl_bytes = _bound_bytes(address, length, acl.value, size)
                if len(acl_bytes) < 8 or not self.valid_acl(acl.value):
                    raise _invalid()
            return owner_bytes, control.value, acl_bytes
        finally:
            self.free(descriptor)

    def verify(self, handle):
        if not owner_only(self.sid, *self.descriptor_parts(handle)):
            raise _invalid()
