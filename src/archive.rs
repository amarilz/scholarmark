use crate::common::{AppResult, error};
use flate2::read::GzDecoder;
use std::{
    fs::{self, File},
    path::{Component, Path, PathBuf},
};
use tar::Archive;

pub(crate) fn extract_archive(archive_path: &Path, destination: &Path) -> AppResult<()> {
    let file = File::open(archive_path)?;
    let mut archive = Archive::new(GzDecoder::new(file));
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        if path.is_absolute()
            || path.components().any(|component| {
                matches!(
                    component,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(error(format!(
                "Archive contains an unsafe path: {}",
                path.display()
            )));
        }
        let kind = entry.header().entry_type();
        if kind.is_symlink() || kind.is_hard_link() {
            return Err(error(format!(
                "Archive links are not supported: {}",
                path.display()
            )));
        }
        if !entry.unpack_in(destination)? {
            return Err(error(format!(
                "Archive path escapes the temporary directory: {}",
                path.display()
            )));
        }
    }
    Ok(())
}

pub(crate) fn collect_tex_files(directory: &Path, files: &mut Vec<PathBuf>) -> AppResult<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            collect_tex_files(&entry.path(), files)?;
        } else if kind.is_file()
            && entry
                .path()
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("tex"))
        {
            files.push(entry.path());
        }
    }
    Ok(())
}
