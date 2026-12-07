use crate::{
    common::{AppResult, error},
    latex::paper_title,
};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

pub(crate) const OBSIDIAN_TABLE_FILTER: &str = r#"
local function promote_empty_pipe_header(markdown)
  local lines = {}
  for line in markdown:gmatch("[^\r\n]+") do
    lines[#lines + 1] = line
  end
  if #lines >= 3
    and lines[1]:match("^%s*|[%s|]*|%s*$")
    and lines[2]:find("---", 1, true) then
    lines[1] = lines[3]
    table.remove(lines, 3)
  end
  return table.concat(lines, "\n")
end

local function render_table(tbl)
  local identifier = tbl.attr.identifier
  local caption = tbl.caption.long
  tbl.attr.identifier = ""
  tbl.caption = pandoc.Caption()

  local rendered = pandoc.write(pandoc.Pandoc({tbl}), "gfm")
  rendered = rendered:gsub("%$`([^`\r\n]+)`%$", "$%1$")
  rendered = promote_empty_pipe_header(rendered)

  local blocks = {}
  if identifier ~= "" then
    local escaped = identifier
      :gsub("&", "&amp;")
      :gsub("<", "&lt;")
      :gsub(">", "&gt;")
      :gsub('"', "&quot;")
    blocks[#blocks + 1] = pandoc.RawBlock("html", '<span id="' .. escaped .. '"></span>\n')
  end
  blocks[#blocks + 1] = pandoc.RawBlock("markdown", rendered)
  for _, block in ipairs(caption) do
    blocks[#blocks + 1] = block
  end
  return blocks
end

function Pandoc(document)
  return document:walk({Table = render_table})
end
"#;

pub(crate) fn render_ast_blocks(api_version: &Value, blocks: Vec<Value>) -> AppResult<String> {
    let document = json!({
        "pandoc-api-version": api_version,
        "meta": {},
        "blocks": blocks
    });
    let input = serde_json::to_string(&document)?;
    pandoc(
        &[
            OsString::from("-f"),
            OsString::from("json"),
            OsString::from("-t"),
            OsString::from("markdown"),
            OsString::from("--wrap=none"),
        ],
        Path::new("."),
        Some(&input),
    )
}

pub(crate) fn document_metadata(latex: &str, source_dir: &Path) -> AppResult<String> {
    let document = pandoc(
        &[
            OsString::from("-f"),
            OsString::from("latex"),
            OsString::from("-t"),
            OsString::from("json"),
        ],
        source_dir,
        Some(latex),
    )?;
    let document: Value = serde_json::from_str(&document)?;
    let metadata = document
        .get("meta")
        .ok_or_else(|| error("Pandoc did not return document metadata."))?;
    let mut parts = vec![format!("# {}", paper_title(latex)?)];

    if let Some(author_list) = metadata
        .get("author")
        .and_then(|value| value.get("c"))
        .and_then(Value::as_array)
    {
        let author_blocks = author_list
            .iter()
            .filter_map(|author| {
                let content = author.get("c")?;
                let kind = author.get("t")?.as_str()?;
                match kind {
                    "MetaInlines" => Some(json!({"t": "Para", "c": content})),
                    "MetaString" => Some(json!({
                        "t": "Para",
                        "c": [{"t": "Str", "c": content}]
                    })),
                    _ => None,
                }
            })
            .collect::<Vec<_>>();
        if !author_blocks.is_empty() {
            parts.push(render_ast_blocks(
                &document["pandoc-api-version"],
                author_blocks,
            )?);
        }
    }

    if let Some(abstract_blocks) = metadata
        .get("abstract")
        .and_then(|value| value.get("c"))
        .and_then(Value::as_array)
    {
        parts.push("## Abstract".to_string());
        parts.push(render_ast_blocks(
            &document["pandoc-api-version"],
            abstract_blocks.clone(),
        )?);
    }
    Ok(parts.join("\n\n"))
}

pub(crate) fn pandoc(arguments: &[OsString], cwd: &Path, input: Option<&str>) -> AppResult<String> {
    let mut command = Command::new("pandoc");
    command.current_dir(cwd).args(arguments);
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|e| error(format!("Could not start Pandoc: {e}")))?;
    if let Some(input) = input {
        child
            .stdin
            .take()
            .ok_or_else(|| error("Could not open Pandoc stdin."))?
            .write_all(input.as_bytes())?;
    }
    let output = child.wait_with_output()?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.is_empty() {
        eprint!("{stderr}");
    }
    if !output.status.success() {
        return Err(error(format!(
            "Pandoc failed with exit code {}.",
            output.status.code().unwrap_or(-1)
        )));
    }
    String::from_utf8(output.stdout).map_err(|e| error(format!("Pandoc output is not UTF-8: {e}")))
}
