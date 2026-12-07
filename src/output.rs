use crate::common::{AppResult, error};
use std::path::{Component, Path, PathBuf};

pub(crate) fn media_dir_for(output_file: &Path) -> AppResult<PathBuf> {
    let output_root = output_file
        .parent()
        .ok_or_else(|| error("Output file has no parent directory."))?;
    let folder_name = output_file
        .file_stem()
        .ok_or_else(|| error("Output file has no file name."))?;
    Ok(output_root.join(folder_name))
}

pub(crate) fn relative_path(from: &Path, to: &Path) -> AppResult<PathBuf> {
    let from = from.canonicalize()?;
    let to = to.canonicalize()?;
    let from_components = from.components().collect::<Vec<_>>();
    let to_components = to.components().collect::<Vec<_>>();
    let common = from_components
        .iter()
        .zip(&to_components)
        .take_while(|(left, right)| left == right)
        .count();
    if common == 0
        || matches!(
            from_components.first(),
            Some(Component::Prefix(_)) | Some(Component::RootDir)
        ) && from_components.first() != to_components.first()
    {
        return Err(error(
            "Source and output must be on the same filesystem root.",
        ));
    }
    let mut relative = PathBuf::new();
    for _ in common..from_components.len() {
        relative.push("..");
    }
    for component in &to_components[common..] {
        relative.push(component.as_os_str());
    }
    Ok(relative)
}
