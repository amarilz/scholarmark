# ScholarMark

Converts arXiv LaTeX sources to Markdown and extracts figures.

Tested on macOS with Pandoc 3.14 on `PATH` and macOS `sips` for PDF-to-PNG conversion.

```sh
./scholarmark --archive paper.tar.gz --output-root output
./scholarmark --source main.tex --bibliography main.bbl --output-root output
```
