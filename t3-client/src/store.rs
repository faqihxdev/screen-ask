use anyhow::{Context, Result};
use std::{fs, path::PathBuf};

pub fn home() -> PathBuf {
    std::env::var_os("T3CODE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::home_dir().expect("user profile").join(".t3"))
}

pub fn cli() -> PathBuf {
    home()
        .join("bin")
        .join(if cfg!(windows) { "t3.cmd" } else { "t3" })
}

/// Whether a connection is stored. On macOS this never asks the user, which reading it can.
pub fn stored() -> bool {
    platform::stored()
}

pub fn read() -> Option<String> {
    let bytes = platform::load().ok()?;
    let data = std::str::from_utf8(&bytes).ok()?;
    Some(data.strip_prefix("full-access\n")?.trim().to_owned()).filter(|s| !s.is_empty())
}

pub fn save(token: &str) -> Result<()> {
    platform::save(format!("full-access\n{token}").as_bytes())
        .context("Couldn’t store the local connection.")
}

pub fn running(pid: u32) -> bool {
    pid > 0 && pid <= i32::MAX as u32 && platform::running(pid)
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, LocalFree},
        Security::Cryptography::*,
        System::Threading::*,
    };

    pub fn running(pid: u32) -> bool {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return false;
            }
            let mut code = 0;
            let active = GetExitCodeProcess(handle, &mut code) != 0 && code == 259;
            CloseHandle(handle);
            active
        }
    }
    fn path() -> Result<PathBuf> {
        Ok(
            PathBuf::from(std::env::var_os("LOCALAPPDATA").context("Missing user profile")?)
                .join("ScreenAsk/session.bin"),
        )
    }

    fn crypt(data: &[u8], protect: bool) -> Result<Vec<u8>> {
        fn blob(b: &[u8]) -> CRYPT_INTEGER_BLOB {
            CRYPT_INTEGER_BLOB {
                cbData: b.len() as u32,
                pbData: b.as_ptr().cast_mut(),
            }
        }
        let entropy = fs::read(home().join("userdata/environment-id"))?;
        let mut result = CRYPT_INTEGER_BLOB::default();
        // DPAPI owns the output allocation. Both input buffers must live until it returns.
        unsafe {
            let ok = if protect {
                CryptProtectData(
                    &blob(data),
                    null(),
                    &blob(&entropy),
                    null(),
                    null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut result,
                )
            } else {
                CryptUnprotectData(
                    &blob(data),
                    null_mut(),
                    &blob(&entropy),
                    null(),
                    null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut result,
                )
            };
            anyhow::ensure!(
                ok != 0 && !result.pbData.is_null(),
                "Couldn’t unlock the ScreenAsk connection."
            );
            let bytes = std::slice::from_raw_parts(result.pbData, result.cbData as usize).to_vec();
            LocalFree(result.pbData.cast());
            Ok(bytes)
        }
    }
    pub fn stored() -> bool {
        super::read().is_some()
    }
    pub fn load() -> Result<Vec<u8>> {
        crypt(&fs::read(path()?)?, false)
    }
    pub fn save(data: &[u8]) -> Result<()> {
        let file = path()?;
        fs::create_dir_all(file.parent().unwrap())?;
        let temp = file.with_extension(uuid::Uuid::new_v4().to_string());
        fs::write(&temp, crypt(data, true)?)?;
        let result = fs::rename(&temp, file);
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        Ok(result?)
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use security_framework::{
        item::{ItemClass, ItemSearchOptions},
        passwords::{get_generic_password, set_generic_password},
    };
    use std::sync::Mutex;
    const SERVICE: &str = "dev.faqihx.screenask";
    fn account() -> Result<String> {
        Ok(fs::read_to_string(home().join("userdata/environment-id"))?
            .trim()
            .to_owned())
    }
    pub fn stored() -> bool {
        // While macOS asks the user about one read, every other Keychain call waits for the answer.
        static FOUND: Mutex<Option<String>> = Mutex::new(None);
        let Ok(account) = account() else {
            return false;
        };
        if FOUND.lock().unwrap().as_ref() == Some(&account) {
            return true;
        }
        let found = ItemSearchOptions::new()
            .class(ItemClass::generic_password())
            .service(SERVICE)
            .account(&account)
            .search()
            .is_ok();
        if found {
            *FOUND.lock().unwrap() = Some(account);
        }
        found
    }
    pub fn load() -> Result<Vec<u8>> {
        Ok(get_generic_password(SERVICE, &account()?)?)
    }
    pub fn save(data: &[u8]) -> Result<()> {
        Ok(set_generic_password(SERVICE, &account()?, data)?)
    }
    pub fn running(pid: u32) -> bool {
        unsafe { libc::kill(pid as i32, 0) == 0 }
    }
}
