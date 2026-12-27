//! Saves stores to the data folder with atomic replacement (DATA-01).

use std::path::PathBuf;

use browser_core::Storage;
use browser_core::store::atomic_write;

/// [`Storage`] on files in one folder.
#[derive(Debug, Clone)]
pub struct DiskStorage {
    dir: PathBuf,
}

impl DiskStorage {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }
}

impl Storage for DiskStorage {
    fn save(&mut self, file: &str, bytes: &[u8]) -> Result<(), String> {
        atomic_write(&self.dir.join(file), bytes).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_01_disk_storage_replaces_files_in_its_folder() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut storage = DiskStorage::new(dir.path().join("data"));
        storage
            .save("history.json", b"{\"version\":1}")
            .expect("save");
        storage
            .save("history.json", b"{\"version\":2}")
            .expect("save again");
        let path = dir.path().join("data").join("history.json");
        assert_eq!(std::fs::read(path).expect("read"), b"{\"version\":2}");
    }

    #[test]
    fn data_04_a_failed_save_reports_the_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("history.json").join("x")).expect("blocker");
        let mut storage = DiskStorage::new(dir.path().to_path_buf());
        assert!(storage.save("history.json", b"{}").is_err());
    }
}
