//! Only create new keys. A removal requires an exact match and never recurses.
use anyhow::{Result, ensure};
use windows::{
    Win32::{Foundation::ERROR_FILE_NOT_FOUND, System::Registry::*},
    core::{HSTRING, PCWSTR},
};

pub(super) struct Key(pub(super) HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

impl Key {
    pub(super) fn open(parent: HKEY, path: &str) -> Result<Option<Self>> {
        let mut key = HKEY::default();
        let status =
            unsafe { RegOpenKeyExW(parent, &HSTRING::from(path), None, KEY_READ, &mut key) };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        status.ok()?;
        Ok(Some(Self(key)))
    }

    pub(super) fn create(
        parent: HKEY,
        path: &str,
        options: REG_OPEN_CREATE_OPTIONS,
    ) -> Result<Self> {
        let mut key = HKEY::default();
        let mut created = REG_CREATE_KEY_DISPOSITION::default();
        unsafe {
            RegCreateKeyExW(
                parent,
                &HSTRING::from(path),
                None,
                PCWSTR::null(),
                options,
                KEY_READ | KEY_WRITE,
                None,
                &mut key,
                Some(&mut created),
            )
            .ok()?;
        }
        let key = Self(key);
        ensure!(
            created == REG_CREATED_NEW_KEY,
            "Registration already exists"
        );
        Ok(key)
    }

    pub(super) fn delete(parent: HKEY, path: &str) -> Result<()> {
        unsafe {
            RegDeleteKeyW(parent, &HSTRING::from(path)).ok()?;
        }
        Ok(())
    }

    pub(super) fn check_size(&self, keys: u32, values: u32) -> Result<()> {
        let mut subkeys = 0;
        let mut entries = 0;
        unsafe {
            RegQueryInfoKeyW(
                self.0,
                None,
                None,
                None,
                Some(&mut subkeys),
                None,
                None,
                Some(&mut entries),
                None,
                None,
                None,
                None,
            )
            .ok()?;
        }
        ensure!(
            (subkeys, entries) == (keys, values),
            "Unexpected subkeys or values"
        );
        Ok(())
    }

    pub(super) fn read(&self, name: &str) -> Result<String> {
        let mut data = vec![0u16; 32768];
        let mut bytes = (data.len() * 2) as u32;
        unsafe {
            RegGetValueW(
                self.0,
                PCWSTR::null(),
                &HSTRING::from(name),
                RRF_RT_REG_SZ | RRF_NOEXPAND,
                None,
                Some(data.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
            .ok()?;
        }
        let units = bytes as usize / 2;
        ensure!(
            bytes.is_multiple_of(2) && units > 0 && data[units - 1] == 0,
            "Invalid registry string"
        );
        Ok(String::from_utf16(&data[..units - 1])?)
    }

    pub(super) fn write(&self, name: &str, value: &str) -> Result<()> {
        let bytes: Vec<_> = value
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        unsafe {
            RegSetValueExW(self.0, &HSTRING::from(name), None, REG_SZ, Some(&bytes)).ok()?;
        }
        Ok(())
    }
}
