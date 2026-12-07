use crate::{
    common::{AppResult, error, regex},
    latex::{clean_latex_text, read_latex_group, strip_latex_comments},
    pandoc::pandoc,
};
use regex::Captures;
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

pub(crate) enum BibliographySource {
    Bibtex(PathBuf),
    Latex(String),
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Citation {
    pub(crate) author: String,
    pub(crate) year: String,
}

pub(crate) fn read_bibliography(text: &str) -> AppResult<(HashMap<String, Citation>, Vec<String>)> {
    let text = strip_latex_comments(text);
    let item_re = regex(r"\\bibitem\s*(?:\[([^\]]*)\]\s*)?\{([^}]+)\}")?;
    let label_re = regex(r"(?i)\s*(.*?)\((?:(\d{4}|n\.d\.)(?:\{\\natexlab\{([a-z])\}\})?)?\)")?;
    let mut citations = HashMap::new();
    let mut keys = Vec::new();

    for item in item_re.captures_iter(&text) {
        let label = item.get(1).map(|m| m.as_str()).unwrap_or_default().trim();
        let key = item[2].to_string();
        let citation = if let Some(citation) = citeauthoryear_label(label)? {
            citation
        } else {
            match label_re.captures(label) {
                Some(label) if !label[1].trim().is_empty() => Citation {
                    author: clean_latex_text(&label[1])?,
                    year: label.get(2).map_or_else(
                        || "n.d.".to_string(),
                        |year| {
                            format!(
                                "{}{}",
                                year.as_str(),
                                label.get(3).map(|m| m.as_str()).unwrap_or_default()
                            )
                        },
                    ),
                },
                _ if label.is_empty() || label.parse::<usize>().is_ok() => Citation {
                    author: label.parse::<usize>().map_or_else(
                        |_| (keys.len() + 1).to_string(),
                        |number| number.to_string(),
                    ),
                    year: String::new(),
                },
                _ => {
                    return Err(error(format!(
                        "Cannot read author/year label for bibliography key {key:?}."
                    )));
                }
            }
        };
        let author = citation.author.clone();
        if author.is_empty() || citations.contains_key(&key) {
            return Err(error(format!(
                "Invalid or duplicate bibliography key {key:?}."
            )));
        }
        citations.insert(key.clone(), citation);
        keys.push(key);
    }
    if keys.is_empty() {
        return Err(error(
            "No \\bibitem entries found in the supplied .bbl file.",
        ));
    }
    Ok((citations, keys))
}

pub(crate) fn render_bibliography(
    bbl: &str,
    keys: &[String],
    source_dir: &Path,
) -> AppResult<String> {
    let item_re = regex(r"\\bibitem\s*(?:\[([^\]]*)\]\s*)?\{([^}]+)\}")?;
    let bbl = strip_latex_comments(bbl);
    let bbl = normalize_bibliography_hrefs(&bbl)?;
    let tagged = item_re
        .replace_all(&bbl, |capture: &Captures<'_>| {
            let key = capture.get(2).map(|m| m.as_str()).unwrap_or_default();
            format!("\\hypertarget{{ref-{key}}}{{}}{}", &capture[0])
        })
        .into_owned();
    let rendered = pandoc(
        &[
            OsString::from("-f"),
            OsString::from("latex"),
            OsString::from("-t"),
            OsString::from("markdown"),
            OsString::from("--wrap=none"),
        ],
        source_dir,
        Some(&tagged),
    )?;
    let anchor_re = regex(r"(?m)^:::\s+\{#ref-([^}]+)\}\s*\n:::\s*$|\[\]\{#ref-([^}]+)\}")?;
    let anchors = anchor_re.captures_iter(&rendered).collect::<Vec<_>>();
    let actual = anchors
        .iter()
        .map(|capture| {
            capture
                .get(1)
                .or_else(|| capture.get(2))
                .expect("bibliography anchor regex has a key")
                .as_str()
                .to_string()
        })
        .collect::<Vec<_>>();
    if actual != keys {
        return Err(error(
            "Pandoc did not preserve all bibliography entry anchors.",
        ));
    }

    let mut references = Vec::new();
    for (index, anchor) in anchors.iter().enumerate() {
        let block = anchor.get(0).expect("anchor regex has a full match");
        let end = anchors
            .get(index + 1)
            .and_then(|next| next.get(0))
            .map(|next| next.start())
            .unwrap_or(rendered.len());
        let mut entry = rendered[block.end()..end]
            .split("\n:::")
            .next()
            .unwrap_or_default()
            .to_string();
        if anchors
            .get(index + 1)
            .is_some_and(|next| next.get(2).is_some())
        {
            entry = regex(r"\s+\d+\s*$")?.replace(&entry, "").into_owned();
        }
        let entry = entry.split_whitespace().collect::<Vec<_>>().join(" ");
        if entry.is_empty() {
            return Err(error(format!(
                "Empty rendered bibliography entry for {:?}.",
                keys[index]
            )));
        }
        references.push(format!("{}. []{{#ref-{}}} {entry}", index + 1, keys[index]));
    }
    Ok(format!("## References\n\n{}", references.join("\n\n")))
}

fn citeauthoryear_label(label: &str) -> AppResult<Option<Citation>> {
    let Some(command) = regex(r"\\citeauthoryear\b")?.find(label) else {
        return Ok(None);
    };
    let (author, next) = read_latex_group(label, command.end())?;
    let (_, next) = read_latex_group(label, next)?;
    let (year, _) = read_latex_group(label, next)?;
    Ok(Some(Citation {
        author: clean_latex_text(&author)?,
        year: clean_latex_text(&year)?,
    }))
}

pub(crate) fn normalize_bibliography_hrefs(bbl: &str) -> AppResult<String> {
    let href_argument_re = regex(r"\\href\s+(\{)")?;
    Ok(href_argument_re.replace_all(bbl, r"\href$1").into_owned())
}

pub(crate) fn extract_inline_bibliography(latex: &str) -> AppResult<Option<String>> {
    let bibliography_re =
        regex(r"(?s)\\begin\{thebibliography\}\{[^}]*\}.*?\\end\{thebibliography\}")?;
    Ok(bibliography_re
        .find(latex)
        .map(|block| block.as_str().to_string()))
}

pub(crate) fn remove_inline_bibliography(latex: &str) -> AppResult<String> {
    Ok(
        regex(r"(?s)\\begin\{thebibliography\}\{[^}]*\}.*?\\end\{thebibliography\}")?
            .replace(latex, "")
            .into_owned(),
    )
}

pub(crate) fn bibliography_source(
    source: &Path,
    source_dir: &Path,
    latex: &str,
    override_path: Option<&Path>,
) -> AppResult<BibliographySource> {
    if let Some(path) = override_path {
        let extension = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default();
        return match extension.to_ascii_lowercase().as_str() {
            "bbl" => Ok(BibliographySource::Latex(fs::read_to_string(path)?)),
            "bib" => Ok(BibliographySource::Bibtex(path.to_path_buf())),
            _ => Err(error(
                "Bibliography file must have a .bbl or .bib extension.",
            )),
        };
    }

    let bbl_path = source.with_extension("bbl");
    if bbl_path.is_file() {
        return Ok(BibliographySource::Latex(fs::read_to_string(bbl_path)?));
    }
    if let Some(inline) = extract_inline_bibliography(latex)? {
        return Ok(BibliographySource::Latex(inline));
    }

    let bibliography_re = regex(r"\\(?:bibliography|addbibresource)\s*\{([^}]+)\}")?;
    for capture in bibliography_re.captures_iter(latex) {
        for name in capture[1].split(',').map(str::trim) {
            let mut path = source_dir.join(name);
            if path.extension().is_none() {
                path.set_extension("bib");
            }
            if path.is_file() {
                return Ok(BibliographySource::Bibtex(path));
            }
        }
    }
    Ok(BibliographySource::None)
}

pub(crate) fn normalize_bibtex(text: &str) -> AppResult<(String, bool)> {
    let mut changed = false;
    let normalized = text
        .lines()
        .map(|line| {
            let trimmed = line.trim_start();
            if trimmed
                .get(..8)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("@string("))
                && trimmed.ends_with(')')
            {
                let leading = &line[..line.len() - trimmed.len()];
                let content = &trimmed[8..trimmed.len() - 1];
                changed = true;
                format!("{leading}@String{{{content}}}")
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let key_re = regex(r"(?m)(@\w+\s*\{\s*)([^,\s{}]+)(\s*,)")?;
    let normalized_keys = key_re
        .replace_all(&normalized, |capture: &Captures<'_>| {
            let key = capture[2].replace(r"\_", "_");
            if key != capture[2] {
                changed = true;
            }
            format!("{}{}{}", &capture[1], key, &capture[3])
        })
        .into_owned();
    let markdown_link_re = regex(r"\[([^\]]+)\]\(([^)]+)\)")?;
    let normalized_links = markdown_link_re
        .replace_all(&normalized_keys, |capture: &Captures<'_>| {
            let label = &capture[1];
            let destination = &capture[2];
            if label == destination {
                label.to_string()
            } else {
                format!("{label} ({destination})")
            }
        })
        .into_owned();
    let changed = changed || normalized_links != normalized_keys;
    Ok((normalized_links, changed))
}

pub(crate) fn markdownize_csl_bibliography(markdown: &str) -> AppResult<String> {
    let lines = markdown.lines().collect::<Vec<_>>();
    let link_attributes_re = regex(r"(\]\([^)]+\))\{[^}]*\}")?;
    let nocase_re = regex(r"\[([^\]]+)\]\{\.nocase\}")?;
    let mut output = Vec::with_capacity(lines.len());
    let mut reference_keys = Vec::new();
    let mut index = 0;

    while index < lines.len() {
        let line = lines[index].trim();
        if !line.contains("{#refs") || !line.contains(".csl-bib-body") {
            output.push(lines[index].to_string());
            index += 1;
            continue;
        }

        let outer_fence = line.split_whitespace().next().unwrap_or_default();
        if outer_fence.len() < 4 || !outer_fence.chars().all(|character| character == ':') {
            return Err(error("Invalid Pandoc CSL bibliography container."));
        }
        if output
            .last()
            .is_some_and(|previous| !previous.trim().is_empty())
        {
            output.push(String::new());
        }
        if output
            .last()
            .is_none_or(|previous| previous.trim() != "## References")
        {
            output.push("## References".to_string());
        }
        output.push(String::new());
        index += 1;

        while index < lines.len() && lines[index].trim() != outer_fence {
            let header = lines[index].trim();
            if header.is_empty() {
                index += 1;
                continue;
            }
            let entry_fence = header.split_whitespace().next().unwrap_or_default();
            let id = header
                .split_once("{#ref-")
                .map(|(_, rest)| {
                    rest.split(|character: char| character.is_whitespace() || character == '}')
                        .next()
                        .unwrap_or_default()
                })
                .unwrap_or_default();
            if id.is_empty()
                || !header.contains(".csl-entry")
                || entry_fence.len() < 3
                || !entry_fence.chars().all(|character| character == ':')
            {
                return Err(error(format!(
                    "Invalid CSL bibliography entry header: {header:?}."
                )));
            }
            index += 1;

            let mut entry_lines = Vec::new();
            while index < lines.len() && lines[index].trim() != entry_fence {
                if lines[index].trim() == outer_fence {
                    return Err(error(format!(
                        "Unclosed CSL bibliography entry for {id:?}."
                    )));
                }
                entry_lines.push(lines[index]);
                index += 1;
            }
            if index == lines.len() {
                return Err(error(format!(
                    "Unclosed CSL bibliography entry for {id:?}."
                )));
            }
            index += 1;

            let entry = entry_lines
                .join(" ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if entry.is_empty() {
                return Err(error(format!("Empty CSL bibliography entry for {id:?}.")));
            }
            let entry = link_attributes_re.replace_all(&entry, "$1").into_owned();
            let mut entry = entry;
            loop {
                let normalized = nocase_re.replace_all(&entry, "$1").into_owned();
                if normalized == entry {
                    break;
                }
                entry = normalized;
            }
            reference_keys.push(id.to_string());
            output.push(format!("{}. {} ^ref-{}", reference_keys.len(), entry, id));
            output.push(String::new());
        }

        if index == lines.len() {
            return Err(error("Unclosed Pandoc CSL bibliography container."));
        }
        index += 1;
    }

    if reference_keys.is_empty() {
        return Ok(markdown.to_string());
    }

    let mut output = output.join("\n");
    for key in reference_keys {
        output = output.replace(&format!("](#ref-{key})"), &format!("](#^ref-{key})"));
    }
    Ok(output)
}

pub(crate) fn resolve_citations(
    markdown: &str,
    citations: &HashMap<String, Citation>,
) -> AppResult<String> {
    let mut keys = citations.keys().cloned().collect::<Vec<_>>();
    keys.sort_by_key(|key| std::cmp::Reverse(key.len()));
    let key_pattern = keys
        .iter()
        .map(|key| regex::escape(key))
        .collect::<Vec<_>>()
        .join("|");
    if key_pattern.is_empty() {
        return Err(error("No citation keys are available."));
    }

    let group_re = regex(r"\[@([^\]\n]+)\]")?;
    let mut result = group_re
        .replace_all(markdown, |capture: &Captures<'_>| {
            let contents = capture.get(1).map(|m| m.as_str()).unwrap_or_default();
            let mut labels = Vec::new();
            let mut numeric_style = false;
            for item in regex_split_citations(contents) {
                let trimmed = item.trim();
                let citation = trimmed.strip_prefix('@').unwrap_or(trimmed);
                let mut split = citation.splitn(2, char::is_whitespace);
                let key = split.next().unwrap_or_default();
                let note = split.next().map(str::trim).unwrap_or_default();
                match citations.get(key) {
                    Some(reference) => {
                        let label = if reference.year.is_empty() {
                            numeric_style = true;
                            if note.is_empty() {
                                reference.author.clone()
                            } else {
                                format!("{}, {note}", reference.author)
                            }
                        } else if note.is_empty() {
                            format!("{}, {}", reference.author, reference.year)
                        } else {
                            format!("{}, {}, {note}", reference.author, reference.year)
                        };
                        labels.push(format!("[{label}](#ref-{key})"));
                    }
                    None => labels.push(format!("@{citation}")),
                }
            }
            if numeric_style {
                labels.join(", ")
            } else {
                format!("({})", labels.join("; "))
            }
        })
        .into_owned();

    let narrative_re = regex(&format!(r"@({key_pattern})([^\w]|$)"))?;
    result = narrative_re
        .replace_all(&result, |capture: &Captures<'_>| {
            let key = &capture[1];
            match citations.get(key) {
                Some(reference) if reference.year.is_empty() => {
                    format!("[{}](#ref-{key}){}", reference.author, &capture[2])
                }
                Some(reference) => {
                    format!(
                        "[{} ({})](#ref-{key}){}",
                        reference.author, reference.year, &capture[2]
                    )
                }
                None => capture[0].to_string(),
            }
        })
        .into_owned();

    let unresolved_re = regex(r"(?m)(^|[\s(\[\{])@([A-Za-z][\w.:-]*)")?;
    let unresolved = unresolved_re
        .captures_iter(&result)
        .map(|capture| capture[2].to_string())
        .collect::<HashSet<_>>();
    if !unresolved.is_empty() {
        let mut keys = unresolved.into_iter().collect::<Vec<_>>();
        keys.sort();
        return Err(error(format!(
            "Unresolved Pandoc citation keys: {}.",
            keys.join(", ")
        )));
    }
    Ok(result)
}

pub(crate) fn regex_split_citations(contents: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let bytes = contents.as_bytes();
    let mut index = 0;
    while index + 1 < bytes.len() {
        if bytes[index] == b';' {
            let mut next = index + 1;
            while next < bytes.len() && bytes[next].is_ascii_whitespace() {
                next += 1;
            }
            if next < bytes.len() && bytes[next] == b'@' {
                parts.push(&contents[start..index]);
                start = next;
                index = next;
            }
        }
        index += 1;
    }
    parts.push(&contents[start..]);
    parts
}

pub(crate) fn clean_cross_references(
    markdown: &str,
    equation_numbers: &HashMap<String, usize>,
    algorithm_numbers: &HashMap<String, usize>,
) -> AppResult<String> {
    let mut result = regex(r#"\{reference-type="[^"]+"\s+reference="[^"]+"\}"#)?
        .replace_all(markdown, "")
        .into_owned();
    result = regex(r#"\sdata-reference-type="[^"]+"\s+data-reference="[^"]+""#)?
        .replace_all(&result, "")
        .into_owned();

    let mut numbers = equation_numbers.clone();
    numbers.extend(algorithm_numbers.clone());
    for (label, number) in numbers {
        let escaped = regex::escape(&label);
        let markdown_ref = regex(&format!(r"\[(?:\\\[)?{escaped}(?:\\\])?\]\(#{escaped}\)"))?;
        result = markdown_ref
            .replace_all(&result, format!("[{number}](#{label})"))
            .into_owned();
        let html_ref = regex(&format!(
            r##"(<a href="#{}">\[){}(\]</a>)"##,
            escaped, escaped
        ))?;
        result = html_ref
            .replace_all(&result, format!("${{1}}{number}${{2}}"))
            .into_owned();
    }
    Ok(result)
}
