use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

const FILE: u32 = 0o600;

// The cache holds message text from DMs and private servers: only its user may read it.
pub(super) fn folder(directory: &Path) -> io::Result<()> {
    create_folders(directory)?;
    owner_only(directory).unwrap_or_else(|err| warn(directory, &err));
    Ok(())
}

// A missing database is created here, so SQLite never makes it with the umask's mode; its WAL and
// shared-memory files take the database's mode, and older ones are tightened.
pub(super) fn files(database: &Path) -> io::Result<()> {
    match create(database) {
        Err(err) if err.kind() != io::ErrorKind::AlreadyExists => return Err(err),
        _ => {}
    }
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let path = with_suffix(database, suffix);
        if path.exists() {
            owner_only(&path).unwrap_or_else(|err| warn(&path, &err));
        }
    }
    Ok(())
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn warn(path: &Path, err: &io::Error) {
    tracing::warn!(target: super::LOG, path = %path.display(), error = %err, "cache file left readable by others");
}

// Takes the group's and others' bits away and leaves the owner's as they are: a folder the user
// made read-only stays read-only.
#[cfg(unix)]
fn owner_only(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(path)?.permissions().mode();
    if mode & 0o077 == 0 {
        return Ok(());
    }
    fs::set_permissions(path, fs::Permissions::from_mode(mode & !0o077))
}

#[cfg(unix)]
fn create_folders(directory: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
}

#[cfg(unix)]
fn create(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(FILE)
        .open(path)
        .map(drop)
}

#[cfg(not(unix))]
fn owner_only(_: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(not(unix))]
fn create_folders(directory: &Path) -> io::Result<()> {
    fs::create_dir_all(directory)
}

#[cfg(not(unix))]
fn create(path: &Path) -> io::Result<()> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map(drop)
}

#[cfg(test)]
mod tests;
