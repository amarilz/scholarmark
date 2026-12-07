use crate::common::{AppResult, error, regex};
use regex::Captures;
use std::collections::HashMap;

#[derive(Clone, Default)]
struct TableCell {
    text: String,
    alignment: Option<String>,
}

pub(crate) fn markdownize_html(markdown: &str) -> AppResult<String> {
    let markdown = mathml_to_markdown(markdown)?;
    let markdown = code_blocks_to_markdown(&markdown)?;
    let markdown = inline_html_to_markdown(&markdown)?;
    let markdown = tables_to_markdown(&markdown)?;
    let markdown = figures_to_markdown(&markdown)?;
    escape_math_pipes_in_markdown_tables(&markdown)
}

pub(crate) fn compact_algorithm_lists(markdown: &str) -> String {
    let lines = markdown.split_inclusive('\n').collect::<Vec<_>>();
    let mut result = String::with_capacity(markdown.len());
    let mut in_algorithm = false;
    let mut list_started = false;

    for (index, line) in lines.iter().enumerate() {
        if !in_algorithm && line.trim_start().starts_with("**Algorithm:**") {
            in_algorithm = true;
            list_started = false;
        }

        if in_algorithm && line.trim().is_empty() {
            if !list_started {
                if result.ends_with('\n') {
                    result.pop();
                    result.push_str("  \n");
                }
                continue;
            }
            let next_line = lines[index + 1..]
                .iter()
                .find(|candidate| !candidate.trim().is_empty());
            if next_line.is_none()
                || next_line.is_some_and(|candidate| is_algorithm_list_line(candidate))
            {
                continue;
            }
            in_algorithm = false;
            result.push_str(line);
            continue;
        }

        if in_algorithm {
            if list_started && !is_algorithm_list_line(line) {
                in_algorithm = false;
            } else if is_algorithm_list_line(line) {
                list_started = true;
            }
        }
        result.push_str(line);
    }

    result
}

fn is_algorithm_list_line(line: &str) -> bool {
    let line = line.trim_start();
    if line.starts_with("- ") || line.starts_with("+ ") || line.starts_with("* ") {
        return true;
    }
    if line.starts_with(":::") {
        return true;
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    digits > 0 && line[digits..].starts_with(". ")
}

fn escape_math_pipes_in_markdown_tables(input: &str) -> AppResult<String> {
    let lines = input.split_inclusive('\n').collect::<Vec<_>>();
    let is_separator = |line: &str| {
        let line = line.trim();
        if !line.starts_with('|') || !line.ends_with('|') {
            return false;
        }
        line[1..line.len() - 1].split('|').all(|cell| {
            let cell = cell.trim().trim_matches(':');
            cell.len() >= 2 && cell.chars().all(|character| character == '-')
        })
    };

    let mut result = String::with_capacity(input.len());
    let mut index = 0;
    while index < lines.len() {
        if index + 1 < lines.len() && lines[index].contains('|') && is_separator(lines[index + 1]) {
            result.push_str(lines[index]);
            result.push_str(lines[index + 1]);
            index += 2;
            while index < lines.len() {
                let row = lines[index].trim();
                if !row.starts_with('|') || !row.ends_with('|') {
                    break;
                }
                result.push_str(&escape_math_pipes_in_table_row(lines[index]));
                index += 1;
            }
        } else {
            result.push_str(lines[index]);
            index += 1;
        }
    }
    Ok(result)
}

fn escape_math_pipes_in_table_row(row: &str) -> String {
    let mut result = String::with_capacity(row.len());
    let mut characters = row.char_indices().peekable();
    let mut in_math = false;
    while let Some((index, character)) = characters.next() {
        if character == '$' && !is_escaped(row, index) {
            if characters.peek().is_some_and(|(_, next)| *next == '$') {
                characters.next();
                result.push_str("$$");
                in_math = !in_math;
                continue;
            }
            result.push(character);
            in_math = !in_math;
        } else if character == '|' && in_math {
            let escaped = is_escaped(row, index);
            if escaped {
                result.pop();
            }
            result.push_str(if escaped { r"\Vert{}" } else { r"\vert{}" });
        } else {
            result.push(character);
        }
    }
    result
}

fn is_escaped(value: &str, index: usize) -> bool {
    value[..index]
        .chars()
        .rev()
        .take_while(|character| *character == '\\')
        .count()
        % 2
        == 1
}

fn code_blocks_to_markdown(input: &str) -> AppResult<String> {
    let source_code_re = regex(
        r#"(?is)<div\b([^>]*\bclass=["'][^"']*\bsourceCode\b[^"']*["'][^>]*)>\s*<pre\b[^>]*>(.*?)</pre\s*>\s*</div\s*>"#,
    )?;
    let language_re = regex(r#"(?is)\bdata-language\s*=\s*["']([^"']+)["']"#)?;
    let span_re = regex(r"(?is)</?span\b[^>]*>")?;
    let line_anchor_re = regex(r"\[\]\{#cb\d+-\d+\}\[\]\(#cb\d+-\d+\)")?;
    Ok(source_code_re
        .replace_all(input, |capture: &Captures<'_>| {
            let language = language_re
                .captures(&capture[1])
                .map(|language| language[1].to_ascii_lowercase())
                .unwrap_or_default();
            let code = line_anchor_re.replace_all(&capture[2], "");
            let code = span_re.replace_all(&code, "");
            let code = decode_xml_entities(code.trim_end());
            format!("```{language}\n{}\n```", code.trim_end())
        })
        .into_owned())
}

fn mathml_to_markdown(input: &str) -> AppResult<String> {
    let math_re = regex(r#"(?is)<math\b([^>]*)>(.*?)</math\s*>"#)?;
    let annotation_re = regex(
        r#"(?is)<annotation\b[^>]*encoding=["']application/x-tex["'][^>]*>(.*?)</annotation\s*>"#,
    )?;
    let block_re = regex(r#"(?i)\bdisplay\s*=\s*["']block["']"#)?;
    let mut result = String::with_capacity(input.len());
    let mut position = 0;

    for capture in math_re.captures_iter(input) {
        let whole = capture.get(0).expect("MathML regex has a full match");
        result.push_str(&input[position..whole.start()]);
        if let Some(annotation) = annotation_re.captures(&capture[2]) {
            let tex = decode_xml_entities(&annotation[1]);
            if block_re.is_match(&capture[1]) {
                result.push_str(&format!("$$\n{}\n$$", tex.trim()));
            } else {
                result.push_str(&format!("${}$", tex.trim()));
            }
        } else {
            result.push_str(whole.as_str());
        }
        position = whole.end();
    }

    result.push_str(&input[position..]);
    Ok(result)
}

fn decode_xml_entities(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut position = 0;

    while let Some(offset) = input[position..].find('&') {
        let start = position + offset;
        result.push_str(&input[position..start]);
        let Some(end_offset) = input[start..].find(';') else {
            result.push_str(&input[start..]);
            return result;
        };
        let end = start + end_offset;
        let entity = &input[start + 1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => {
                entity[1..].parse::<u32>().ok().and_then(char::from_u32)
            }
            _ => None,
        };
        if let Some(character) = decoded {
            result.push(character);
        } else {
            result.push_str(&input[start..=end]);
        }
        position = end + 1;
    }

    result.push_str(&input[position..]);
    result
}

fn inline_html_to_markdown(input: &str) -> AppResult<String> {
    let mut result = String::with_capacity(input.len());
    let mut segment_start = 0;
    let mut position = 0;
    while position < input.len() {
        if input.as_bytes()[position] == b'$' && !is_escaped(input, position) {
            let delimiter_len = if input.as_bytes().get(position + 1) == Some(&b'$') {
                2
            } else {
                1
            };
            if let Some(end) = find_math_end(input, position + delimiter_len, delimiter_len) {
                result.push_str(&inline_html_to_markdown_text(
                    &input[segment_start..position],
                )?);
                let math = &input[position..end];
                if delimiter_len == 1 {
                    result.push_str(&math.split_whitespace().collect::<Vec<_>>().join(" "));
                } else {
                    result.push_str(math);
                }
                segment_start = end;
                position = end;
                continue;
            }
        }
        position += input[position..]
            .chars()
            .next()
            .expect("position is inside the input")
            .len_utf8();
    }
    result.push_str(&inline_html_to_markdown_text(&input[segment_start..])?);
    Ok(result)
}

fn find_math_end(input: &str, mut position: usize, delimiter_len: usize) -> Option<usize> {
    while position < input.len() {
        if input.as_bytes()[position] == b'$' && !is_escaped(input, position) {
            let is_double = input.as_bytes().get(position + 1) == Some(&b'$');
            if (delimiter_len == 2 && is_double) || (delimiter_len == 1 && !is_double) {
                return Some(position + delimiter_len);
            }
            position += if is_double { 2 } else { 1 };
        } else {
            position += input[position..]
                .chars()
                .next()
                .expect("position is inside the input")
                .len_utf8();
        }
    }
    None
}

fn inline_html_to_markdown_text(input: &str) -> AppResult<String> {
    let mut result = input.to_string();
    for (tag, marker) in [("strong", "**"), ("em", "*"), ("u", "=="), ("code", "`")] {
        let opening_re = regex(&format!(r"(?is)<{tag}\b[^>]*>"))?;
        let closing_re = regex(&format!(r"(?is)</{tag}\s*>"))?;
        result = opening_re.replace_all(&result, marker).into_owned();
        result = closing_re.replace_all(&result, marker).into_owned();
    }

    let anchor_re = regex(r"(?is)<a\b([^>]*)>(.*?)</a\s*>")?;
    let href_re = regex(r#"(?is)\bhref\s*=\s*(?:"([^"]*)"|'([^']*)')"#)?;
    result = anchor_re
        .replace_all(&result, |capture: &Captures<'_>| {
            let href = href_re
                .captures(&capture[1])
                .and_then(|href| href.get(1).or_else(|| href.get(2)))
                .map(|href| href.as_str());
            match href {
                Some(href) => format!("[{}]({href})", &capture[2]),
                None => capture[2].to_string(),
            }
        })
        .into_owned();

    let span_re = regex(r"(?is)<span\b([^>]*)>(.*?)</span\s*>")?;
    let id_re = regex(r#"(?is)\bid\s*=\s*(?:"([^"]*)"|'([^']*)')"#)?;
    result = span_re
        .replace_all(&result, |capture: &Captures<'_>| {
            let id = id_re
                .captures(&capture[1])
                .and_then(|id| id.get(1).or_else(|| id.get(2)))
                .map(|id| id.as_str());
            match id {
                Some(id) => format!("[]{{#{}}}{}", id.replace('}', r"\}"), &capture[2]),
                None => capture[2].to_string(),
            }
        })
        .into_owned();

    Ok(result)
}

fn tables_to_markdown(input: &str) -> AppResult<String> {
    let table_re = regex(r"(?is)<table\b[^>]*>(.*?)</table\s*>")?;
    let row_re = regex(r"(?is)<tr\b[^>]*>(.*?)</tr\s*>")?;
    let cell_re = regex(r"(?is)<t[dh]\b([^>]*)>(.*?)</t[dh]\s*>")?;
    let rowspan_re = regex(r#"(?i)\browspan\s*=\s*["']?(\d+)"#)?;
    let alignment_re = regex(r"(?i)\btext-align\s*:\s*(left|center|right)\b")?;
    let mut result = String::with_capacity(input.len());
    let mut position = 0;

    for capture in table_re.captures_iter(input) {
        let whole = capture.get(0).expect("table regex has a full match");
        result.push_str(&input[position..whole.start()]);
        let mut rows: Vec<Vec<Option<TableCell>>> = Vec::new();
        let mut active_rowspans: HashMap<usize, (TableCell, usize)> = HashMap::new();

        for row_capture in row_re.captures_iter(&capture[1]) {
            let mut row = Vec::new();
            let mut next_rowspans = HashMap::new();
            for (column, (cell, remaining)) in active_rowspans.drain() {
                set_cell(&mut row, column, cell.clone());
                if remaining > 1 {
                    next_rowspans.insert(column, (cell, remaining - 1));
                }
            }

            let mut column = 0;
            for cell_capture in cell_re.captures_iter(&row_capture[1]) {
                while row.get(column).is_some_and(Option::is_some) {
                    column += 1;
                }
                let attributes = &cell_capture[1];
                let text = cell_capture[2]
                    .replace(['\r', '\n'], " ")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .replace('|', r"\|");
                let alignment = alignment_re
                    .captures(attributes)
                    .map(|alignment| alignment[1].to_ascii_lowercase());
                let cell = TableCell { text, alignment };
                let rowspan = rowspan_re
                    .captures(attributes)
                    .map(|span| span[1].parse::<usize>())
                    .transpose()
                    .map_err(|parse_error| error(format!("Invalid table rowspan: {parse_error}")))?
                    .unwrap_or(1);
                if rowspan == 0 {
                    return Err(error("A table cell cannot have a zero rowspan."));
                }
                set_cell(&mut row, column, cell.clone());
                if rowspan > 1 {
                    next_rowspans.insert(column, (cell, rowspan - 1));
                }
                column += 1;
            }
            active_rowspans = next_rowspans;
            rows.push(row);
        }

        if rows.is_empty() {
            return Err(error("Could not parse an HTML table with no rows."));
        }
        let column_count = rows.iter().map(Vec::len).max().unwrap_or_default();
        let mut rows = rows
            .into_iter()
            .map(|mut row| {
                row.resize_with(column_count, || None);
                row.into_iter()
                    .map(Option::unwrap_or_default)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();

        let header = rows.remove(0);
        let mut table = vec![render_table_row(&header)];
        table.push(format!(
            "| {} |",
            header
                .iter()
                .map(|cell| match cell.alignment.as_deref() {
                    Some("left") => ":---",
                    Some("center") => ":---:",
                    Some("right") => "---:",
                    _ => "---",
                })
                .collect::<Vec<_>>()
                .join(" | ")
        ));
        table.extend(rows.iter().map(|row| render_table_row(row)));
        result.push_str(&table.join("\n"));
        position = whole.end();
    }

    result.push_str(&input[position..]);
    Ok(result)
}

fn figures_to_markdown(input: &str) -> AppResult<String> {
    let tag_re = regex(r"(?is)</?figure\b[^>]*>")?;
    let opening_id_re = regex(r#"(?is)\bid\s*=\s*["']([^"']+)["']"#)?;
    let caption_re = regex(r"(?is)<figcaption\b[^>]*>(.*?)</figcaption\s*>")?;
    let wrapper_re = regex(r"(?is)</?(?:div|p)\b[^>]*>")?;
    let break_re = regex(r"(?is)<br\s*/?>")?;
    let mut result = String::with_capacity(input.len());
    let mut position = 0;

    while let Some(opening) = tag_re.captures(&input[position..]) {
        let opening_tag = opening.get(0).expect("figure tag regex has a full match");
        if opening_tag.as_str().starts_with("</") {
            result.push_str(&input[position..position + opening_tag.end()]);
            position += opening_tag.end();
            continue;
        }

        let start = position + opening_tag.start();
        let content_start = position + opening_tag.end();
        let mut depth = 1usize;
        let mut closing = None;
        for tag in tag_re.captures_iter(&input[content_start..]) {
            let matched = tag.get(0).expect("figure tag regex has a full match");
            if matched.as_str().starts_with("</") {
                depth -= 1;
                if depth == 0 {
                    closing = Some((
                        content_start + matched.start(),
                        content_start + matched.end(),
                    ));
                    break;
                }
            } else {
                depth += 1;
            }
        }
        let Some((content_end, after_figure)) = closing else {
            result.push_str(&input[position..]);
            return Ok(result);
        };

        result.push_str(&input[position..start]);
        let nested = figures_to_markdown(&input[content_start..content_end])?;
        let caption = caption_re
            .captures(&nested)
            .map(|caption| caption[1].trim().to_string());
        let contents = caption_re.replace_all(&nested, "").into_owned();
        let contents = break_re.replace_all(&contents, "\n").into_owned();
        let contents = wrapper_re.replace_all(&contents, "\n\n").into_owned();

        let mut blocks = Vec::new();
        if let Some(id) = opening_id_re
            .captures(opening_tag.as_str())
            .map(|id| id[1].replace('}', r"\}"))
        {
            blocks.push(format!("[]{{#{id}}}"));
        }
        let contents = contents.trim();
        if !contents.is_empty() {
            blocks.push(contents.to_string());
        }
        if let Some(caption) = caption.filter(|caption| !caption.is_empty()) {
            blocks.push(caption);
        }
        result.push_str(&blocks.join("\n\n"));
        position = after_figure;
    }

    result.push_str(&input[position..]);
    Ok(result)
}

fn set_cell(row: &mut Vec<Option<TableCell>>, column: usize, cell: TableCell) {
    if row.len() <= column {
        row.resize_with(column + 1, || None);
    }
    row[column] = Some(cell);
}

fn render_table_row(row: &[TableCell]) -> String {
    format!(
        "| {} |",
        row.iter()
            .map(|cell| cell.text.as_str())
            .collect::<Vec<_>>()
            .join(" | ")
    )
}
