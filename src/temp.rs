use crate::common::{AppResult, error};
use std::{
    env, fs,
    fs::OpenOptions,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) struct TemporaryFile(pub(crate) PathBuf);

pub(crate) struct TemporaryDirectory(Option<PathBuf>);

impl Drop for TemporaryFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

impl TemporaryDirectory {
    pub(crate) fn create() -> AppResult<Self> {
        let parent = env::temp_dir();
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        for attempt in 0..10 {
            let path = parent.join(format!(
                "arxiv-paper-md-{}-{stamp}-{attempt}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(Some(path))),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
        Err(error(
            "Could not create a unique temporary extraction directory.",
        ))
    }

    pub(crate) fn path(&self) -> &Path {
        self.0.as_deref().expect("temporary directory is active")
    }

    pub(crate) fn cleanup(mut self) -> std::io::Result<()> {
        if let Some(path) = self.0.take() {
            fs::remove_dir_all(path)?;
        }
        Ok(())
    }
}

impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_dir_all(path);
        }
    }
}

pub(crate) fn create_temp_file(directory: &Path, extension: &str) -> AppResult<TemporaryFile> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    for attempt in 0..10 {
        let path = directory.join(format!(
            ".pandoc-{}-{stamp}-{attempt}.{extension}",
            std::process::id()
        ));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => return Ok(TemporaryFile(path)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Err(error("Could not create a unique temporary file."))
}
