use crate::{
    archive::extract_archive,
    bibliography::{
        BibliographySource, bibliography_source, clean_cross_references,
        markdownize_csl_bibliography, normalize_bibtex, read_bibliography,
        remove_inline_bibliography, render_bibliography, resolve_citations,
    },
    cli::parse_arguments,
    common::{AppResult, error, regex},
    html::{compact_algorithm_lists, markdownize_html},
    latex::{
        add_algorithm_targets, expand_tex_file, find_main_tex, folder_name, paper_title,
        prepare_latex_for_pandoc, replace_math_environments,
    },
    media::{convert_pdf_media, obsidianize_media},
    output::{media_dir_for, relative_path},
    pandoc::{OBSIDIAN_TABLE_FILTER, document_metadata, pandoc as run_pandoc},
    progress::Progress,
    temp::{TemporaryDirectory, create_temp_file},
};
use std::{
    collections::{HashMap, HashSet},
    env,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

pub(crate) fn convert(
    source: &Path,
    expanded_source: &str,
    output: &Path,
    bibliography_override: Option<&Path>,
    progress: &mut Progress,
) -> AppResult<(usize, usize)> {
    let source = source.canonicalize()?;
    let source_dir = source
        .parent()
        .ok_or_else(|| error("Source file has no parent directory."))?;
    progress.stage("Extracting metadata and identifying the bibliography");
    let mut source_for_pandoc = prepare_latex_for_pandoc(expanded_source)?;
    let metadata = document_metadata(&source_for_pandoc, source_dir)?;
    let bibliography =
        bibliography_source(&source, source_dir, expanded_source, bibliography_override)?;
    let has_bibliography = !matches!(bibliography, BibliographySource::None);

    let mut citation_data = None;
    let mut bibliography_keys = Vec::new();
    let mut bibliography_text = None;
    let mut bibtex_path = None;
    let mut bibtex_temp = None;

    match bibliography {
        BibliographySource::Latex(text) => {
            let parsed = read_bibliography(&text)?;
            citation_data = Some(parsed.0);
            bibliography_keys = parsed.1;
            bibliography_text = Some(text);
            source_for_pandoc = remove_inline_bibliography(&source_for_pandoc)?;
        }
        BibliographySource::Bibtex(path) => {
            let text = fs::read_to_string(&path)?;
            let (normalized_bib, changed) = normalize_bibtex(&text)?;
            if changed {
                let temporary = create_temp_file(source_dir, "bib")?;
                fs::write(&temporary.0, normalized_bib)?;
                bibtex_path = Some(temporary.0.clone());
                bibtex_temp = Some(temporary);
            } else {
                bibtex_path = Some(path);
            }
        }
        BibliographySource::None => {}
    }

    let (normalized, equation_labels, equation_numbers, equation_count) =
        replace_math_environments(&source_for_pandoc)?;
    let (normalized, algorithm_labels) = add_algorithm_targets(&normalized)?;
    let algorithm_numbers = algorithm_labels
        .iter()
        .enumerate()
        .map(|(index, label)| (label.clone(), index + 1))
        .collect::<HashMap<_, _>>();

    let output = if output.is_absolute() {
        output.to_path_buf()
    } else {
        env::current_dir()?.join(output)
    };
    let output_dir = output
        .parent()
        .ok_or_else(|| error("Output file has no parent directory."))?;
    fs::create_dir_all(output_dir)?;
    let media_dir = media_dir_for(&output)?;
    fs::create_dir_all(&media_dir)?;
    let media_folder_name = media_dir
        .file_name()
        .ok_or_else(|| error("Media directory has no folder name."))?
        .to_string_lossy();
    let extract_media = relative_path(source_dir, &media_dir)?
        .to_string_lossy()
        .to_string();

    let source_temp = create_temp_file(source_dir, "tex")?;
    fs::write(&source_temp.0, normalized)?;
    let table_filter_temp = create_temp_file(source_dir, "lua")?;
    fs::write(&table_filter_temp.0, OBSIDIAN_TABLE_FILTER)?;
    let output_temp = create_temp_file(output_dir, "md")?;
    let output_temp_abs = output_temp
        .0
        .canonicalize()
        .or_else(|_| Ok::<_, std::io::Error>(output_temp.0.clone()))?;
    let mut pandoc_args = vec![
        source_temp.0.file_name().unwrap_or_default().to_os_string(),
        OsString::from("-f"),
        OsString::from("latex"),
        OsString::from("-t"),
        OsString::from("markdown"),
        OsString::from("--wrap=none"),
        OsString::from(format!("--extract-media={extract_media}")),
        OsString::from("--lua-filter"),
        table_filter_temp.0.as_os_str().to_os_string(),
    ];
    if let Some(bibtex_path) = &bibtex_path {
        pandoc_args.extend([
            OsString::from("--citeproc"),
            OsString::from("--metadata=link-citations:true"),
            OsString::from(format!("--bibliography={}", bibtex_path.to_string_lossy())),
        ]);
    }
    pandoc_args.extend([OsString::from("-o"), output_temp_abs.into_os_string()]);
    progress.stage("Converting the complete document with Pandoc");
    run_pandoc(&pandoc_args, source_dir, None)?;

    let mut body = fs::read_to_string(&output_temp.0)?;
    body = body.replace(
        &format!("{}/", extract_media.trim_end_matches('/')),
        &format!("{media_folder_name}/"),
    );
    progress.stage("Resolving citations, references, and media");
    let (mut body, pdf_media) = convert_pdf_media(&body, &media_dir, &media_folder_name)?;
    if let Some(citation_data) = &citation_data {
        body = resolve_citations(&body, citation_data)?;
    } else if !has_bibliography && regex(r"\[@[A-Za-z][\w.:-]*")?.is_match(&body) {
        return Err(error(
            "The paper contains citations but no bibliography was found.",
        ));
    }
    body = clean_cross_references(&body, &equation_numbers, &algorithm_numbers)?;
    body = obsidianize_media(&body, &media_folder_name)?;

    for label in equation_labels.iter().chain(algorithm_labels.iter()) {
        let is_referenced = body.contains(&format!("](#{label})"))
            || body.contains(&format!("href=\"#{label}\""))
            || body.contains(&format!("href='#{label}'"));
        if is_referenced && !body.contains(&format!("{{#{label}}}")) {
            return Err(error(format!(
                "Reference target {label:?} was not generated."
            )));
        }
    }
    if regex(r"\$\$\\begin\{(?:equation\*?|align\*?|gather\*?|multline\*?|flalign\*?)\}")?
        .is_match(&body)
    {
        return Err(error("A malformed nested equation environment remains."));
    }

    let rendered_bibliography = if let Some(text) = &bibliography_text {
        Some(render_bibliography(text, &bibliography_keys, source_dir)?)
    } else {
        None
    };
    let bibliography_count = if bibtex_path.is_some() {
        regex(r"\{#ref-[^}]+")?.find_iter(&body).count()
    } else {
        bibliography_keys.len()
    };
    let mut output_text = format!("{}\n\n{}", metadata, body.trim());
    if let Some(bibliography) = rendered_bibliography {
        output_text.push_str("\n\n");
        output_text.push_str(&bibliography);
    }
    let output_text = markdownize_csl_bibliography(&output_text)?;
    let output_text = markdownize_html(&output_text)?;
    let output_text = compact_algorithm_lists(&output_text);
    progress.stage("Writing Markdown and removing intermediate files");
    fs::write(&output, format!("{output_text}\n"))?;
    for pdf in pdf_media {
        fs::remove_file(pdf)?;
    }
    drop(bibtex_temp);
    Ok((equation_count, bibliography_count))
}

pub(crate) fn run() -> AppResult<()> {
    let mut progress = Progress::new(8);
    progress.stage("Reading command-line options");
    let arguments = parse_arguments()?;
    if arguments.source.is_some() && arguments.archive.is_some() {
        return Err(error("Use either --archive or --source, not both."));
    }
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    progress.stage("Selecting the source and extracting the archive if needed");
    let (source, workspace) = if let Some(source) = arguments.source {
        let source = if source.is_absolute() {
            source
        } else {
            env::current_dir()?.join(source)
        };
        (source, None)
    } else {
        let archive = arguments
            .archive
            .unwrap_or_else(|| base.join("arXiv-1806.06923v1.tar.gz"));
        let archive = if archive.is_absolute() {
            archive
        } else {
            env::current_dir()?.join(archive)
        };
        let workspace = TemporaryDirectory::create()?;
        extract_archive(&archive, workspace.path())?;
        let source = find_main_tex(workspace.path())?;
        (source, Some(workspace))
    };
    let source = source.canonicalize()?;
    let source_dir = source
        .parent()
        .ok_or_else(|| error("Source file has no parent directory."))?;
    progress.stage("Expanding TeX inputs and determining the paper title");
    let mut active_inputs = HashSet::new();
    let source_text = expand_tex_file(&source, source_dir, &mut active_inputs)?;
    let title = paper_title(&source_text)?;
    let folder = folder_name(&title);
    if folder.is_empty() {
        return Err(error(
            "The paper title cannot be used as an output folder name.",
        ));
    }
    let output_root = if arguments.output_root.is_absolute() {
        arguments.output_root
    } else {
        env::current_dir()?.join(arguments.output_root)
    };
    let output = output_root.join(format!("{folder}.md"));
    let conversion = convert(
        &source,
        &source_text,
        &output,
        arguments.bibliography.as_deref(),
        &mut progress,
    );
    progress.stage("Cleaning up extracted source files");
    if let Some(workspace) = workspace {
        workspace.cleanup()?;
    }
    let (equations, references) = conversion?;
    println!(
        "Wrote {} ({equations} display equations, {references} linked references).",
        output.display()
    );
    Ok(())
}
