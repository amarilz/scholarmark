use crate::{
    archive::collect_tex_files,
    common::{AppResult, error, regex},
};
use regex::Captures;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};
use unicode_normalization::UnicodeNormalization;

pub(crate) type NormalizedMath = (String, Vec<String>, HashMap<String, usize>, usize);

pub(crate) fn clean_latex_text(value: &str) -> AppResult<String> {
    let accent_re = regex(r#"\\(['`^"~.cvu])\s*\{?([A-Za-z])\}?"#)?;
    let mut value = accent_re
        .replace_all(value, |captures: &Captures<'_>| {
            let accent = captures.get(1).map(|m| m.as_str()).unwrap_or_default();
            let character = captures.get(2).map(|m| m.as_str()).unwrap_or_default();
            let combining = match accent {
                "'" => "\u{0301}",
                "`" => "\u{0300}",
                "^" => "\u{0302}",
                "\"" => "\u{0308}",
                "~" => "\u{0303}",
                "." => "\u{0307}",
                "c" => "\u{0327}",
                "v" => "\u{030c}",
                "u" => "\u{0306}",
                _ => "",
            };
            format!("{character}{combining}")
        })
        .into_owned();
    value = value.replace(r"\&", "&").replace('~', " ");
    value = regex(r"\\[a-zA-Z]+")?.replace_all(&value, "").into_owned();
    let value = value.replace(['{', '}'], "");
    Ok(value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .nfc()
        .collect())
}

pub(crate) fn paper_title(latex: &str) -> AppResult<String> {
    let uncommented = strip_latex_comments(latex);
    let title_re = regex(r"\\tnoteref\s*\{[^{}]*\}")?;
    for pattern in [
        r"(?i)\bpdftitle\s*=\s*\{",
        r"\\(?:icmltitle|title)\s*(?:\[[^\]]*\]\s*)?\{",
    ] {
        if let Some(title) = extract_braced_value(&uncommented, pattern)? {
            let title = title_re.replace_all(&title, "");
            let title = expand_title_macros(&uncommented, &title)?;
            let title = clean_latex_text(&title)?.replace('$', "");
            if !title.is_empty() {
                return Ok(title);
            }
        }
    }
    Err(error("Could not extract the paper title."))
}

fn expand_title_macros(latex: &str, title: &str) -> AppResult<String> {
    let macro_re = regex(r"\\([A-Za-z]+)")?;
    let mut names = macro_re
        .captures_iter(title)
        .map(|capture| capture[1].to_string())
        .collect::<Vec<_>>();
    names.sort();
    names.dedup();
    let mut result = title.to_string();

    for name in names {
        let definition_re = format!(
            r"\\(?:newcommand|renewcommand|providecommand)\*?\s*\{{\s*\\{}\s*\}}\s*\{{",
            regex::escape(&name)
        );
        if let Some(body) = extract_braced_value(latex, &definition_re)? {
            let command_re = regex(&format!(r"\\{}\b", regex::escape(&name)))?;
            result = command_re.replace_all(&result, body.as_str()).into_owned();
        }
    }

    Ok(result)
}

pub(crate) fn extract_braced_value(latex: &str, pattern: &str) -> AppResult<Option<String>> {
    let opening_re = regex(pattern)?;
    let Some(opening_match) = opening_re.find(latex) else {
        return Ok(None);
    };
    let opening = opening_match.end() - 1;
    let mut depth = 0usize;
    let mut backslashes = 0usize;
    for (offset, character) in latex[opening..].char_indices() {
        let escaped = backslashes % 2 == 1;
        if !escaped {
            match character {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(Some(latex[opening + 1..opening + offset].to_string()));
                    }
                }
                _ => {}
            }
        }
        if character == '\\' {
            backslashes += 1;
        } else {
            backslashes = 0;
        }
    }
    Err(error(format!(
        "Unclosed braced value for LaTeX pattern {pattern:?}."
    )))
}

pub(crate) fn strip_maketitle(latex: &str) -> AppResult<String> {
    Ok(regex(r"\\maketitle\b")?.replace_all(latex, "").into_owned())
}

pub(crate) fn prepare_latex_for_pandoc(latex: &str) -> AppResult<String> {
    let (latex, repaired_lines) = repair_unmatched_prose_braces(latex);
    for line in repaired_lines {
        eprintln!("Warning: removed an unmatched opening brace before prose on line {line}.");
    }
    let latex = normalize_review_commands(&latex)?;
    let latex = normalize_theorem_environments(&latex)?;
    let latex = normalize_cancelasx(&latex)?;
    let vline_re = regex(r"\\vline\b")?;
    let latex = vline_re.replace_all(&latex, r"\vert").into_owned();
    let figfile_re = regex(r"\\figfile\s*\{([^}]+)\}\s*\{([^}]+)\}")?;
    let latex = figfile_re
        .replace_all(&latex, |capture: &Captures<'_>| {
            format!(
                r"\includegraphics[{}]{{figures/{}}}",
                &capture[2], &capture[1]
            )
        })
        .into_owned();
    let latex = strip_maketitle(&latex)?;
    let latex = remove_auxiliary_absfile_commands(&latex)?;
    let typed_label_re = regex(r"\\label\s*\[[^\]]*\]")?;
    let latex = typed_label_re.replace_all(&latex, r"\label").into_owned();
    let latex = normalize_caption_spacing(&latex)?;
    let latex = unwrap_nested_figure_environments(&latex)?;
    let latex = omit_nested_tikz_pictures(&latex)?;
    let latex = replace_latex_command(&latex, "subfloat", true, 1, |arguments| {
        Ok(format!("\n{}\n\n", arguments[0].trim()))
    })?;
    let incompatible_style_re = regex(r"(?m)^\s*\\usepackage(?:\[[^\]]*\])?\{hyff_report\}\s*$")?;
    let latex = incompatible_style_re.replace_all(&latex, "").into_owned();
    normalize_tabular_environments(&latex)
}

fn normalize_theorem_environments(latex: &str) -> AppResult<String> {
    const ENVIRONMENTS: [(&str, &str); 8] = [
        ("theorem", "Theorem"),
        ("lemma", "Lemma"),
        ("proposition", "Proposition"),
        ("corollary", "Corollary"),
        ("definition", "Definition"),
        ("proof", "Proof"),
        ("remark", "Remark"),
        ("example", "Example"),
    ];
    let label_re = regex(r"\\label\{([^}]+)\}")?;
    let mut result = latex.to_string();

    for (environment, display_name) in ENVIRONMENTS {
        let begin_re = regex(&format!(r"\\begin\{{{environment}\}}(?:\[([^\]]*)\])?"))?;
        let ending = format!("\\end{{{environment}}}");
        let mut position = 0;
        while let Some(opening) = begin_re.captures(&result[position..]) {
            let whole = opening
                .get(0)
                .expect("theorem environment regex has a full match");
            let start = position + whole.start();
            let body_start = position + whole.end();
            let body_end = result[body_start..]
                .find(&ending)
                .map(|offset| body_start + offset)
                .ok_or_else(|| error(format!("Unclosed LaTeX environment {environment}.")))?;
            let body = &result[body_start..body_end];
            let labels = label_re
                .captures_iter(body)
                .map(|capture| capture[1].to_string())
                .filter(|label| {
                    matches!(
                        label.split(':').next(),
                        Some("lem" | "thm" | "prop" | "cor" | "def" | "remark" | "ex")
                    )
                })
                .collect::<Vec<_>>();
            let mut body = normalize_display_math_spacing(body)?;
            for label in &labels {
                let label_command = regex(&format!(r"\\label\{{{}\}}", regex::escape(label)))?;
                body = label_command.replace(&body, "").into_owned();
            }

            let title = opening.get(1).map(|title| title.as_str().trim());
            let heading = match (environment, title.filter(|title| !title.is_empty())) {
                ("proof", Some(title)) => format!(r"\textit{{Proof ({title}).}}"),
                ("proof", None) => r"\textit{Proof.}".to_string(),
                (_, Some(title)) => format!(r"\textbf{{{display_name} ({title}).}}"),
                (_, None) => format!(r"\textbf{{{display_name}.}}"),
            };
            let anchors = labels
                .iter()
                .map(|label| format!("\\hypertarget{{{label}}}{{}}\n"))
                .collect::<String>();
            let replacement = format!("{anchors}{heading}\\par\n\n{body}\n\n");
            let end = body_end + ending.len();
            result.replace_range(start..end, &replacement);
            position = start + replacement.len();
        }
    }

    Ok(result)
}

fn normalize_display_math_spacing(latex: &str) -> AppResult<String> {
    let lines = latex.split_inclusive('\n').collect::<Vec<_>>();
    let mut result = String::with_capacity(latex.len());
    for (index, line) in lines.iter().enumerate() {
        match line.trim() {
            r"\[" => {
                if !result.is_empty() && !result.ends_with("\n\n") {
                    if result.ends_with('\n') {
                        result.push('\n');
                    } else {
                        result.push_str("\n\n");
                    }
                }
                result.push_str("\\[\n");
            }
            r"\]" => {
                result.push_str("\\]\n");
                if lines
                    .get(index + 1)
                    .is_some_and(|next| !next.trim().is_empty())
                {
                    result.push('\n');
                }
            }
            _ => result.push_str(line),
        }
    }
    Ok(result)
}

fn normalize_review_commands(latex: &str) -> AppResult<String> {
    let mut result = latex.to_string();
    for command in ["rev", "saminICDE"] {
        result = remove_newcommand_definition(&result, command)?;
        result = replace_latex_command_repeated(&result, command, true)?;
    }
    for command in ["nikos", "jopa", "xiao", "dimitris", "samin"] {
        result = remove_newcommand_definition(&result, command)?;
        result = replace_latex_command_repeated(&result, command, false)?;
    }
    Ok(result)
}

fn replace_latex_command_repeated(
    latex: &str,
    command: &str,
    keep_argument: bool,
) -> AppResult<String> {
    let mut result = latex.to_string();
    loop {
        let next = replace_latex_command(&result, command, false, 1, |arguments| {
            if keep_argument {
                Ok(arguments[0].clone())
            } else {
                Ok(String::new())
            }
        })?;
        if next == result {
            return Ok(result);
        }
        result = next;
    }
}

fn normalize_caption_spacing(latex: &str) -> AppResult<String> {
    let blank_lines = regex(r"\n[ \t]*\n+")?;
    let normalize = |argument: &str, command: &str| {
        format!(r"\{command}{{{}}}", blank_lines.replace_all(argument, "\n"))
    };
    let latex = replace_latex_command(latex, "caption*", true, 1, |arguments| {
        Ok(normalize(&arguments[0], "caption*"))
    })?;
    replace_latex_command(&latex, "caption", true, 1, |arguments| {
        Ok(normalize(&arguments[0], "caption"))
    })
}

fn repair_unmatched_prose_braces(latex: &str) -> (String, Vec<usize>) {
    let mut stack = Vec::new();
    for (position, character) in latex.char_indices() {
        if !matches!(character, '{' | '}') {
            continue;
        }
        let preceding_slashes = latex[..position]
            .chars()
            .rev()
            .take_while(|character| *character == '\\')
            .count();
        if preceding_slashes % 2 != 0 {
            continue;
        }
        if character == '{' {
            stack.push(position);
        } else {
            stack.pop();
        }
    }

    let unmatched = stack
        .into_iter()
        .filter(|position| {
            let line_start = latex[..*position]
                .rfind('\n')
                .map_or(0, |newline| newline + 1);
            latex[line_start..*position].trim().is_empty()
                && latex[*position + 1..]
                    .chars()
                    .next()
                    .is_some_and(char::is_uppercase)
        })
        .collect::<Vec<_>>();
    if unmatched.is_empty() {
        return (latex.to_string(), Vec::new());
    }

    let lines = unmatched
        .iter()
        .map(|position| {
            latex[..*position]
                .bytes()
                .filter(|byte| *byte == b'\n')
                .count()
                + 1
        })
        .collect();
    let mut repaired = String::with_capacity(latex.len() - unmatched.len());
    let mut previous = 0;
    for position in unmatched {
        repaired.push_str(&latex[previous..position]);
        previous = position + 1;
    }
    repaired.push_str(&latex[previous..]);
    (repaired, lines)
}

fn remove_auxiliary_absfile_commands(latex: &str) -> AppResult<String> {
    let write_re = regex(r"\\immediate\s*\\write\s*\\absfile\b")?;
    let mut result = String::with_capacity(latex.len());
    let mut position = 0;
    for capture in write_re.captures_iter(latex) {
        let whole = capture.get(0).expect("write regex has a full match");
        result.push_str(&latex[position..whole.start()]);
        let (_, end) = read_latex_group(latex, whole.end())?;
        position = end;
    }
    result.push_str(&latex[position..]);

    let setup_re = regex(
        r"\\newwrite\s*\\absfile\b|\\immediate\s*\\(?:openout\s*\\absfile\s*=\s*\\jobname\.abs|closeout\s*\\absfile\b)",
    )?;
    Ok(setup_re.replace_all(&result, "").into_owned())
}

fn unwrap_nested_figure_environments(latex: &str) -> AppResult<String> {
    let figure_re = regex(r"\\begin\{(figure\*?)\}(?:\s*\[[^\]]*\])?|\\end\{(figure\*?)\}")?;
    let mut result = String::with_capacity(latex.len());
    let mut stack = Vec::new();
    let mut position = 0;

    for capture in figure_re.captures_iter(latex) {
        let whole = capture.get(0).expect("figure regex has a full match");
        result.push_str(&latex[position..whole.start()]);
        if let Some(environment) = capture.get(1) {
            if stack.is_empty() {
                result.push_str(whole.as_str());
            }
            stack.push(environment.as_str().to_string());
        } else {
            let environment = capture
                .get(2)
                .expect("figure end regex has an environment")
                .as_str();
            let opening = stack
                .pop()
                .ok_or_else(|| error(format!("Unmatched \\end{{{environment}}}.")))?;
            if opening != environment {
                return Err(error(format!(
                    "Mismatched figure environments: \\begin{{{opening}}} and \\end{{{environment}}}."
                )));
            }
            if stack.is_empty() {
                result.push_str(whole.as_str());
            }
        }
        position = whole.end();
    }

    if let Some(environment) = stack.last() {
        return Err(error(format!(
            "Unclosed figure environment \\begin{{{environment}}}."
        )));
    }
    result.push_str(&latex[position..]);
    Ok(result)
}

fn omit_nested_tikz_pictures(latex: &str) -> AppResult<String> {
    let tikz_re = regex(r"\\begin\{tikzpicture\}(?:\s*\[[^\]]*\])?|\\end\{tikzpicture\}")?;
    let mut result = String::with_capacity(latex.len());
    let mut depth = 0usize;
    let mut nested = false;
    let mut picture_start = 0;
    let mut position = 0;

    for capture in tikz_re.captures_iter(latex) {
        let whole = capture.get(0).expect("TikZ regex has a full match");
        let is_begin = whole.as_str().starts_with(r"\begin");
        if is_begin {
            if depth == 0 {
                picture_start = whole.start();
                nested = false;
            } else {
                nested = true;
            }
            depth += 1;
            continue;
        }

        if depth == 0 {
            return Err(error("Unmatched \\end{tikzpicture}."));
        }
        depth -= 1;
        if depth == 0 {
            result.push_str(&latex[position..picture_start]);
            if nested {
                result.push_str(r"\textit{[Nested TikZ diagram omitted during conversion]}");
            } else {
                result.push_str(&latex[picture_start..whole.end()]);
            }
            position = whole.end();
        }
    }

    if depth != 0 {
        return Err(error("Unclosed \\begin{tikzpicture}."));
    }
    result.push_str(&latex[position..]);
    Ok(result)
}

fn normalize_cancelasx(latex: &str) -> AppResult<String> {
    let latex = remove_newcommand_definition(latex, "cancelasX@")?;
    let latex = remove_newcommand_definition(&latex, "cancelasX")?;
    replace_latex_command(&latex, "cancelasX", false, 1, |arguments| {
        Ok(format!(r"\cancel{{{}}}", arguments[0]))
    })
}

fn remove_newcommand_definition(latex: &str, command: &str) -> AppResult<String> {
    let pattern = format!(
        r"\\(?:newcommand|renewcommand|providecommand)\*?\s*\{{\s*\\{}\s*\}}",
        regex::escape(command)
    );
    let declaration_re = regex(&pattern)?;
    let mut result = String::with_capacity(latex.len());
    let mut copied_until = 0;
    let mut search_from = 0;

    while let Some(declaration) = declaration_re.find(&latex[search_from..]) {
        let start = search_from + declaration.start();
        let mut body_start = search_from + declaration.end();
        while latex
            .as_bytes()
            .get(body_start)
            .is_some_and(u8::is_ascii_whitespace)
        {
            body_start += 1;
        }
        if latex.as_bytes().get(body_start) == Some(&b'[') {
            body_start = latex[body_start + 1..]
                .find(']')
                .map(|offset| body_start + offset + 2)
                .ok_or_else(|| error(format!("Unclosed argument count for \\{command}.")))?;
        }
        let (_, end) = read_latex_group(latex, body_start)?;

        result.push_str(&latex[copied_until..start]);
        result.extend(std::iter::repeat_n(
            '\n',
            latex[start..end].matches('\n').count(),
        ));
        copied_until = end;
        search_from = end;
    }

    result.push_str(&latex[copied_until..]);
    Ok(result)
}

pub(crate) fn read_latex_group(input: &str, start: usize) -> AppResult<(String, usize)> {
    let mut opening = start;
    while input
        .as_bytes()
        .get(opening)
        .is_some_and(u8::is_ascii_whitespace)
    {
        opening += 1;
    }
    if input.as_bytes().get(opening) != Some(&b'{') {
        return Err(error("Expected a braced LaTeX table argument."));
    }

    let content_start = opening + 1;
    let mut depth = 1usize;
    let mut index = content_start;
    let mut backslashes = 0usize;
    while index < input.len() {
        let character = input[index..]
            .chars()
            .next()
            .expect("index is within the input");
        let escaped = backslashes % 2 == 1;
        if !escaped {
            match character {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok((input[content_start..index].to_string(), index + 1));
                    }
                }
                _ => {}
            }
        }
        if character == '\\' {
            backslashes += 1;
        } else {
            backslashes = 0;
        }
        index += character.len_utf8();
    }
    Err(error("Unclosed braced LaTeX table argument."))
}

pub(crate) fn replace_latex_command(
    input: &str,
    command: &str,
    optional_argument: bool,
    argument_count: usize,
    mut replacement: impl FnMut(&[String]) -> AppResult<String>,
) -> AppResult<String> {
    let needle = format!(r"\{command}");
    let mut result = String::with_capacity(input.len());
    let mut position = 0;
    while let Some(relative_start) = input[position..].find(&needle) {
        let start = position + relative_start;
        let mut arguments_start = start + needle.len();
        if input
            .as_bytes()
            .get(arguments_start)
            .is_some_and(u8::is_ascii_alphabetic)
            || (command == "caption" && input.as_bytes().get(arguments_start) == Some(&b'*'))
        {
            result.push_str(&input[position..arguments_start]);
            position = arguments_start;
            continue;
        }

        result.push_str(&input[position..start]);
        if optional_argument {
            while input
                .as_bytes()
                .get(arguments_start)
                .is_some_and(u8::is_ascii_whitespace)
            {
                arguments_start += 1;
            }
            if input.as_bytes().get(arguments_start) == Some(&b'[') {
                let end = input[arguments_start + 1..]
                    .find(']')
                    .map(|offset| arguments_start + 1 + offset + 1)
                    .ok_or_else(|| error("Unclosed optional LaTeX table argument."))?;
                arguments_start = end;
            }
        }

        let mut arguments = Vec::with_capacity(argument_count);
        for _ in 0..argument_count {
            let (argument, end) = read_latex_group(input, arguments_start)?;
            arguments.push(argument);
            arguments_start = end;
        }
        result.push_str(&replacement(&arguments)?);
        position = arguments_start;
    }
    result.push_str(&input[position..]);
    Ok(result)
}

pub(crate) fn normalize_tabular_body(body: &str) -> AppResult<String> {
    let has_multirow_header = body.contains(r"\multirow");
    let body = replace_latex_command(body, "grouprow", false, 3, |arguments| {
        Ok(format!(
            r"\multicolumn{{6}}{{@{{}}l}}{{\textit{{{}}}}} & \textit{{{}}} & \textit{{{}}}\\[1pt]",
            arguments[0], arguments[1], arguments[2]
        ))
    })?;
    let body = replace_latex_command(&body, "recqps", false, 2, |arguments| {
        Ok(format!("{} / {}", arguments[0].trim(), arguments[1].trim()))
    })?;
    let body = replace_latex_command(&body, "multirow", false, 3, |arguments| {
        Ok(arguments[2].clone())
    })?;
    let line_break_re = regex(r"\\\\(?:\s*\[[^\]]*\])?")?;
    let body = replace_latex_command(&body, "makecell", true, 1, |arguments| {
        Ok(line_break_re.replace_all(&arguments[0], " ").into_owned())
    })?;
    let body = replace_latex_command(&body, "shortstack", true, 1, |arguments| {
        Ok(line_break_re.replace_all(&arguments[0], " ").into_owned())
    })?;
    let body = replace_latex_command(&body, "rowcolor", false, 1, |_| Ok(String::new()))?;
    let body = replace_latex_command(&body, "addlinespace", true, 0, |_| Ok(String::new()))?;
    let cmidrule_re = regex(r"\\cmidrule(?:\s*\([^)]*\))?\s*\{[^{}]*\}")?;
    let body = cmidrule_re.replace_all(&body, "");
    let rule_re = regex(r"\\(?:toprule|midrule|bottomrule)\b")?;
    let body = rule_re.replace_all(&body, "").into_owned();
    let body = if has_multirow_header {
        flatten_grouped_header_rows(&body)?
    } else {
        body
    };
    replace_latex_command(&body, "multicolumn", false, 3, |arguments| {
        let span = arguments[0]
            .trim()
            .parse::<usize>()
            .map_err(|_| error("Invalid \\multicolumn column count."))?;
        if span == 0 {
            return Err(error("\\multicolumn must span at least one column."));
        }
        Ok(format!("{}{}", arguments[2], " &".repeat(span - 1)))
    })
}

fn flatten_grouped_header_rows(body: &str) -> AppResult<String> {
    let row_break_re = regex(r"\\\\(?:\s*\[[^\]]*\])?")?;
    let Some(first_break) = row_break_re.find(body) else {
        return Ok(body.to_string());
    };
    let Some(second_break) = row_break_re.find_at(body, first_break.end()) else {
        return Ok(body.to_string());
    };
    let first_row = &body[..first_break.start()];
    let second_row = &body[first_break.end()..second_break.start()];
    if !first_row.contains(r"\multicolumn") {
        return Ok(body.to_string());
    }

    let mut groups = Vec::new();
    for cell in first_row.split('&') {
        let cell = cell.trim();
        if let Some(command_start) = cell.find(r"\multicolumn") {
            let arguments_start = command_start + r"\multicolumn".len();
            let (span, next) = read_latex_group(cell, arguments_start)?;
            let (_, next) = read_latex_group(cell, next)?;
            let (label, _) = read_latex_group(cell, next)?;
            let span = span
                .trim()
                .parse::<usize>()
                .map_err(|_| error("Invalid \\multicolumn column count."))?;
            if span == 0 {
                return Err(error("\\multicolumn must span at least one column."));
            }
            groups.push((label.trim().to_string(), span));
        } else {
            groups.push((cell.to_string(), 1));
        }
    }

    let subheaders = second_row.split('&').map(str::trim).collect::<Vec<_>>();
    if groups.iter().map(|(_, span)| span).sum::<usize>() != subheaders.len() {
        return Ok(body.to_string());
    }

    let mut headers = Vec::with_capacity(subheaders.len());
    let mut column = 0;
    for (group, span) in groups {
        for _ in 0..span {
            let subheader = subheaders[column];
            headers.push(if group.is_empty() {
                subheader.to_string()
            } else if subheader.is_empty() {
                group.clone()
            } else {
                format!("{group} ({subheader})")
            });
            column += 1;
        }
    }

    let leading_whitespace = &body[..body.len() - body.trim_start().len()];
    let remaining = &body[second_break.end()..];
    Ok(format!(
        "{leading_whitespace}{} \\\\{remaining}",
        headers.join(" & ")
    ))
}

pub(crate) fn normalize_tabular_environments(latex: &str) -> AppResult<String> {
    const ENVIRONMENTS: [(&str, &str); 2] = [
        (r"\begin{tabular}", r"\end{tabular}"),
        (r"\begin{tabular*}", r"\end{tabular*}"),
    ];
    let mut result = String::with_capacity(latex.len());
    let mut position = 0;
    loop {
        let next = ENVIRONMENTS
            .iter()
            .filter_map(|(begin, end)| {
                latex[position..]
                    .find(begin)
                    .map(|offset| (position + offset, begin, end))
            })
            .min_by_key(|(start, _, _)| *start);
        let Some((start, begin, end)) = next else {
            result.push_str(&normalize_display_math_spacing(&latex[position..])?);
            break;
        };
        let mut body_start = start + begin.len();
        let column_argument_count = if *begin == r"\begin{tabular*}" { 2 } else { 1 };
        for _ in 0..column_argument_count {
            let (_, argument_end) = read_latex_group(latex, body_start)?;
            body_start = argument_end;
        }
        let body_end = latex[body_start..]
            .find(end)
            .map(|offset| body_start + offset)
            .ok_or_else(|| error(format!("Unclosed LaTeX table environment {begin}.")))?;
        result.push_str(&normalize_display_math_spacing(&latex[position..start])?);
        result.push_str(&latex[start..body_start]);
        result.push_str(&normalize_tabular_body(&latex[body_start..body_end])?);
        result.push_str(end);
        position = body_end + end.len();
    }
    Ok(result)
}

pub(crate) fn folder_name(title: &str) -> String {
    let mut slug = String::new();
    let mut separator = false;
    for character in title.chars().flat_map(char::to_lowercase) {
        if character.is_alphanumeric() {
            if separator && !slug.is_empty() {
                slug.push('_');
            }
            slug.push(character);
            separator = false;
        } else {
            separator = true;
        }
    }
    slug
}

pub(crate) fn strip_latex_comments(latex: &str) -> String {
    latex
        .lines()
        .map(|line| {
            for (index, character) in line.char_indices() {
                if character != '%' {
                    continue;
                }
                let preceding_slashes = line[..index]
                    .chars()
                    .rev()
                    .take_while(|c| *c == '\\')
                    .count();
                if preceding_slashes % 2 == 0 {
                    return &line[..index];
                }
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn replace_math_environments(latex: &str) -> AppResult<NormalizedMath> {
    let begin_re = regex(r"\\begin\{(equation\*?|align\*?|gather\*?|multline\*?|flalign\*?)\}")?;
    let label_re = regex(r"\\label\{([^}]+)\}")?;
    let mut result = String::with_capacity(latex.len());
    let mut position = 0;
    let mut equation_labels = Vec::new();
    let mut equation_numbers = HashMap::new();
    let mut equation_number = 0;
    let mut count = 0;

    while let Some(opening) = begin_re.captures(&latex[position..]) {
        let whole = opening.get(0).expect("opening regex has a full match");
        let start = position + whole.start();
        let body_start = position + whole.end();
        let environment = opening[1].to_string();
        let ending = format!("\\end{{{environment}}}");
        let body_end = latex[body_start..]
            .find(&ending)
            .map(|offset| body_start + offset)
            .ok_or_else(|| error(format!("Unclosed LaTeX environment {environment}")))?;
        result.push_str(&latex[position..start]);

        let body = &latex[body_start..body_end];
        let labels = label_re
            .captures_iter(body)
            .map(|capture| capture[1].to_string())
            .collect::<Vec<_>>();
        let mut body = label_re.replace_all(body, "").trim().to_string();
        equation_labels.extend(labels.iter().cloned());

        if !environment.ends_with('*') {
            equation_number += 1;
            for label in &labels {
                equation_numbers.insert(label.clone(), equation_number);
            }
        }
        if environment.starts_with("align") || environment.starts_with("flalign") {
            body = format!("\\begin{{aligned}}\n{body}\n\\end{{aligned}}");
        } else if environment.starts_with("gather") || environment.starts_with("multline") {
            body = format!("\\begin{{gathered}}\n{body}\n\\end{{gathered}}");
        }
        if !environment.ends_with('*') {
            body.push_str(&format!("\\tag{{{equation_number}}}"));
        }
        for label in labels {
            result.push_str(&format!("\\hypertarget{{{label}}}{{}}\n"));
        }
        result.push_str(&format!("\n\\[\n{body}\n\\]\n\n"));
        position = body_end + ending.len();
        count += 1;
    }
    result.push_str(&latex[position..]);
    Ok((result, equation_labels, equation_numbers, count))
}

pub(crate) fn add_algorithm_targets(latex: &str) -> AppResult<(String, Vec<String>)> {
    let begin_re = regex(r"\\begin\{(algorithm\*?)\}")?;
    let label_re = regex(r"\\label\{(alg:[^}]+)\}")?;
    let caption_re = regex(r"\\caption(?:\[[^\]]*\])?\s*\{")?;
    let mut result = String::with_capacity(latex.len());
    let mut labels = Vec::new();
    let mut position = 0;

    while let Some(opening) = begin_re.captures(&latex[position..]) {
        let whole = opening.get(0).expect("opening regex has a full match");
        let start = position + whole.start();
        let body_start = position + whole.end();
        let environment = opening[1].to_string();
        let ending = format!("\\end{{{environment}}}");
        let body_end = latex[body_start..]
            .find(&ending)
            .map(|offset| body_start + offset)
            .ok_or_else(|| error(format!("Unclosed LaTeX environment {environment}")))?;
        result.push_str(&latex[position..start]);
        let body = &latex[body_start..body_end];
        let found_labels = label_re
            .captures_iter(body)
            .map(|capture| capture[1].to_string())
            .collect::<Vec<_>>();
        let caption = extract_braced_value(body, caption_re.as_str())?;
        if let Some(normalized) = render_algorithmic_environment(body, caption.as_deref())? {
            for label in &found_labels {
                result.push_str(&format!("\\hypertarget{{{label}}}{{}}\n"));
            }
            result.push_str(&normalized);
        } else {
            let body = label_re.replace_all(body, "").into_owned();
            for label in &found_labels {
                result.push_str(&format!("\\hypertarget{{{label}}}{{}}\n"));
            }
            result.push_str(&format!("\\begin{{{environment}}}{body}{ending}"));
        }
        labels.extend(found_labels);
        position = body_end + ending.len();
    }
    result.push_str(&latex[position..]);
    Ok((result, labels))
}

fn render_algorithmic_environment(
    algorithm: &str,
    caption: Option<&str>,
) -> AppResult<Option<String>> {
    let algorithmic_re =
        regex(r"(?s)\\begin\{algorithmic\}(?:\[[^\]]*\])?(.*?)\\end\{algorithmic\}")?;
    let Some(algorithmic) = algorithmic_re.captures(algorithm) else {
        return Ok(None);
    };
    let call_normalized = replace_latex_command(&algorithmic[1], "Call", false, 2, |arguments| {
        let function = arguments[0].trim();
        let argument = arguments[1].trim();
        let wrapped_in_math = argument.starts_with('$') && argument.ends_with('$');
        let argument = if wrapped_in_math {
            argument[1..argument.len() - 1].trim()
        } else {
            argument
        };
        let call = format!(r"\operatorname{{{function}}}\left({argument}\right)");
        Ok(if wrapped_in_math {
            format!("${call}$")
        } else {
            call
        })
    })?;
    let inline_return_re = regex(r"\\Return\b")?;
    let call_normalized = inline_return_re
        .replace_all(&call_normalized, r"\textbf{Return:}")
        .into_owned();
    let command_re = regex(
        r"(?m)^[ \t]*\\(Require|Ensure|State|ForAll|For|If|While|Else|EndFor|EndIf|EndWhile|Return|Comment)\b",
    )?;
    let line_label_re = regex(r"\\label\{(line:[^}]+)\}")?;
    let commands = command_re
        .captures_iter(&call_normalized)
        .map(|capture| {
            (
                capture[1].to_string(),
                capture
                    .get(0)
                    .expect("algorithm command has a full match")
                    .start(),
                capture
                    .get(0)
                    .expect("algorithm command has a full match")
                    .end(),
            )
        })
        .collect::<Vec<_>>();
    if commands.is_empty() {
        return Ok(None);
    }

    let mut result = String::new();
    if let Some(caption) = caption.filter(|caption| !caption.trim().is_empty()) {
        result.push_str(&format!("\\textbf{{Algorithm:}} {caption}\\par\n"));
    }
    let mut list_open = false;
    let mut nested_lists = 0usize;
    for (index, (command, _, body_start)) in commands.iter().enumerate() {
        let body_end = commands
            .get(index + 1)
            .map_or(call_normalized.len(), |next| next.1);
        let command_body = &call_normalized[*body_start..body_end];
        let line_labels = line_label_re
            .captures_iter(command_body)
            .map(|capture| capture[1].to_string())
            .collect::<Vec<_>>();
        let command_body = line_label_re.replace_all(command_body, "");
        let command_body = command_body
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let (text, rest) = if matches!(command.as_str(), "ForAll" | "For" | "If" | "While") {
            let (argument, end) = read_latex_group(&command_body, 0)?;
            (argument, command_body[end..].trim().to_string())
        } else {
            (command_body.clone(), String::new())
        };
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let rest = rest.split_whitespace().collect::<Vec<_>>().join(" ");
        let anchors = line_labels
            .iter()
            .map(|label| format!(r"\hypertarget{{{label}}}{{}}"))
            .collect::<Vec<_>>()
            .join(" ");

        match command.as_str() {
            "Require" | "Ensure" => {
                let heading = if command == "Require" {
                    "Input"
                } else {
                    "Output"
                };
                result.push_str(&format!(
                    "\\textbf{{{heading}:}} {} {anchors}\\par\n",
                    command_body.trim()
                ));
            }
            "State" | "Return" | "Comment" | "ForAll" | "For" | "If" | "While" | "Else" => {
                if !list_open {
                    result.push_str("\\begin{enumerate}\n");
                    list_open = true;
                }
                result.push_str("\\item ");
                match command.as_str() {
                    "Return" => result.push_str("\\textbf{Return:} "),
                    "Comment" => result.push_str("\\emph{"),
                    "ForAll" | "For" => result.push_str("\\textbf{For each} "),
                    "If" => result.push_str("\\textbf{If} "),
                    "While" => result.push_str("\\textbf{While} "),
                    "Else" => result.push_str("\\textbf{Else} "),
                    _ => {}
                }
                result.push_str(text.trim());
                if command == "Comment" {
                    result.push('}');
                }
                if matches!(command.as_str(), "ForAll" | "For" | "If" | "While") {
                    result.push(':');
                }
                if !rest.is_empty() {
                    result.push(' ');
                    result.push_str(&rest);
                }
                if !anchors.is_empty() {
                    result.push(' ');
                    result.push_str(&anchors);
                }
                result.push('\n');
                if matches!(command.as_str(), "ForAll" | "For" | "If" | "While") {
                    result.push_str("\\begin{itemize}\n");
                    nested_lists += 1;
                }
            }
            "EndFor" | "EndIf" | "EndWhile" => {
                if nested_lists > 0 {
                    result.push_str("\\end{itemize}\n");
                    nested_lists -= 1;
                }
                if !anchors.is_empty() {
                    result.push_str(&format!("{anchors}\n"));
                }
            }
            _ => {}
        }
    }
    while nested_lists > 0 {
        result.push_str("\\end{itemize}\n");
        nested_lists -= 1;
    }
    if list_open {
        result.push_str("\\end{enumerate}\n");
    }
    Ok(Some(result))
}

pub(crate) fn find_main_tex(directory: &Path) -> AppResult<PathBuf> {
    let mut files = Vec::new();
    collect_tex_files(directory, &mut files)?;
    files.sort();
    for preferred in ["main.tex", "arxiv.tex", "paper.tex"] {
        if let Some(path) = files
            .iter()
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case(preferred))
            })
            .min_by_key(|path| path.components().count())
        {
            return Ok(path.clone());
        }
    }
    let title_re = regex(r"\\(?:icmltitle|title)\s*(?:\[[^\]]*\]\s*)?\{")?;
    let document_re = regex(r"\\begin\{document\}")?;
    let candidates = files
        .iter()
        .filter_map(|path| {
            let text = fs::read_to_string(path).ok()?;
            let text = strip_latex_comments(&text);
            (title_re.is_match(&text) && document_re.is_match(&text)).then_some(path.clone())
        })
        .collect::<Vec<_>>();
    if candidates.len() == 1 {
        return Ok(candidates[0].clone());
    }
    if files.len() == 1 {
        return Ok(files.remove(0));
    }
    Err(error(format!(
        "Could not identify a unique main TeX file in {}. Pass --source explicitly.",
        directory.display()
    )))
}

pub(crate) fn expand_tex_file(
    path: &Path,
    root_dir: &Path,
    active: &mut HashSet<PathBuf>,
) -> AppResult<String> {
    let path = path.canonicalize()?;
    if !active.insert(path.clone()) {
        return Err(error(format!(
            "Cyclic TeX input detected at {}.",
            path.display()
        )));
    }
    let source = strip_latex_comments(&fs::read_to_string(&path)?);
    let input_re = regex(r"\\(?:input|include)\s*\{([^}]+)\}")?;
    let svg_width_re = regex(r"\\def\s*\\svgwidth\s*\{([^}]+)\}")?;
    let mut expanded = String::with_capacity(source.len());
    let mut position = 0;
    for capture in input_re.captures_iter(&source) {
        let whole = capture.get(0).expect("input regex has a full match");
        expanded.push_str(&source[position..whole.start()]);
        let name = capture[1].trim();
        if let Some(pdf_tex_name) = name.strip_suffix(".pdf_tex") {
            let pdf_name = format!("{pdf_tex_name}.pdf");
            let mut pdf_path = root_dir.join(&pdf_name);
            if !pdf_path.is_file() {
                pdf_path = path
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join(&pdf_name);
            }
            if !pdf_path.is_file() {
                return Err(error(format!(
                    "Missing companion PDF for Inkscape overlay {name:?}."
                )));
            }
            let width = svg_width_re
                .captures_iter(&source[..whole.start()])
                .last()
                .map(|width| width[1].trim().to_string());
            if let Some(width) = width {
                expanded.push_str(&format!(r"\includegraphics[width={width}]{{{pdf_name}}}"));
            } else {
                expanded.push_str(&format!(r"\includegraphics{{{pdf_name}}}"));
            }
            position = whole.end();
            continue;
        }
        let mut input_path = root_dir.join(name);
        if input_path.extension().is_none() {
            input_path.set_extension("tex");
        }
        if !input_path.is_file() {
            input_path = path.parent().unwrap_or_else(|| Path::new(".")).join(name);
            if input_path.extension().is_none() {
                input_path.set_extension("tex");
            }
        }
        let content = expand_tex_file(&input_path, root_dir, active)?;
        expanded.push_str(&content);
        expanded.push('\n');
        position = whole.end();
    }
    expanded.push_str(&source[position..]);
    active.remove(&path);
    Ok(expanded)
}
