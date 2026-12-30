use std::path::Path;
use std::sync::Arc;
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("macOS answered with status {0}")]
pub struct LegacyKeychainError(pub i32);

pub trait LegacyHubToken: Send + Sync {
    fn read(&self) -> Result<Option<String>, LegacyKeychainError>;
    fn delete(&self) -> Result<(), LegacyKeychainError>;
}

/// why: tests and headless runs must never touch the user's real macOS Keychain.
pub fn legacy_hub_token(
    data_dir: Option<&Path>,
    headless: bool,
) -> Option<Arc<dyn LegacyHubToken>> {
    let data_dir = data_dir.filter(|_| !headless && !cfg!(test))?;
    #[cfg(target_os = "macos")]
    {
        Some(Arc::new(keychain::KeychainHubToken::new(data_dir)))
    }
    #[cfg(not(target_os = "macos"))]
    {
        tracing::debug!(dir = %data_dir.display(), "there is no Keychain to move a token from");
        None
    }
}

#[cfg(target_os = "macos")]
mod keychain {
    use super::{LegacyHubToken, LegacyKeychainError};
    use std::ffi::c_void;
    use std::path::Path;
    use std::ptr;

    const SERVICE: &str = "Roger Hub";
    const FAILED: LegacyKeychainError = LegacyKeychainError(-1);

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
        static kSecReturnData: CFStringRef;
        static kSecMatchLimit: CFStringRef;
        static kSecMatchLimitOne: CFStringRef;

        fn SecItemCopyMatching(query: CFDictionaryRef, result: *mut CFTypeRef) -> OSStatus;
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

    pub(super) struct KeychainHubToken {
        account: String,
    }

    impl KeychainHubToken {
        pub(super) fn new(data_dir: &Path) -> Self {
            let account = std::fs::canonicalize(data_dir)
                .unwrap_or_else(|_| data_dir.to_path_buf())
                .to_string_lossy()
                .into_owned();
            Self { account }
        }
    }

    impl LegacyHubToken for KeychainHubToken {
        fn read(&self) -> Result<Option<String>, LegacyKeychainError> {
            let cf_service = cf_string(SERVICE).ok_or(FAILED)?;
            let cf_account = cf_string(&self.account).ok_or(FAILED)?;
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
            .ok_or(FAILED)?;

            let mut result: CFTypeRef = ptr::null();
            // SAFETY: `query` is a valid CFDictionaryRef and `result` is a writable out-pointer.
            let status = unsafe { SecItemCopyMatching(query.as_ptr(), &mut result) };
            if status == ERR_SEC_ITEM_NOT_FOUND {
                return Ok(None);
            }
            if status != ERR_SEC_SUCCESS {
                return Err(LegacyKeychainError(status));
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
                return Err(FAILED);
            }
            // SAFETY: `ptr` points to `len` readable bytes owned by `data`.
            let slice = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
            let secret = String::from_utf8(slice.to_vec()).map_err(|_| FAILED)?;
            Ok(Some(secret))
        }

        fn delete(&self) -> Result<(), LegacyKeychainError> {
            let cf_service = cf_string(SERVICE).ok_or(FAILED)?;
            let cf_account = cf_string(&self.account).ok_or(FAILED)?;
            // SAFETY: Security static keys are valid CFTypeRefs.
            let query = unsafe {
                cf_dict(&[
                    (kSecClass, kSecClassGenericPassword),
                    (kSecAttrService, cf_service.as_ptr()),
                    (kSecAttrAccount, cf_account.as_ptr()),
                ])
            }
            .ok_or(FAILED)?;

            // SAFETY: `query` is a valid CFDictionaryRef.
            let status = unsafe { SecItemDelete(query.as_ptr()) };
            if status == ERR_SEC_SUCCESS || status == ERR_SEC_ITEM_NOT_FOUND {
                Ok(())
            } else {
                Err(LegacyKeychainError(status))
            }
        }
    }
}
