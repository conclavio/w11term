use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    mem::offset_of,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::Path,
    ptr,
};
use windows::{
    Win32::{
        Foundation::{GENERIC_READ, GENERIC_WRITE, HANDLE, HLOCAL, LocalFree},
        Security::{
            ACCESS_ALLOWED_ACE, ACE_HEADER, ACL,
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
                SE_FILE_OBJECT,
            },
            DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetSecurityDescriptorControl,
            GetSecurityDescriptorOwner, GetSidSubAuthorityCount, IsValidAcl, IsValidSid,
            IsWellKnownSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
            SE_DACL_PROTECTED, SECURITY_ATTRIBUTES, SID, WinLocalSystemSid,
        },
        Storage::FileSystem::{
            CreateFileW, DELETE, FILE_ALL_ACCESS, FILE_ATTRIBUTE_NORMAL,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_NONE, OPEN_ALWAYS,
        },
        System::SystemServices::ACCESS_ALLOWED_ACE_TYPE,
    },
    core::PCWSTR,
};

pub(super) struct CheckpointSecurity {
    expected: Descriptor,
}

impl CheckpointSecurity {
    pub(super) fn new() -> Result<Self> {
        let sid = crate::control::security::current_user_sid()?;
        let expected = descriptor(&format!("O:{sid}D:P(A;;FA;;;SY)(A;;FA;;;{sid})"))?;
        Ok(Self { expected })
    }

    pub(super) fn open(&self, path: &Path) -> windows::core::Result<File> {
        let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.expected.as_raw().0,
            bInheritHandle: false.into(),
        };
        // OPEN_ALWAYS applies this descriptor at creation and leaves an existing file's
        // descriptor intact. Neither case truncates the checkpoint.
        let handle = unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0 | DELETE.0,
                FILE_SHARE_NONE,
                Some(&attributes),
                OPEN_ALWAYS,
                FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
                None,
            )
        }?;
        Ok(unsafe { File::from_raw_handle(handle.0) })
    }

    pub(super) fn verify(&self, file: &File) -> Result<()> {
        let mut expected_owner = PSID::default();
        let mut owner_defaulted = false.into();
        let mut owner = PSID::default();
        let mut dacl = ptr::null_mut();
        let mut actual = Descriptor(PSECURITY_DESCRIPTOR::default());
        // The owner and DACL pointers stay valid while their descriptors live.
        unsafe {
            GetSecurityDescriptorOwner(
                self.expected.as_raw(),
                &mut expected_owner,
                &mut owner_defaulted,
            )?;
            GetSecurityInfo(
                HANDLE(file.as_raw_handle()),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                Some(&mut owner),
                None,
                Some(&mut dacl),
                None,
                Some(&mut actual.0),
            )
            .ok()
            .context("Reading the partial download's Windows owner and ACL")?;
        }
        ensure!(
            !owner.0.is_null()
                && unsafe { IsValidSid(owner).as_bool() }
                && unsafe { EqualSid(owner, expected_owner).is_ok() },
            "The partial download belongs to a different Windows user"
        );
        let mut flags = 0;
        let mut revision = 0;
        unsafe { GetSecurityDescriptorControl(actual.as_raw(), &mut flags, &mut revision) }?;
        ensure!(
            flags & SE_DACL_PROTECTED.0 != 0
                && !dacl.is_null()
                && unsafe { IsValidAcl(dacl).as_bool() },
            "The partial download does not have a protected Windows ACL"
        );
        // A handle without sharing blocks other data opens. The owner and protected
        // DACL also restrict who can change the file's security and write after publication.
        verify_dacl(dacl, expected_owner)
    }
}

fn verify_dacl(dacl: *const ACL, expected_owner: PSID) -> Result<()> {
    // Only called while the valid Windows descriptor that owns this DACL is alive.
    let ace_count = unsafe { (*dacl).AceCount };
    ensure!(
        (1..=2).contains(&ace_count),
        "The partial download ACL must grant access only to the Windows user and SYSTEM"
    );
    let mut has_user = false;
    let mut has_system = false;
    for index in 0..u32::from(ace_count) {
        let mut raw = ptr::null_mut();
        unsafe { GetAce(dacl, index, &mut raw) }?;
        let header = unsafe { &*raw.cast::<ACE_HEADER>() };
        let sid_offset = offset_of!(ACCESS_ALLOWED_ACE, SidStart);
        let sid_header = offset_of!(SID, SubAuthority);
        ensure!(
            header.AceType == ACCESS_ALLOWED_ACE_TYPE as u8
                && header.AceFlags == 0
                && usize::from(header.AceSize) >= sid_offset + sid_header,
            "The partial download ACL contains an unexpected access rule"
        );
        let sid = PSID(unsafe { raw.cast::<u8>().add(sid_offset).cast() });
        let mask = unsafe { (*raw.cast::<ACCESS_ALLOWED_ACE>()).Mask };
        let count = unsafe { *GetSidSubAuthorityCount(sid) };
        ensure!(
            usize::from(header.AceSize)
                == sid_offset + sid_header + usize::from(count) * size_of::<u32>()
                && unsafe { IsValidSid(sid).as_bool() }
                && mask == FILE_ALL_ACCESS.0,
            "The partial download ACL contains an unexpected access rule"
        );
        let is_user = unsafe { EqualSid(sid, expected_owner).is_ok() };
        let is_system = unsafe { IsWellKnownSid(sid, WinLocalSystemSid).as_bool() };
        ensure!(
            is_user || is_system,
            "The partial download ACL must grant access only to the Windows user and SYSTEM"
        );
        has_user |= is_user;
        has_system |= is_system;
    }
    ensure!(
        has_user && has_system,
        "The partial download ACL must grant full access to the Windows user and SYSTEM"
    );
    Ok(())
}

pub(super) struct Descriptor(PSECURITY_DESCRIPTOR);

impl Descriptor {
    pub(super) fn as_raw(&self) -> PSECURITY_DESCRIPTOR {
        self.0
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
        }
    }
}

pub(super) fn descriptor(sddl: &str) -> Result<Descriptor> {
    let sddl: Vec<u16> = sddl.encode_utf16().chain(Some(0)).collect();
    let mut descriptor = Descriptor(PSECURITY_DESCRIPTOR::default());
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()),
            1,
            &mut descriptor.0,
            None,
        )
    }?;
    Ok(descriptor)
}
