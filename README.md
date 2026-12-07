# ScholarMark

Converts arXiv LaTeX sources to Markdown and extracts figures.

Tested on macOS with Pandoc 3.14 on `PATH` and macOS `sips` for PDF-to-PNG conversion.

```sh
./arxiv-paper-md --archive paper.tar.gz --output-root output
./arxiv-paper-md --source main.tex --bibliography main.bbl --output-root output
```
