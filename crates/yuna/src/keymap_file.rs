//! The files that clients read the seat's keymap from.

use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, BorrowedFd};

use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, memfd_create};

/// A keymap's text in memory, with a final NUL, sealed: every client maps the same.
#[derive(Debug)]
pub(crate) struct KeymapFile {
    text: String,
    file: File,
    size: u32,
}

impl KeymapFile {
    pub(crate) fn new(text: &str) -> io::Result<KeymapFile> {
        let size = u32::try_from(text.len() + 1).map_err(io::Error::other)?;
        let file = write(text, MemfdFlags::ALLOW_SEALING)?;
        let seals = SealFlags::SEAL | SealFlags::SHRINK | SealFlags::GROW | SealFlags::WRITE;
        fcntl_add_seals(&file, seals)?;
        Ok(KeymapFile {
            text: text.to_owned(),
            file,
            size,
        })
    }

    /// How many bytes it holds, the final NUL counted.
    pub(crate) fn size(&self) -> u32 {
        self.size
    }

    /// The file that the clients share.
    pub(crate) fn shared(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }

    /// A file of a client's own. One that speaks `wl_keyboard` below version 7 may map it shared,
    /// which the kernel refuses of a sealed file; an unsealed one it could change under the others.
    pub(crate) fn own_copy(&self) -> io::Result<File> {
        write(&self.text, MemfdFlags::empty())
    }
}

fn write(text: &str, flags: MemfdFlags) -> io::Result<File> {
    let file = memfd_create("yuna-keymap", MemfdFlags::CLOEXEC | flags)?;
    let mut file = File::from(file);
    file.write_all(text.as_bytes())?;
    file.write_all(&[0])?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::FileExt;

    use super::*;

    fn read(file: &File, size: u32) -> Vec<u8> {
        let mut bytes = vec![0; size as usize];
        file.read_exact_at(&mut bytes, 0).expect("the whole file");
        bytes
    }

    #[test]
    fn the_shared_file_cannot_be_changed_and_a_copy_can() {
        let keymap = KeymapFile::new("xkb").expect("a file");
        assert_eq!(keymap.size(), 4);
        assert_eq!(read(&keymap.file, 4), b"xkb\0");
        assert!(keymap.file.write_at(b"a", 0).is_err());
        assert!(keymap.file.set_len(1).is_err());

        let copy = keymap.own_copy().expect("a copy");
        copy.write_at(b"a", 0).expect("its owner changes it");
        assert_eq!(read(&copy, 4), b"akb\0");
        assert_eq!(read(&keymap.file, 4), b"xkb\0");
    }
}
