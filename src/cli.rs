use crate::common::{AppResult, error};
use std::{env, ffi::OsString, path::PathBuf};

pub(crate) struct Arguments {
    pub(crate) source: Option<PathBuf>,
    pub(crate) archive: Option<PathBuf>,
    pub(crate) output_root: PathBuf,
    pub(crate) bibliography: Option<PathBuf>,
}

pub(crate) fn parse_arguments() -> AppResult<Arguments> {
    let mut source = None;
    let mut archive = None;
    let mut output_root = env::current_dir()?;
    let mut bibliography = None;
    let mut args = env::args_os().skip(1);

    while let Some(argument) = args.next() {
        let name = argument.to_string_lossy();
        match name.as_ref() {
            "--source" => source = Some(PathBuf::from(next_value(&mut args, "--source")?)),
            "--archive" => archive = Some(PathBuf::from(next_value(&mut args, "--archive")?)),
            "--output-root" => output_root = PathBuf::from(next_value(&mut args, "--output-root")?),
            "--bibliography" => {
                bibliography = Some(PathBuf::from(next_value(&mut args, "--bibliography")?))
            }
            "--help" | "-h" => {
                println!(
                    "Usage: arxiv-paper-md [--archive FILE.tar.gz | --source FILE.tex] \
                     [--output-root DIR] [--bibliography FILE.bbl]"
                );
                std::process::exit(0);
            }
            other => return Err(error(format!("Unknown argument: {other}"))),
        }
    }

    Ok(Arguments {
        source,
        archive,
        output_root,
        bibliography,
    })
}

pub(crate) fn next_value(
    args: &mut impl Iterator<Item = OsString>,
    option: &str,
) -> AppResult<OsString> {
    args.next()
        .ok_or_else(|| error(format!("Missing value for {option}")))
}
