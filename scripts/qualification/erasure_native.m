// Disposable runner only. No enumeration, no access to the login keychain.
#import <Foundation/Foundation.h>
#import <Security/Security.h>
#include <unistd.h>

enum { Missing = 41, Different, NoEntitlement, Rotated, Failed };

static int failure(OSStatus status) {
    if (status == errSecItemNotFound) return Missing;
    if (status == errSecMissingEntitlement) return NoEntitlement;
    fprintf(stderr, "Security status %d\n", (int)status);
    return Failed;
}

static int control(NSString *action, const char *name, NSData *data, const char *path) {
    SecKeychainRef store = NULL;
    const void *password = (const char *)data.bytes + 32;
    if ([action isEqual:@"init"]) {
        OSStatus s = SecKeychainCreate(path, 32, password, false, NULL, &store);
        return s ? failure(s) : 0;
    }
    OSStatus s = SecKeychainOpen(path, &store);
    if (s) return failure(s);
    s = SecKeychainUnlock(store, 32, password, true);
    if (s) return failure(s);
    if ([action isEqual:@"drop"]) {
        s = SecKeychainDelete(store);
        return s ? failure(s) : 0;
    }
    const char service[] = "org.orkworks.erasure.fixture";
    if ([action isEqual:@"create"]) {
        s = SecKeychainAddGenericPassword(store, strlen(service), service,
                                         32, name, 32, data.bytes, NULL);
        return s ? failure(s) : 0;
    }
    SecKeychainItemRef item = NULL;
    UInt32 length = 0;
    void *bytes = NULL;
    s = SecKeychainFindGenericPassword(store, strlen(service), service, 32, name,
                                      &length, &bytes, &item);
    if (s) return failure(s);
    BOOL matches = length == 32 && memcmp(bytes, data.bytes, 32) == 0;
    SecKeychainItemFreeContent(NULL, bytes);
    if ([action isEqual:@"read"]) return matches ? 0 : Different;
    if ([action isEqual:@"delete"]) {
        s = SecKeychainItemDelete(item);
        return s ? failure(s) : 0;
    }
    if (![action isEqual:@"rotate"]) return Failed;
    s = SecKeychainItemModifyAttributesAndData(item, NULL, 32, data.bytes);
    if (s) return failure(s);
    _exit(Rotated);
}

static int protectedStore(NSString *action, NSString *account, NSData *value) {
    NSMutableDictionary *query = [@{
        (__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
        (__bridge id)kSecAttrService: @"org.orkworks.erasure.fixture",
        (__bridge id)kSecAttrAccount: account,
        (__bridge id)kSecUseDataProtectionKeychain: @YES,
        (__bridge id)kSecAttrSynchronizable: @NO
    } mutableCopy];
    CFDictionaryRef q = (__bridge CFDictionaryRef)query;
    OSStatus s;
    if ([action isEqual:@"read"]) {
        query[(__bridge id)kSecReturnData] = @YES;
        CFTypeRef result = NULL;
        s = SecItemCopyMatching(q, &result);
        if (s) return failure(s);
        return [CFBridgingRelease(result) isEqual:value] ? 0 : Different;
    }
    if ([action isEqual:@"create"]) {
        query[(__bridge id)kSecAttrAccessible] =
            (__bridge id)kSecAttrAccessibleWhenUnlockedThisDeviceOnly;
        query[(__bridge id)kSecValueData] = value;
        s = SecItemAdd(q, NULL);
    } else if ([action isEqual:@"delete"]) {
        s = SecItemDelete(q);
    } else if ([action isEqual:@"rotate"]) {
        NSDictionary *changes = @{(__bridge id)kSecValueData: value};
        s = SecItemUpdate(q, (__bridge CFDictionaryRef)changes);
        if (!s) _exit(Rotated);
    } else return Failed;
    return s ? failure(s) : 0;
}

int main(int argc, const char **argv) {
    @autoreleasepool {
        NSDictionary *env = NSProcessInfo.processInfo.environment;
        if (argc != 4 || ![env[@"GITHUB_ACTIONS"] isEqual:@"true"] ||
            ![env[@"ORKWORKS_PROBE_RUNNER"] isEqual:@"github-hosted"] ||
            strlen(argv[3]) != 32) return Failed;
        SecKeychainSetUserInteractionAllowed(false);
        NSData *data = [NSFileHandle.fileHandleWithStandardInput readDataToEndOfFile];
        NSString *action = @(argv[2]);
        if (!strcmp(argv[1], "file-control") && data.length == 64) {
            NSString *path = [@(argv[0]).stringByDeletingLastPathComponent
                              stringByAppendingPathComponent:@"control.keychain"];
            return control(action, argv[3], data, path.fileSystemRepresentation);
        }
        if (!strcmp(argv[1], "data-protection") && data.length == 32)
            return protectedStore(action, @(argv[3]), data);
        return Failed;
    }
}
