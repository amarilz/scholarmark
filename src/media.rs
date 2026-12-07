use crate::common::{AppResult, error, regex};
use regex::Captures;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const PDF_PNG_MAX_EDGE: &str = "2000";

pub(crate) fn collect_pdf_files(directory: &Path, files: &mut Vec<PathBuf>) -> AppResult<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            collect_pdf_files(&entry.path(), files)?;
        } else if kind.is_file()
            && entry
                .path()
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
        {
            files.push(entry.path());
        }
    }
    Ok(())
}

pub(crate) fn media_asset_link(folder_name: &str, relative_path: &Path) -> String {
    format!(
        "{folder_name}/{}",
        relative_path.to_string_lossy().replace('\\', "/")
    )
}

pub(crate) fn replace_pdf_media_link(
    markdown: &str,
    folder_name: &str,
    relative_pdf: &Path,
) -> AppResult<String> {
    let pdf_link = media_asset_link(folder_name, relative_pdf);
    if !markdown.contains(&pdf_link) {
        return Err(error(format!(
            "Could not find the Markdown link for PDF media {pdf_link:?}."
        )));
    }
    let png_link = media_asset_link(folder_name, &relative_pdf.with_extension("png"));
    Ok(markdown.replace(&pdf_link, &png_link))
}

pub(crate) fn rasterize_pdf(pdf: &Path, png: &Path) -> AppResult<()> {
    let output = Command::new("sips")
        .args(["-s", "format", "png", "-Z", PDF_PNG_MAX_EDGE])
        .arg(pdf)
        .arg("--out")
        .arg(png)
        .output()
        .map_err(|e| {
            error(format!(
                "Could not start sips to convert {}: {e}",
                pdf.display()
            ))
        })?;
    if !output.status.success() {
        return Err(error(format!(
            "Could not convert {} to PNG: {}",
            pdf.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    if !png.is_file() {
        return Err(error(format!(
            "sips reported success but did not create {}.",
            png.display()
        )));
    }
    Ok(())
}

pub(crate) fn convert_pdf_media(
    markdown: &str,
    media_dir: &Path,
    folder_name: &str,
) -> AppResult<(String, Vec<PathBuf>)> {
    let mut pdf_files = Vec::new();
    collect_pdf_files(media_dir, &mut pdf_files)?;
    pdf_files.sort();

    let mut markdown = markdown.to_string();
    for pdf in &pdf_files {
        let relative_pdf = pdf.strip_prefix(media_dir)?;
        markdown = replace_pdf_media_link(&markdown, folder_name, relative_pdf)?;
        rasterize_pdf(pdf, &pdf.with_extension("png"))?;
    }
    Ok((markdown, pdf_files))
}

pub(crate) fn is_local_image_link(path: &str, folder_name: &str) -> bool {
    let path = path.split(['?', '#']).next().unwrap_or(path);
    if !path.starts_with(&format!("{folder_name}/")) {
        return false;
    }
    Path::new(path).extension().is_some_and(|extension| {
        matches!(
            extension.to_string_lossy().to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "bmp" | "tif" | "tiff"
        )
    })
}

pub(crate) fn obsidianize_figures(markdown: &str, folder_name: &str) -> AppResult<String> {
    let figure_re = regex(r"(?is)<figure\b([^>]*)>(.*?)</figure>")?;
    let id_re = regex(r#"(?is)\bid\s*=\s*["']([^"']+)["']"#)?;
    let caption_re = regex(r"(?is)<figcaption\b[^>]*>(.*?)</figcaption>")?;
    let image_tag_re = regex(r"(?is)<(?:img|embed)\b[^>]*>")?;
    let source_re = regex(r#"(?is)\bsrc\s*=\s*(?:"([^"]+)"|'([^']+)')"#)?;

    Ok(figure_re
        .replace_all(markdown, |capture: &Captures<'_>| {
            let contents = &capture[2];
            let images = image_tag_re
                .find_iter(contents)
                .filter_map(|tag| {
                    let source = source_re.captures(tag.as_str())?;
                    let path = source.get(1).or_else(|| source.get(2))?.as_str();
                    is_local_image_link(path, folder_name).then(|| path.to_string())
                })
                .collect::<Vec<_>>();
            if images.is_empty() {
                return capture[0].to_string();
            }

            let mut blocks = Vec::new();
            if let Some(id) = id_re.captures(&capture[1]).map(|id| id[1].to_string()) {
                blocks.push(format!("<span id=\"{id}\"></span>"));
            }
            blocks.extend(images.iter().map(|path| format!("![[{path}]]")));
            if let Some(caption) = caption_re.captures(contents) {
                let caption = caption[1].trim();
                if !caption.is_empty() {
                    blocks.push(caption.to_string());
                }
            }
            blocks.join("\n\n")
        })
        .into_owned())
}

pub(crate) fn unwrap_image_containers(markdown: &str) -> AppResult<String> {
    let paragraph_re = regex(r"(?is)<p\b[^>]*>(.*?)</p>")?;
    let anchor_re = regex(r#"(?is)<span\b[^>]*\bid=["']([^"']+)["'][^>]*>\s*</span>"#)?;
    let mut result = paragraph_re
        .replace_all(markdown, |capture: &Captures<'_>| {
            let contents = &capture[1];
            if !contents.contains("![[") {
                return capture[0].to_string();
            }
            let anchors = anchor_re
                .captures_iter(contents)
                .map(|anchor| format!("<span id=\"{}\"></span>", &anchor[1]))
                .collect::<Vec<_>>();
            let contents = anchor_re.replace_all(contents, "").trim().to_string();
            let mut blocks = anchors;
            if !contents.is_empty() {
                blocks.push(contents);
            }
            blocks.join("\n\n")
        })
        .into_owned();

    let div_re = regex(r"(?is)<div\b[^>]*>(.*?)</div>")?;
    loop {
        let unwrapped = div_re
            .replace_all(&result, |capture: &Captures<'_>| {
                let contents = &capture[1];
                if contents.contains("![[") {
                    format!("\n{}\n", contents.trim())
                } else {
                    capture[0].to_string()
                }
            })
            .into_owned();
        if unwrapped == result {
            break;
        }
        result = unwrapped;
    }
    Ok(result)
}

pub(crate) fn obsidianize_media(markdown: &str, folder_name: &str) -> AppResult<String> {
    let mut result = obsidianize_figures(markdown, folder_name)?;
    let image_tag_re = regex(r"(?is)<(?:img|embed)\b[^>]*>")?;
    let source_re = regex(r#"(?is)\bsrc\s*=\s*(?:"([^"]+)"|'([^']+)')"#)?;
    result = image_tag_re
        .replace_all(&result, |capture: &Captures<'_>| {
            let source = source_re.captures(&capture[0]);
            let Some(path) = source
                .and_then(|source| source.get(1).or_else(|| source.get(2)))
                .map(|path| path.as_str())
            else {
                return capture[0].to_string();
            };
            if is_local_image_link(path, folder_name) {
                format!("![[{path}]]")
            } else {
                capture[0].to_string()
            }
        })
        .into_owned();

    let markdown_image_re = regex(r#"!\[[^\]]*\]\((<[^>]+>|[^)\s]+)(?:\s+["'][^)]*["'])?\)"#)?;
    result = markdown_image_re
        .replace_all(&result, |capture: &Captures<'_>| {
            let path = capture[1].trim_start_matches('<').trim_end_matches('>');
            if is_local_image_link(path, folder_name) {
                format!("![[{path}]]")
            } else {
                capture[0].to_string()
            }
        })
        .into_owned();
    unwrap_image_containers(&result)
}
