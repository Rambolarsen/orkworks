#include <Security/Security.h>
#include <CoreFoundation/CoreFoundation.h>
#include <string.h>

OSStatus orkworks_scanner_identity(pid_t pid, const char *pin) {
    if (!pin || strlen(pin) != 40 || strspn(pin, "0123456789abcdef") != 40)
        return errSecParam;

    CFNumberRef value = CFNumberCreate(NULL, kCFNumberIntType, &pid);
    if (!value) return errSecAllocate;
    const void *keys[] = {kSecGuestAttributePid};
    const void *values[] = {value};
    CFDictionaryRef attrs = CFDictionaryCreate(NULL, keys, values, 1,
        &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    CFRelease(value);
    if (!attrs) return errSecAllocate;

    SecCodeRef guest = NULL;
    OSStatus status = SecCodeCopyGuestWithAttributes(NULL, attrs, kSecCSDefaultFlags, &guest);
    CFRelease(attrs);
    if (status) return status;

    CFStringRef text = CFStringCreateWithFormat(NULL, NULL, CFSTR("cdhash H\"%s\""), pin);
    SecRequirementRef req = NULL;
    status = text ? SecRequirementCreateWithString(text, kSecCSDefaultFlags, &req)
                  : errSecAllocate;
    if (text) CFRelease(text);
    if (!status) {
        status = SecCodeCheckValidity(guest, kSecCSDefaultFlags, req);
        CFRelease(req);
    }
    CFRelease(guest);
    return status;
}
