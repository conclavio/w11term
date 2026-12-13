//! Read the Windows ACEs that store a mask immediately followed by a SID.
use anyhow::{Context, Result, ensure};
use std::{
    ffi::c_void,
    mem::offset_of,
    ptr::{self, NonNull},
};
use windows::Win32::{
    Security::{ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, GetAce, IsValidSid, PSID, SID},
    System::SystemServices::{ACCESS_ALLOWED_ACE_TYPE, SYSTEM_MANDATORY_LABEL_ACE_TYPE},
};

#[derive(Debug)]
pub(crate) struct SidAce {
    pub flags: u8,
    pub mask: u32,
    pub sid: PSID,
}

/// # Safety
/// The caller must supply a valid Windows ACL and keep its descriptor alive
/// and unchanged until the last use of the returned SID.
pub(crate) unsafe fn sid_ace(acl: *const ACL, index: u32, kind: u32) -> Result<SidAce> {
    let mut raw = ptr::null_mut();
    unsafe { GetAce(acl, index, &mut raw)? };
    // GetAce returns the address of an entry in the validated ACL.
    unsafe { decode(raw, kind) }
}

// A non-null pointer must point to a DWORD-aligned Windows ACE covering
// its declared AceSize. Only the header is common to all kinds of ACE.
unsafe fn decode(raw: *mut c_void, kind: u32) -> Result<SidAce> {
    let entry = NonNull::new(raw).context("Windows returned a null ACL entry")?;
    let header = unsafe { entry.cast::<ACE_HEADER>().as_ref() };
    let size = usize::from(header.AceSize);
    const SID_OFFSET: usize = offset_of!(ACCESS_ALLOWED_ACE, SidStart);
    const SID_HEADER: usize = offset_of!(SID, SubAuthority);
    ensure!(
        matches!(
            kind,
            ACCESS_ALLOWED_ACE_TYPE | SYSTEM_MANDATORY_LABEL_ACE_TYPE
        ) && u32::from(header.AceType) == kind
            && size >= SID_OFFSET + SID_HEADER,
        "Unexpected Windows ACL entry type or size"
    );
    // Both accepted layouts have a DWORD mask and a variable-length SID.
    // Bound the SID array before Windows reads it, even for a malformed entry.
    let sid = unsafe { entry.byte_add(SID_OFFSET) };
    let count = unsafe {
        sid.byte_add(offset_of!(SID, SubAuthorityCount))
            .cast::<u8>()
            .read()
    };
    ensure!(
        size == SID_OFFSET + SID_HEADER + usize::from(count) * size_of::<u32>(),
        "Invalid Windows ACL entry SID length"
    );
    let sid = PSID(sid.as_ptr());
    ensure!(
        unsafe { IsValidSid(sid).as_bool() },
        "Invalid Windows ACL entry SID"
    );
    let mask = unsafe {
        entry
            .byte_add(offset_of!(ACCESS_ALLOWED_ACE, Mask))
            .cast::<u32>()
            .read()
    };
    Ok(SidAce {
        flags: header.AceFlags,
        mask,
        sid,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_truncated_and_inconsistent_entries() {
        let kind = ACCESS_ALLOWED_ACE_TYPE;
        assert!(unsafe { decode(ptr::null_mut(), kind) }.is_err());
        let mut words = [0u32; 4];
        let raw = words.as_mut_ptr().cast::<c_void>();
        let header = raw.cast::<ACE_HEADER>();
        unsafe {
            (*header).AceType = kind as u8;
            (*header).AceSize = size_of::<ACE_HEADER>() as u16;
            assert!(decode(raw, kind).is_err());
            (*header).AceSize = size_of_val(&words) as u16;
            raw.byte_add(
                offset_of!(ACCESS_ALLOWED_ACE, SidStart) + offset_of!(SID, SubAuthorityCount),
            )
            .cast::<u8>()
            .write(1);
            assert!(
                decode(raw, kind)
                    .unwrap_err()
                    .to_string()
                    .contains("SID length")
            );
        }
    }
}
