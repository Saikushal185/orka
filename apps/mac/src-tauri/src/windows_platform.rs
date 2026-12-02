mod credentials;

use std::{
    ffi::OsStr,
    fs::{self, File, Metadata, OpenOptions},
    io,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, Prefix},
    ptr::null,
};
use tempfile::NamedTempFile;
use windows_sys::Win32::{
    Storage::FileSystem::{
        GetFileInformationByHandle, GetVolumeInformationByHandleW, MoveFileExW,
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, MOVEFILE_REPLACE_EXISTING,
        MOVEFILE_WRITE_THROUGH,
    },
    UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
};

pub(crate) use credentials::credential;

fn wide(value: &OsStr) -> io::Result<Vec<u16>> {
    let mut units: Vec<u16> = value.encode_wide().collect();
    if units.contains(&0) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Embedded NUL"));
    }
    units.push(0);
    Ok(units)
}

pub(crate) fn is_reparse_point(metadata: &Metadata) -> bool {
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

pub(crate) fn file_identity(path: &Path) -> io::Result<(u64, u64)> {
    let path = std::path::absolute(path)?;
    if !matches!(
        path.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    ) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Use a directory on a local NTFS drive",
        ));
    }
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    opened_file_identity(&file)
}

pub(crate) fn opened_file_identity(file: &File) -> io::Result<(u64, u64)> {
    let handle = file.as_raw_handle();
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // The borrowed handle remains open for both synchronous calls.
    if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Reparse points are unsupported",
        ));
    }
    let mut filesystem = [0u16; 32];
    if unsafe {
        GetVolumeInformationByHandleW(
            handle,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            filesystem.as_mut_ptr(),
            filesystem.len() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // The volume serial and 64-bit file index identify an NTFS file for its lifetime.
    if !filesystem.starts_with(&[b'N' as u16, b'T' as u16, b'F' as u16, b'S' as u16, 0]) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Use a directory on a local NTFS drive",
        ));
    }
    Ok((
        u64::from(info.dwVolumeSerialNumber),
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    ))
}

pub(crate) fn persist_file(staged: NamedTempFile, destination: &Path) -> io::Result<()> {
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty());
    let parent =
        parent.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Missing parent"))?;
    let name = destination
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Missing file name"))?;
    // Canonicalize the parent so long paths use Windows extended-length syntax.
    // Keep the final name literal so replacement never follows a destination link.
    let destination = fs::canonicalize(parent)?.join(name);
    match fs::symlink_metadata(&destination) {
        Ok(metadata) if is_reparse_point(&metadata) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Destination is a reparse point",
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let staged = staged.into_temp_path();
    let source = wide(fs::canonicalize(&staged)?.as_os_str())?;
    let target = wide(destination.as_os_str())?;
    // Both terminated paths remain allocated until the same-volume move returns.
    if unsafe {
        MoveFileExW(
            source.as_ptr(),
            target.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(crate) fn open_default(target: &OsStr) -> io::Result<()> {
    let target = wide(target)?;
    // Pass the target as a shell item. No executable arguments or command interpreter.
    let outcome = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            windows_sys::w!("open"),
            target.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if outcome > 32 {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "Windows could not open the requested item (code {outcome})"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn ntfs_identity_survives_edits_case_changes_and_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let original = directory.path().join("résumé initial.txt");
        fs::write(&original, b"a").unwrap();
        let identity = file_identity(&original).unwrap();
        fs::write(&original, b"changed bytes\r\n").unwrap();
        assert_eq!(file_identity(&original).unwrap(), identity);
        let renamed = directory.path().join("RÉSUMÉ INITIAL.txt");
        fs::rename(&original, &renamed).unwrap();
        let file = File::open(&renamed).unwrap();
        assert_eq!(opened_file_identity(&file).unwrap(), identity);
        assert_eq!(file_identity(&renamed).unwrap(), identity);

        let replacement = directory.path().join("replacement");
        fs::write(&replacement, b"other file").unwrap();
        assert_ne!(file_identity(&replacement).unwrap(), identity);
        drop(file);
        fs::rename(replacement, &renamed).unwrap();
        assert_ne!(file_identity(&renamed).unwrap(), identity);
    }

    #[test]
    fn atomic_replace_preserves_bytes_while_destination_denies_delete() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("résumé cache");
        fs::write(&target, b"initial").unwrap();
        let locked = OpenOptions::new()
            .read(true)
            .share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ)
            .open(&target)
            .unwrap();
        let stage = |bytes: &[u8]| {
            let mut file = NamedTempFile::new_in(directory.path()).unwrap();
            file.write_all(bytes).unwrap();
            file.as_file().sync_all().unwrap();
            file
        };
        assert!(persist_file(stage(b"first"), &target).is_err());
        drop(locked);
        assert_eq!(fs::read(&target).unwrap(), b"initial");
        persist_file(stage(b"second"), &target).unwrap();
        assert_eq!(fs::read(target).unwrap(), b"second");
    }
}
