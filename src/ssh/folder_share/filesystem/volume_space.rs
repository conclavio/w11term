use super::{Root, handle, nt_result};
use std::{
    collections::HashMap,
    fs::File,
    io,
    mem::size_of_val,
    sync::{Arc, LazyLock, Mutex, Weak},
};
use windows::{
    Wdk::{
        Storage::FileSystem::{FileFsFullSizeInformationEx, NtQueryVolumeInformationFile},
        System::SystemServices::FILE_FS_FULL_SIZE_INFORMATION_EX,
    },
    Win32::System::IO::IO_STATUS_BLOCK,
};

const MAX_RESERVE: u64 = 256 * 1024 * 1024;
const METADATA_ALLOWANCE: u64 = 64 * 1024;

type VolumeGate = Mutex<()>;

#[cfg(test)]
pub(super) type SpaceProbe = Box<dyn Fn(&File) -> io::Result<VolumeSpace> + Send + Sync>;

#[derive(Clone, Copy, Debug)]
pub(in crate::ssh::folder_share) struct VolumeSpace {
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub cluster_bytes: u64,
}

pub(super) fn volume_gate(volume_guid: &str) -> io::Result<Arc<Mutex<()>>> {
    static GATES: LazyLock<Mutex<HashMap<String, Weak<VolumeGate>>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    let key = volume_guid
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase();
    let mut gates = GATES
        .lock()
        .map_err(|_| io::Error::other("Folder-share volume lock registry failed"))?;
    if let Some(gate) = gates.get(&key).and_then(Weak::upgrade) {
        return Ok(gate);
    }
    gates.retain(|_, gate| gate.strong_count() != 0);
    let gate = Arc::new(Mutex::new(()));
    gates.insert(key, Arc::downgrade(&gate));
    Ok(gate)
}

pub(super) fn check(_root: &Root, selected: &File, planned_data: u64) -> io::Result<()> {
    #[cfg(test)]
    if let Some(probe) = &_root.test_volume_space {
        return probe(selected)?.check(planned_data);
    }
    VolumeSpace::query(selected)?.check(planned_data)
}

fn invalid_geometry() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Invalid NTFS volume allocation geometry",
    )
}

fn storage_full() -> io::Error {
    io::Error::new(
        io::ErrorKind::StorageFull,
        "Folder-share volume free-space reserve reached",
    )
}

impl VolumeSpace {
    fn query(selected: &File) -> io::Result<Self> {
        let mut info = FILE_FS_FULL_SIZE_INFORMATION_EX::default();
        let mut status = IO_STATUS_BLOCK::default();
        let length = size_of_val(&info);
        // `selected` is the synchronous directory handle pinned for this share.
        nt_result(unsafe {
            NtQueryVolumeInformationFile(
                handle(selected),
                &mut status,
                (&raw mut info).cast(),
                length as u32,
                FileFsFullSizeInformationEx,
            )
        })?;
        if status.Information != length {
            return Err(invalid_geometry());
        }
        Self::from_information(info)
    }

    fn from_information(info: FILE_FS_FULL_SIZE_INFORMATION_EX) -> io::Result<Self> {
        // Actual* describes the volume rather than the caller's NTFS quota.
        let cluster_bytes =
            u64::from(info.SectorsPerAllocationUnit) * u64::from(info.BytesPerSector);
        let volume = Self {
            total_bytes: info
                .ActualTotalAllocationUnits
                .checked_mul(cluster_bytes)
                .ok_or_else(invalid_geometry)?,
            available_bytes: info
                .ActualAvailableAllocationUnits
                .checked_mul(cluster_bytes)
                .ok_or_else(invalid_geometry)?,
            cluster_bytes,
        };
        volume.validate()?;
        Ok(volume)
    }

    fn validate(&self) -> io::Result<()> {
        if self.cluster_bytes == 0
            || self.cluster_bytes > self.total_bytes
            || self.available_bytes > self.total_bytes
        {
            return Err(invalid_geometry());
        }
        Ok(())
    }

    fn reserve(&self) -> u64 {
        (self.total_bytes / 20).min(MAX_RESERVE)
    }

    fn check(&self, planned_data: u64) -> io::Result<()> {
        self.validate()?;
        let cluster = self.cluster_bytes;
        let round_clusters = |bytes: u64| {
            bytes
                .div_ceil(cluster)
                .checked_mul(cluster)
                .ok_or_else(storage_full)
        };
        // The data range can begin at the last byte of a cluster.
        let data = if planned_data == 0 {
            0
        } else {
            round_clusters(
                planned_data
                    .checked_add(cluster - 1)
                    .ok_or_else(storage_full)?,
            )?
        };
        let metadata = round_clusters(METADATA_ALLOWANCE)?;
        let required = self
            .reserve()
            .checked_add(data)
            .and_then(|bytes| bytes.checked_add(metadata))
            .ok_or_else(storage_full)?;
        if self.available_bytes < required {
            return Err(storage_full());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_uses_actual_volume_geometry_independently_of_caller_quota() {
        let info = FILE_FS_FULL_SIZE_INFORMATION_EX {
            ActualTotalAllocationUnits: 5120,
            ActualAvailableAllocationUnits: 1024,
            CallerAvailableAllocationUnits: 1,
            SectorsPerAllocationUnit: 8,
            BytesPerSector: 512,
            ..Default::default()
        };
        let volume = VolumeSpace::from_information(info).unwrap();
        assert_eq!(volume.cluster_bytes, 4096);
        assert_eq!(volume.total_bytes, 20 * 1024 * 1024);
        assert_eq!(volume.available_bytes, 4 * 1024 * 1024);
        assert_eq!(volume.reserve(), 1024 * 1024);
        let large = VolumeSpace {
            total_bytes: 20 * 1024 * 1024 * 1024,
            ..volume
        };
        assert_eq!(large.reserve(), 256 * 1024 * 1024);
        assert!(volume.check(4096).is_ok());
    }

    #[test]
    fn reserve_charges_metadata_and_a_possibly_unaligned_data_range() {
        let mut volume = VolumeSpace {
            total_bytes: 20 * 1024 * 1024,
            available_bytes: 1024 * 1024 + 64 * 1024 + 8192,
            cluster_bytes: 4096,
        };
        assert!(volume.check(4096).is_ok());
        volume.available_bytes -= 1;
        assert_eq!(
            volume.check(4096).unwrap_err().kind(),
            io::ErrorKind::StorageFull
        );
        volume.available_bytes = volume.reserve() + 64 * 1024;
        assert!(volume.check(0).is_ok());
        assert_eq!(
            volume.check(1).unwrap_err().kind(),
            io::ErrorKind::StorageFull
        );
        assert_eq!(
            volume.check(u64::MAX).unwrap_err().kind(),
            io::ErrorKind::StorageFull
        );
        volume.available_bytes -= 1;
        assert_eq!(
            volume.check(0).unwrap_err().kind(),
            io::ErrorKind::StorageFull
        );
    }

    #[test]
    fn invalid_or_overflowing_geometry_is_rejected() {
        let info = FILE_FS_FULL_SIZE_INFORMATION_EX {
            ActualTotalAllocationUnits: 512,
            ActualAvailableAllocationUnits: 128,
            SectorsPerAllocationUnit: 8,
            BytesPerSector: 512,
            ..Default::default()
        };
        for invalid in [
            FILE_FS_FULL_SIZE_INFORMATION_EX {
                BytesPerSector: 0,
                ..info
            },
            FILE_FS_FULL_SIZE_INFORMATION_EX {
                ActualAvailableAllocationUnits: 513,
                ..info
            },
            FILE_FS_FULL_SIZE_INFORMATION_EX {
                ActualTotalAllocationUnits: u64::MAX,
                ..info
            },
        ] {
            assert_eq!(
                VolumeSpace::from_information(invalid).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
    }

    #[test]
    fn volume_aliases_share_a_gate_without_retaining_it() {
        let first = volume_gate(r"\\?\Volume{deaf0000-0000-0000-0000-00000000beef}\").unwrap();
        let alias = volume_gate(r"\\?\VOLUME{DEAF0000-0000-0000-0000-00000000BEEF}").unwrap();
        let other = volume_gate(r"\\?\Volume{deaf0000-0000-0000-0000-00000000feed}\").unwrap();
        assert!(Arc::ptr_eq(&first, &alias));
        assert!(!Arc::ptr_eq(&first, &other));
        let retired = Arc::downgrade(&first);
        drop(first);
        assert!(retired.upgrade().is_some());
        drop(alias);
        assert!(retired.upgrade().is_none());
        let replacement =
            volume_gate(r"\\?\Volume{deaf0000-0000-0000-0000-00000000beef}\").unwrap();
        assert!(!Weak::ptr_eq(&retired, &Arc::downgrade(&replacement)));
    }
}
