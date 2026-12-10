//! Bounded reads for user-selected profile and audio files.
use std::{
    fs::{File, OpenOptions},
    io::{self, Read},
    path::Path,
};

pub const MAX_PROFILE_BYTES: usize = 1024 * 1024;
pub const MAX_IMPORT_BYTES: usize = 256 * 1024 * 1024;

pub fn open_regular(path: &Path, limit: usize) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Expected a regular file within the size limit",
        ));
    }
    Ok(file)
}

pub fn read_bytes(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let file = open_regular(path, limit)?;
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "File exceeds the size limit",
        ));
    }
    Ok(bytes)
}

pub fn read_text(path: &Path, limit: usize) -> io::Result<String> {
    String::from_utf8(read_bytes(path, limit)?)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Expected UTF-8 text"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regular_reads_enforce_type_and_size() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("text");
        std::fs::write(&path, "hello").unwrap();
        assert_eq!(read_text(&path, 5).unwrap(), "hello");
        assert!(read_text(&path, 4).is_err());
        assert!(read_bytes(temp.path(), 100).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn fifo_reads_return_without_a_writer() {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("fifo");
        let name = CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: name is a valid NUL-terminated pathname in the temporary directory.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert!(read_bytes(&path, 100).is_err());
        assert!(crate::parse_file(&path).is_err());
    }
}
