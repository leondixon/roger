use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use thiserror::Error;

pub const HUB_KEYCHAIN_SERVICE: &str = "Roger Hub";

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SecretError {
    #[error("couldn't read secret from Keychain (status {0})")]
    Read(i32),
    #[error("couldn't save secret to Keychain (status {0})")]
    Write(i32),
    #[error("couldn't remove secret from Keychain (status {0})")]
    Delete(i32),
    #[error("keychain is unavailable on this platform")]
    Unavailable,
}

pub trait SecretStore: Send + Sync {
    fn get(&self, service: &str, account: &str) -> Result<Option<String>, SecretError>;
    fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), SecretError>;
    fn delete(&self, service: &str, account: &str) -> Result<(), SecretError>;
}

#[derive(Default)]
pub struct MemorySecretStore {
    entries: Mutex<HashMap<(String, String), String>>,
}

impl fmt::Debug for MemorySecretStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.entries.lock().map(|map| map.len()).unwrap_or(0);
        f.debug_struct("MemorySecretStore")
            .field("entries", &count)
            .finish()
    }
}

impl SecretStore for MemorySecretStore {
    fn get(&self, service: &str, account: &str) -> Result<Option<String>, SecretError> {
        let map = self.entries.lock().map_err(|_| SecretError::Read(-1))?;
        Ok(map
            .get(&(service.to_string(), account.to_string()))
            .cloned())
    }

    fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), SecretError> {
        let mut map = self.entries.lock().map_err(|_| SecretError::Write(-1))?;
        map.insert(
            (service.to_string(), account.to_string()),
            secret.to_string(),
        );
        Ok(())
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), SecretError> {
        let mut map = self.entries.lock().map_err(|_| SecretError::Delete(-1))?;
        map.remove(&(service.to_string(), account.to_string()));
        Ok(())
    }
}

/// why: tests and headless runs must never touch the user's real macOS Keychain.
pub fn hub_secret_store(headless: bool) -> Arc<dyn SecretStore> {
    if headless || cfg!(test) {
        return Arc::new(MemorySecretStore::default());
    }
    #[cfg(target_os = "macos")]
    {
        Arc::new(MacosKeychainStore)
    }
    #[cfg(not(target_os = "macos"))]
    {
        Arc::new(MemorySecretStore::default())
    }
}

#[cfg(target_os = "macos")]
#[derive(Debug, Default)]
pub struct MacosKeychainStore;

#[cfg(target_os = "macos")]
mod macos_impl {
    use super::{MacosKeychainStore, SecretError, SecretStore};
    use std::ffi::c_void;
    use std::ptr;

    type CFTypeRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFDataRef = *const c_void;
    type CFDictionaryRef = *const c_void;
    type CFAllocatorRef = *const c_void;
    type CFIndex = isize;
    type OSStatus = i32;

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const ERR_SEC_SUCCESS: OSStatus = 0;
    const ERR_SEC_ITEM_NOT_FOUND: OSStatus = -25300;

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFBooleanTrue: CFTypeRef;
        static kCFTypeDictionaryKeyCallBacks: u8;
        static kCFTypeDictionaryValueCallBacks: u8;

        fn CFRelease(cf: CFTypeRef);
        fn CFStringCreateWithBytes(
            alloc: CFAllocatorRef,
            bytes: *const u8,
            num_bytes: CFIndex,
            encoding: u32,
            is_external: u8,
        ) -> CFStringRef;
        fn CFDataCreate(
            allocator: CFAllocatorRef,
            bytes: *const u8,
            length: CFIndex,
        ) -> CFDataRef;
        fn CFDataGetLength(the_data: CFDataRef) -> CFIndex;
        fn CFDataGetBytePtr(the_data: CFDataRef) -> *const u8;
        fn CFDictionaryCreate(
            allocator: CFAllocatorRef,
            keys: *const CFTypeRef,
            values: *const CFTypeRef,
            num_values: CFIndex,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> CFDictionaryRef;
    }

    #[link(name = "Security", kind = "framework")]
    extern "C" {
        static kSecClass: CFStringRef;
        static kSecClassGenericPassword: CFStringRef;
        static kSecAttrService: CFStringRef;
        static kSecAttrAccount: CFStringRef;
        static kSecValueData: CFStringRef;
        static kSecReturnData: CFStringRef;
        static kSecMatchLimit: CFStringRef;
        static kSecMatchLimitOne: CFStringRef;

        fn SecItemCopyMatching(query: CFDictionaryRef, result: *mut CFTypeRef) -> OSStatus;
        fn SecItemAdd(attributes: CFDictionaryRef, result: *mut CFTypeRef) -> OSStatus;
        fn SecItemUpdate(
            query: CFDictionaryRef,
            attributes_to_update: CFDictionaryRef,
        ) -> OSStatus;
        fn SecItemDelete(query: CFDictionaryRef) -> OSStatus;
    }

    struct CfOwned(CFTypeRef);

    impl CfOwned {
        fn new(ptr: CFTypeRef) -> Option<Self> {
            (!ptr.is_null()).then_some(Self(ptr))
        }

        fn as_ptr(&self) -> CFTypeRef {
            self.0
        }
    }

    impl Drop for CfOwned {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is an owned CoreFoundation object created or retained by us.
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn cf_string(text: &str) -> Option<CfOwned> {
        let len = CFIndex::try_from(text.len()).ok()?;
        // SAFETY: `text.as_ptr()` is valid for `len` UTF-8 bytes during the call.
        let raw = unsafe {
            CFStringCreateWithBytes(
                ptr::null(),
                text.as_ptr(),
                len,
                K_CF_STRING_ENCODING_UTF8,
                0,
            )
        };
        CfOwned::new(raw)
    }

    fn cf_data(bytes: &[u8]) -> Option<CfOwned> {
        let len = CFIndex::try_from(bytes.len()).ok()?;
        // SAFETY: `bytes.as_ptr()` is valid for `len` bytes during the call.
        let raw = unsafe { CFDataCreate(ptr::null(), bytes.as_ptr(), len) };
        CfOwned::new(raw)
    }

    fn cf_dict(pairs: &[(CFTypeRef, CFTypeRef)]) -> Option<CfOwned> {
        let keys: Vec<CFTypeRef> = pairs.iter().map(|(k, _)| *k).collect();
        let values: Vec<CFTypeRef> = pairs.iter().map(|(_, v)| *v).collect();
        let len = CFIndex::try_from(pairs.len()).ok()?;
        // SAFETY: `keys` and `values` each hold `len` valid CFTypeRef pointers, and the
        // callbacks point to CoreFoundation's static callback structs.
        let raw = unsafe {
            CFDictionaryCreate(
                ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                len,
                (&raw const kCFTypeDictionaryKeyCallBacks).cast(),
                (&raw const kCFTypeDictionaryValueCallBacks).cast(),
            )
        };
        CfOwned::new(raw)
    }

    impl SecretStore for MacosKeychainStore {
        fn get(&self, service: &str, account: &str) -> Result<Option<String>, SecretError> {
            let cf_service = cf_string(service).ok_or(SecretError::Read(-1))?;
            let cf_account = cf_string(account).ok_or(SecretError::Read(-1))?;
            // SAFETY: Security/CoreFoundation static keys and constants are valid CFTypeRefs.
            let query = unsafe {
                cf_dict(&[
                    (kSecClass, kSecClassGenericPassword),
                    (kSecAttrService, cf_service.as_ptr()),
                    (kSecAttrAccount, cf_account.as_ptr()),
                    (kSecReturnData, kCFBooleanTrue),
                    (kSecMatchLimit, kSecMatchLimitOne),
                ])
            }
            .ok_or(SecretError::Read(-1))?;

            let mut result: CFTypeRef = ptr::null();
            // SAFETY: `query` is a valid CFDictionaryRef and `result` is a writable out-pointer.
            let status = unsafe { SecItemCopyMatching(query.as_ptr(), &mut result) };
            if status == ERR_SEC_ITEM_NOT_FOUND {
                return Ok(None);
            }
            if status != ERR_SEC_SUCCESS {
                return Err(SecretError::Read(status));
            }
            let Some(data) = CfOwned::new(result) else {
                return Ok(None);
            };
            // SAFETY: `SecItemCopyMatching` with `kSecReturnData` returns a CFDataRef on success.
            let len = unsafe { CFDataGetLength(data.as_ptr()) };
            if len <= 0 {
                return Ok(Some(String::new()));
            }
            // SAFETY: `data` is a live CFDataRef with positive length.
            let ptr = unsafe { CFDataGetBytePtr(data.as_ptr()) };
            if ptr.is_null() {
                return Err(SecretError::Read(-1));
            }
            // SAFETY: `ptr` points to `len` readable bytes owned by `data`.
            let slice = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
            let secret = String::from_utf8(slice.to_vec()).map_err(|_| SecretError::Read(-1))?;
            Ok(Some(secret))
        }

        fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), SecretError> {
            let cf_service = cf_string(service).ok_or(SecretError::Write(-1))?;
            let cf_account = cf_string(account).ok_or(SecretError::Write(-1))?;
            let cf_secret = cf_data(secret.as_bytes()).ok_or(SecretError::Write(-1))?;
            // SAFETY: Security static keys are valid CFTypeRefs.
            let query = unsafe {
                cf_dict(&[
                    (kSecClass, kSecClassGenericPassword),
                    (kSecAttrService, cf_service.as_ptr()),
                    (kSecAttrAccount, cf_account.as_ptr()),
                ])
            }
            .ok_or(SecretError::Write(-1))?;
            // SAFETY: Security static keys are valid CFTypeRefs.
            let update = unsafe { cf_dict(&[(kSecValueData, cf_secret.as_ptr())]) }
                .ok_or(SecretError::Write(-1))?;

            // SAFETY: `query` and `update` are valid CFDictionaryRefs.
            let status = unsafe { SecItemUpdate(query.as_ptr(), update.as_ptr()) };
            if status == ERR_SEC_SUCCESS {
                return Ok(());
            }
            if status != ERR_SEC_ITEM_NOT_FOUND {
                return Err(SecretError::Write(status));
            }

            // SAFETY: Security static keys are valid CFTypeRefs.
            let add = unsafe {
                cf_dict(&[
                    (kSecClass, kSecClassGenericPassword),
                    (kSecAttrService, cf_service.as_ptr()),
                    (kSecAttrAccount, cf_account.as_ptr()),
                    (kSecValueData, cf_secret.as_ptr()),
                ])
            }
            .ok_or(SecretError::Write(-1))?;
            // SAFETY: `add` is a valid CFDictionaryRef and null result pointer is allowed.
            let status = unsafe { SecItemAdd(add.as_ptr(), ptr::null_mut()) };
            if status == ERR_SEC_SUCCESS {
                Ok(())
            } else {
                Err(SecretError::Write(status))
            }
        }

        fn delete(&self, service: &str, account: &str) -> Result<(), SecretError> {
            let cf_service = cf_string(service).ok_or(SecretError::Delete(-1))?;
            let cf_account = cf_string(account).ok_or(SecretError::Delete(-1))?;
            // SAFETY: Security static keys are valid CFTypeRefs.
            let query = unsafe {
                cf_dict(&[
                    (kSecClass, kSecClassGenericPassword),
                    (kSecAttrService, cf_service.as_ptr()),
                    (kSecAttrAccount, cf_account.as_ptr()),
                ])
            }
            .ok_or(SecretError::Delete(-1))?;

            // SAFETY: `query` is a valid CFDictionaryRef.
            let status = unsafe { SecItemDelete(query.as_ptr()) };
            if status == ERR_SEC_SUCCESS || status == ERR_SEC_ITEM_NOT_FOUND {
                Ok(())
            } else {
                Err(SecretError::Delete(status))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_secret_store_round_trips_and_never_leaks_values_in_debug() {
        let store = MemorySecretStore::default();
        assert_eq!(store.get(HUB_KEYCHAIN_SERVICE, "a").unwrap(), None);
        store.set(HUB_KEYCHAIN_SERVICE, "a", "super-secret-token").unwrap();
        assert_eq!(
            store.get(HUB_KEYCHAIN_SERVICE, "a").unwrap().as_deref(),
            Some("super-secret-token")
        );
        let debug = format!("{store:?}");
        assert!(!debug.contains("super-secret-token"), "{debug}");

        store.set(HUB_KEYCHAIN_SERVICE, "a", "rotated-token").unwrap();
        assert_eq!(
            store.get(HUB_KEYCHAIN_SERVICE, "a").unwrap().as_deref(),
            Some("rotated-token")
        );
        store.delete(HUB_KEYCHAIN_SERVICE, "a").unwrap();
        assert_eq!(store.get(HUB_KEYCHAIN_SERVICE, "a").unwrap(), None);
        store.delete(HUB_KEYCHAIN_SERVICE, "a").unwrap();
    }

    #[test]
    fn hub_secret_store_uses_memory_when_headless_or_in_tests() {
        let store = hub_secret_store(true);
        store.set(HUB_KEYCHAIN_SERVICE, "acct", "tok").unwrap();
        assert_eq!(
            store.get(HUB_KEYCHAIN_SERVICE, "acct").unwrap().as_deref(),
            Some("tok")
        );
        let non_headless_in_test = hub_secret_store(false);
        assert_eq!(
            non_headless_in_test
                .get(HUB_KEYCHAIN_SERVICE, "acct")
                .unwrap(),
            None
        );
    }
}
