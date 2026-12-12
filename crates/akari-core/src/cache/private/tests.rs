#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::super::Cache;
use super::super::tests::TempDir;
use crate::model::UserId;

const ME: u64 = 1;

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn cache_files(path: &Path) -> Vec<PathBuf> {
    ["", "-wal", "-shm"]
        .iter()
        .map(|suffix| with_suffix(path, suffix))
        .collect()
}

#[test]
fn a_new_cache_is_private_to_its_user() {
    let dir = TempDir::new();
    let folder = dir.path().join("Cache");
    let path = folder.join(format!("{ME}.sqlite"));

    let _cache = Cache::open(&path, UserId::new(ME)).unwrap();

    assert_eq!(mode(&folder), 0o700);
    for file in cache_files(&path) {
        assert!(file.exists(), "{}", file.display());
        assert_eq!(mode(&file), 0o600, "{}", file.display());
    }
}

#[test]
fn an_existing_cache_is_made_private() {
    let dir = TempDir::new();
    let path = dir.file(ME);
    drop(Cache::open(&path, UserId::new(ME)).unwrap());
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    for file in cache_files(&path) {
        if !file.exists() {
            fs::write(&file, b"").unwrap();
        }
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    }

    let _cache = Cache::open(&path, UserId::new(ME)).unwrap();

    assert_eq!(mode(dir.path()), 0o700);
    for file in cache_files(&path) {
        assert_eq!(mode(&file), 0o600, "{}", file.display());
    }
}

#[test]
fn a_rebuilt_cache_is_private_too() {
    let dir = TempDir::new();
    let path = dir.file(ME);
    fs::write(&path, b"not a database").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();

    let opened = Cache::open_or_rebuild(&path, UserId::new(ME)).unwrap();

    assert!(opened.discarded.is_some());
    for file in cache_files(&path) {
        assert_eq!(mode(&file), 0o600, "{}", file.display());
    }
}

#[test]
fn folders_the_cache_creates_are_private_from_the_start() {
    let dir = TempDir::new();
    let outer = dir.path().join("Akari");
    let folder = outer.join("Cache");

    let _cache = Cache::open(&folder.join(format!("{ME}.sqlite")), UserId::new(ME)).unwrap();

    assert_eq!(mode(&outer), 0o700);
    assert_eq!(mode(&folder), 0o700);
}

#[test]
fn a_read_only_cache_of_another_schema_is_rebuilt() {
    let dir = TempDir::new();
    let path = dir.file(ME);
    let old = rusqlite::Connection::open(&path).unwrap();
    old.execute_batch("CREATE TABLE old (x); PRAGMA user_version = 999;")
        .unwrap();
    drop(old);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
    // Root ignores the permissions, so there is nothing to test.
    if fs::OpenOptions::new().write(true).open(&path).is_ok() {
        return;
    }

    let opened = Cache::open_or_rebuild(&path, UserId::new(ME)).unwrap();

    assert_eq!(opened.discarded, Some(super::super::Discarded::OtherSchema));
    assert_eq!(mode(&path), 0o600);
}
