use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A file being written; deleted when dropped unless `keep` took it.
pub(crate) struct PartFile(Option<PathBuf>);

impl PartFile {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }

    /// A name in the system's temporary folder that no other part of this process uses.
    pub(crate) fn temporary() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut random = [0_u8; 16];
        let _ = aws_lc_rs::rand::fill(&mut random);
        let suffix: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        Self::new(std::env::temp_dir().join(format!(
            "akari-{}-{number}-{suffix}.part",
            std::process::id()
        )))
    }

    pub(crate) fn path(&self) -> &Path {
        self.0.as_deref().unwrap_or(Path::new(""))
    }

    /// The file stays: the caller moves it into place.
    pub(crate) fn keep(mut self) -> PathBuf {
        self.0.take().unwrap_or_default()
    }

    /// Moves the whole file to `destination`, replacing what's there in one step. On another
    /// volume, where it can't move, it's copied over `destination`, which is removed if the copy
    /// fails partway.
    pub(crate) fn land(self, destination: &Path) -> io::Result<()> {
        match fs::rename(self.path(), destination) {
            Ok(()) => {
                self.keep();
                Ok(())
            }
            Err(err) if err.kind() == io::ErrorKind::CrossesDevices => self.copy_over(destination),
            Err(err) => Err(err),
        }
    }

    // A sandbox's save panel grants the chosen file alone: nothing can be made beside it to move.
    fn copy_over(self, destination: &Path) -> io::Result<()> {
        let mut source = fs::File::open(self.path())?;
        let mut target = fs::File::create(destination)?;
        if let Err(err) = io::copy(&mut source, &mut target) {
            drop(target);
            let _ = fs::remove_file(destination);
            return Err(err);
        }
        Ok(())
    }
}

impl Drop for PartFile {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::tests::TempDir;

    #[test]
    fn a_dropped_part_is_deleted_and_a_kept_one_stays() {
        let dir = TempDir::new();
        let dropped = PartFile::new(dir.path().join("dropped.part"));
        std::fs::write(dropped.path(), b"half").unwrap();
        let kept = PartFile::new(dir.path().join("kept.part"));
        std::fs::write(kept.path(), b"whole").unwrap();

        drop(dropped);
        let kept = kept.keep();

        assert!(!dir.path().join("dropped.part").exists());
        assert_eq!(std::fs::read(kept).unwrap(), b"whole");
    }

    #[test]
    fn temporary_parts_are_in_the_systems_folder_and_never_share_a_name() {
        let first = PartFile::temporary().keep();
        let second = PartFile::temporary().keep();

        assert_eq!(first.parent(), Some(std::env::temp_dir().as_path()));
        assert_ne!(first, second);
    }

    // A whole part and the file it replaces, in one folder.
    fn written(dir: &TempDir, bytes: &[u8]) -> (PartFile, PathBuf) {
        let part = PartFile::new(dir.path().join("0.part"));
        std::fs::write(part.path(), bytes).unwrap();
        let destination = dir.path().join("photo.png");
        std::fs::write(&destination, b"the old file").unwrap();
        (part, destination)
    }

    #[test]
    fn a_landed_part_replaces_its_destination() {
        let dir = TempDir::new();
        let (part, destination) = written(&dir, b"the original");
        let path = part.path().to_path_buf();

        part.land(&destination).unwrap();

        assert_eq!(std::fs::read(&destination).unwrap(), b"the original");
        assert!(!path.exists());
    }

    #[test]
    fn a_copied_part_replaces_its_destination_and_goes() {
        let dir = TempDir::new();
        let (part, destination) = written(&dir, b"the original");
        let path = part.path().to_path_buf();

        part.copy_over(&destination).unwrap();

        assert_eq!(std::fs::read(&destination).unwrap(), b"the original");
        assert!(!path.exists());
    }

    #[test]
    fn a_copy_without_its_part_leaves_the_destination_as_it_was() {
        let dir = TempDir::new();
        let (part, destination) = written(&dir, b"the original");
        std::fs::remove_file(part.path()).unwrap();

        assert!(part.copy_over(&destination).is_err());

        assert_eq!(std::fs::read(&destination).unwrap(), b"the old file");
    }

    #[test]
    fn a_copy_that_fails_once_it_began_leaves_no_destination() {
        let dir = TempDir::new();
        let (part, destination) = written(&dir, b"the original");
        // A folder opens as a file does, and its first read fails.
        std::fs::remove_file(part.path()).unwrap();
        std::fs::create_dir(part.path()).unwrap();

        assert!(part.copy_over(&destination).is_err());

        assert!(!destination.exists());
    }

    #[cfg(unix)]
    #[test]
    #[cfg_attr(
        not(target_os = "linux"),
        ignore = "needs a second file system, /dev/shm on Linux"
    )]
    fn a_part_lands_on_another_file_system_by_a_copy() {
        use std::os::unix::fs::MetadataExt as _;

        let dir = TempDir::new();
        let (part, _) = written(&dir, b"the original");
        let path = part.path().to_path_buf();
        let other =
            TempDir::at(Path::new("/dev/shm").join(format!("akari-part-{}", std::process::id())));
        std::fs::create_dir_all(other.path()).unwrap();
        let destination = other.path().join("photo.png");
        std::fs::write(&destination, b"the old file").unwrap();
        assert_ne!(
            std::fs::metadata(dir.path()).unwrap().dev(),
            std::fs::metadata(other.path()).unwrap().dev()
        );

        part.land(&destination).unwrap();

        assert_eq!(std::fs::read(&destination).unwrap(), b"the original");
        assert!(!path.exists());
    }
}
