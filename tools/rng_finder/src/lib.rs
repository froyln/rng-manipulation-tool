//! Shared Minecraft 1.12.2 schematic assembly.
#[cfg(unix)]
mod pipe;
#[cfg(unix)]
pub use pipe::InterruptiblePipe;
mod schematic;
pub use schematic::{decode as decode_schematic, finish, finish_with_checkpoint, Layout, Mode};

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

/// Track exclusive creations until all component and combined files are complete.
#[derive(Default)]
pub struct OutputFiles(Vec<(PathBuf, fs::File)>);

impl OutputFiles {
    pub fn create(&mut self, path: &Path, data: impl AsRef<[u8]>) -> io::Result<()> {
        let file = fs::File::create_new(path)?;
        self.0.push((path.to_owned(), file));
        let (_, file) = self.0.last_mut().unwrap();
        file.write_all(data.as_ref())?;
        file.sync_all()
    }

    pub fn commit(mut self) {
        self.0.clear();
    }
}

impl Drop for OutputFiles {
    fn drop(&mut self) {
        for (path, file) in self.0.drain(..).rev() {
            if let Err(error) = rollback(&path, file) {
                if error.kind() != io::ErrorKind::NotFound {
                    eprintln!("Could not roll back {}: {error}", path.display());
                }
            }
        }
    }
}

// Keep the original descriptor open until rollback so its inode cannot be reused.
fn rollback(path: &Path, file: fs::File) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let opened = file.metadata()?;
        let current = path.symlink_metadata()?;
        if (opened.dev(), opened.ino()) != (current.dev(), current.ino()) {
            return Err(io::Error::other("Output file was replaced."));
        }
    }
    #[cfg(not(unix))]
    drop(file);
    fs::remove_file(path)
}
