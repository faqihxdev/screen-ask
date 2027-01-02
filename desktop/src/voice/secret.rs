//! Secure storage for the optional Gemini API key.
//! Windows uses DPAPI in `%LOCALAPPDATA%\ScreenAsk\gemini-key.bin`; macOS uses Keychain
//! with an attribute-only existence check cached in memory so Settings never prompts.

use anyhow::{Context, Result, ensure};
use std::sync::Mutex;

/// Isolated in-memory key store used during `--check-ui` so smoke tests never touch the
/// owner's real DPAPI file or macOS Keychain entry.
static MOCK_KEY: Mutex<Option<String>> = Mutex::new(None);

pub fn has_key() -> bool {
    if crate::smoke_test() {
        return MOCK_KEY.lock().unwrap().is_some();
    }
    platform::has_key()
}

pub fn read_key() -> Option<String> {
    if crate::smoke_test() {
        return MOCK_KEY.lock().unwrap().clone();
    }
    platform::read_key()
}

pub fn write_key(key: &str) -> Result<()> {
    let trimmed = key.trim();
    ensure!(!trimmed.is_empty(), "Paste your Gemini API key.");
    if crate::smoke_test() {
        *MOCK_KEY.lock().unwrap() = Some(trimmed.to_owned());
        return Ok(());
    }
    platform::write_key(trimmed)
}

pub fn delete_key() -> Result<()> {
    if crate::smoke_test() {
        *MOCK_KEY.lock().unwrap() = None;
        return Ok(());
    }
    platform::delete_key()
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{env, fs, io, path::PathBuf};
    use windows::{
        Win32::{
            Foundation::{HLOCAL, LocalFree},
            Security::Cryptography::{
                CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
            },
        },
        core::PCWSTR,
    };

    const ENTROPY: &[u8] = b"screenask-gemini-key-v1";

    fn path() -> Option<PathBuf> {
        let base = env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
        Some(base.join("ScreenAsk").join("gemini-key.bin"))
    }

    pub fn has_key() -> bool {
        path().is_some_and(|p| p.is_file())
    }

    pub fn read_key() -> Option<String> {
        let cipher = fs::read(path()?).ok()?;
        let plain = unprotect(&cipher).ok()?;
        let value = String::from_utf8(plain).ok()?;
        let trimmed = value.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    }

    pub fn write_key(key: &str) -> Result<()> {
        let path = path().context("Local app data folder unavailable.")?;
        let parent = path.parent().context("No settings folder.")?;
        fs::create_dir_all(parent).context("Couldn’t create ScreenAsk data folder.")?;
        let cipher = protect(key.as_bytes())?;
        let temp = path.with_extension("bin.tmp");
        let saved = fs::write(&temp, &cipher).and_then(|()| fs::rename(&temp, &path));
        if saved.is_err() {
            let _ = fs::remove_file(&temp);
        }
        saved.context("Couldn’t save API key.")
    }

    pub fn delete_key() -> Result<()> {
        let Some(path) = path() else {
            return Ok(());
        };
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err).context("Couldn’t remove API key."),
        }
    }

    pub(super) fn protect(plain: &[u8]) -> Result<Vec<u8>> {
        let mut input = plain.to_vec();
        let mut entropy = ENTROPY.to_vec();
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: input.len() as u32,
            pbData: input.as_mut_ptr(),
        };
        let entropy_blob = CRYPT_INTEGER_BLOB {
            cbData: entropy.len() as u32,
            pbData: entropy.as_mut_ptr(),
        };
        let mut out_blob = CRYPT_INTEGER_BLOB::default();
        unsafe {
            CryptProtectData(
                &in_blob,
                PCWSTR::null(),
                Some(&entropy_blob),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
            .context("Couldn’t encrypt API key.")?;
            let bytes =
                std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec();
            let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
            Ok(bytes)
        }
    }

    pub(super) fn unprotect(cipher: &[u8]) -> Result<Vec<u8>> {
        let mut input = cipher.to_vec();
        let mut entropy = ENTROPY.to_vec();
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: input.len() as u32,
            pbData: input.as_mut_ptr(),
        };
        let entropy_blob = CRYPT_INTEGER_BLOB {
            cbData: entropy.len() as u32,
            pbData: entropy.as_mut_ptr(),
        };
        let mut out_blob = CRYPT_INTEGER_BLOB::default();
        unsafe {
            CryptUnprotectData(
                &in_blob,
                None,
                Some(&entropy_blob),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
            .context("Couldn’t decrypt API key.")?;
            let bytes =
                std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec();
            let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
            Ok(bytes)
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use security_framework::{
        item::{ItemClass, ItemSearchOptions, Limit},
        passwords::{
            PasswordOptions, delete_generic_password, generic_password, set_generic_password,
        },
    };

    const SERVICE: &str = "dev.faqihx.screenask";
    const ACCOUNT: &str = "gemini-api-key";
    const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

    static HAS_KEY: Mutex<Option<bool>> = Mutex::new(None);

    pub fn has_key() -> bool {
        let mut cached = HAS_KEY.lock().unwrap();
        if let Some(present) = *cached {
            return present;
        }
        let mut opts = ItemSearchOptions::new();
        opts.class(ItemClass::generic_password())
            .service(SERVICE)
            .account(ACCOUNT)
            .load_attributes(true)
            .limit(Limit::Max(1));
        let present = opts.search().is_ok_and(|items| !items.is_empty());
        *cached = Some(present);
        present
    }

    pub fn read_key() -> Option<String> {
        let opts = PasswordOptions::new_generic_password(SERVICE, ACCOUNT);
        match generic_password(opts) {
            Ok(bytes) => {
                *HAS_KEY.lock().unwrap() = Some(true);
                let value = String::from_utf8(bytes).ok()?;
                let trimmed = value.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_owned())
            }
            Err(err) => {
                if err.code() == ERR_SEC_ITEM_NOT_FOUND {
                    *HAS_KEY.lock().unwrap() = Some(false);
                }
                None
            }
        }
    }

    pub fn write_key(key: &str) -> Result<()> {
        set_generic_password(SERVICE, ACCOUNT, key.as_bytes())
            .context("Couldn’t save API key in Keychain.")?;
        *HAS_KEY.lock().unwrap() = Some(true);
        Ok(())
    }

    pub fn delete_key() -> Result<()> {
        match delete_generic_password(SERVICE, ACCOUNT) {
            Ok(()) => {
                *HAS_KEY.lock().unwrap() = Some(false);
                Ok(())
            }
            Err(err) if err.code() == ERR_SEC_ITEM_NOT_FOUND => {
                *HAS_KEY.lock().unwrap() = Some(false);
                Ok(())
            }
            Err(err) => Err(err).context("Couldn’t remove API key from Keychain."),
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn dpapi_round_trip_encrypts_and_decrypts() {
        let secret = b"AIza-test-screenask-key";
        let cipher = super::platform::protect(secret).unwrap();
        assert_ne!(cipher, secret);
        let plain = super::platform::unprotect(&cipher).unwrap();
        assert_eq!(plain, secret);
    }
}
