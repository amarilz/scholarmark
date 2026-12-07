use crate::{
    bibliography::{
        Citation, clean_cross_references, markdownize_csl_bibliography,
        normalize_bibliography_hrefs, normalize_bibtex, read_bibliography, render_bibliography,
        resolve_citations,
    },
    html::{compact_algorithm_lists, markdownize_html},
    latex::{
        add_algorithm_targets, expand_tex_file, find_main_tex, folder_name,
        normalize_tabular_environments, paper_title, prepare_latex_for_pandoc,
        replace_math_environments, strip_latex_comments, strip_maketitle,
    },
    media::{obsidianize_media, replace_pdf_media_link},
    output::media_dir_for,
    temp::TemporaryDirectory,
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

#[test]
fn strips_comments_without_dropping_escaped_percent() {
    assert_eq!(
        strip_latex_comments("Text \\% literal % remove me\nNext"),
        "Text \\% literal \nNext"
    );
}

#[test]
fn normalizes_numbered_equations_and_keeps_references() {
    let input = r"A\n\begin{equation}\label{eq:test}x = y\end{equation}\n";
    let (output, labels, numbers, count) = replace_math_environments(input).unwrap();
    assert_eq!(count, 1);
    assert_eq!(labels, ["eq:test"]);
    assert_eq!(numbers.get("eq:test"), Some(&1));
    assert!(output.contains(r"\tag{1}"));
    assert!(output.contains(r"\hypertarget{eq:test}{}"));
}

#[test]
fn renders_algorithmic_math_and_preserves_line_anchors() {
    let latex = r"\begin{algorithm}
\caption{Index construction}
\label{alg:index_building}
\begin{algorithmic}[1]
\Require Corpus $\mathbb{D}$ and bit width $b$
\Ensure Index $\mathcal{I}$
\State $C \gets \Call{Clustering}{\{v_k \mid v_k\in D_j\},|C|}$ \label{line:kmeans}
\ForAll{$D_j\in\mathbb{D}$}\label{line:encode-start}
\State \Call{RaBitQEncode}{$\mathcal{I},D_j,b$}
\EndFor
\label{line:encode-end}
\State \Return $\mathcal{I}$ \label{line:return-index}
\end{algorithmic}
\end{algorithm}";
    let (normalized, labels) = add_algorithm_targets(latex).unwrap();
    assert_eq!(labels, ["alg:index_building"]);
    assert!(normalized.contains(r"\operatorname{Clustering}"));
    assert!(normalized.contains(r"\operatorname{RaBitQEncode}"));
    assert!(normalized.contains(r"\mathbb{D}"));
    assert!(normalized.contains(r"\textbf{Return:}"));
    assert!(normalized.contains(r"\hypertarget{line:kmeans}{}"));
    assert!(normalized.contains(r"\hypertarget{line:encode-end}{}"));
    assert!(!normalized.contains(r"\begin{algorithmic}"));
    assert!(!normalized.contains(r"\Call"));
}

#[test]
fn compacts_algorithm_markdown_without_changing_surrounding_spacing() {
    let markdown = "**Algorithm:** Example\n\n**Input:** Q\n\n**Output:** D\n\n1. First row\n\n2. Second row\n\n    - Nested row\n\n3. Final row\n\nFollowing paragraph.\n\n1. Unrelated list item\n\n2. Another item\n";
    let compacted = compact_algorithm_lists(markdown);
    assert_eq!(
        compacted,
        "**Algorithm:** Example  \n**Input:** Q  \n**Output:** D  \n1. First row\n2. Second row\n    - Nested row\n3. Final row\n\nFollowing paragraph.\n\n1. Unrelated list item\n\n2. Another item\n"
    );
}

#[test]
fn normalizes_lemma_and_proof_environments_without_losing_math_labels() {
    let latex = r"\begin{lemma}[Safe upper bound]
\label{lem:safe_query_geometry}
Let $q_m$ be a unit vector and $\mathrm{MIP}(q_m,D_j)\leq u$.
\begin{equation}\label{eq:safe_bound}x=1\end{equation}
\end{lemma}
\begin{proof}
For any $v\in D_j$, $q_m^\top v\leq 1$. It follows that
\[
x=1
\]
Thus the claim holds.
\end{proof}";
    let normalized = prepare_latex_for_pandoc(latex).unwrap();
    assert!(normalized.contains(r"\textbf{Lemma (Safe upper bound).}"));
    assert!(normalized.contains(r"\textit{Proof.}"));
    assert!(normalized.contains(r"\hypertarget{lem:safe_query_geometry}{}"));
    assert!(normalized.contains(r"\label{eq:safe_bound}"));
    assert!(
        normalized.contains("It follows that\n\n\\[\n"),
        "normalized source:\n{normalized}"
    );
    assert!(normalized.contains("x=1\n\\]\n\n"));
    assert!(!normalized.contains(r"\begin{lemma}"));
    assert!(!normalized.contains(r"\begin{proof}"));
    assert!(!normalized.contains(r"\begin{quote}"));
}

#[test]
fn parses_bibliography_author_year_labels() {
    let bbl = r"\bibitem[Example et~al.(2024{\natexlab{a}})Example]{example}Example.";
    let (citations, keys) = read_bibliography(bbl).unwrap();
    assert_eq!(keys, ["example"]);
    assert_eq!(
        citations.get("example"),
        Some(&Citation {
            author: "Example et al.".into(),
            year: "2024a".into()
        })
    );
}

#[test]
fn normalizes_line_breaks_before_bibliography_href_arguments() {
    let bbl = "\\href\n {https://example.com}{Example}";
    assert_eq!(
        normalize_bibliography_hrefs(bbl).unwrap(),
        r"\href{https://example.com}{Example}"
    );
}

#[test]
fn parses_acm_citeauthoryear_bibliography_labels() {
    let bbl = r"\bibitem[\protect\citeauthoryear{Aho, Garey, and Ullman}{Aho
et~al\mbox{.}}{1972}]%
        {aho1972transitive}Aho.";
    let (citations, keys) = read_bibliography(bbl).unwrap();
    assert_eq!(keys, ["aho1972transitive"]);
    assert_eq!(
        citations.get("aho1972transitive"),
        Some(&Citation {
            author: "Aho, Garey, and Ullman".into(),
            year: "1972".into()
        })
    );
}

#[test]
fn renders_inline_bibliographies_with_span_anchors() {
    let bbl = "\\begin{thebibliography}{99}\n\\bibitem{key}A reference.\n\\end{thebibliography}";
    let rendered = render_bibliography(bbl, &["key".to_string()], Path::new(".")).unwrap();
    assert!(rendered.contains("[]{#ref-key}"));
    assert!(rendered.contains("A reference."));
}

#[test]
fn supports_numeric_bibliographies_without_labels() {
    let bbl = r"\bibitem{first}First reference.
\bibitem{second}Second reference.";
    let (citations, keys) = read_bibliography(bbl).unwrap();
    assert_eq!(keys, ["first", "second"]);
    assert_eq!(
        citations.get("first"),
        Some(&Citation {
            author: "1".into(),
            year: String::new()
        })
    );
    let converted =
        resolve_citations("Prior work [@first; @second], and @first.", &citations).unwrap();
    assert!(converted.contains("[1](#ref-first), [2](#ref-second)"));
    assert!(converted.contains("[1](#ref-first)."));
}

#[test]
fn supports_bibliography_entries_without_years() {
    let bbl = r"\bibitem[{Lichess}()]{lichess_accuracy}Accuracy.";
    let (citations, keys) = read_bibliography(bbl).unwrap();
    assert_eq!(keys, ["lichess_accuracy"]);
    assert_eq!(
        citations.get("lichess_accuracy"),
        Some(&Citation {
            author: "Lichess".into(),
            year: "n.d.".into()
        })
    );
}

#[test]
fn supports_n_d_bibliography_year_labels() {
    let bbl = r"\bibitem[{Amber Development Team}(n.d.)]{gaff2}The Amber force fields.";
    let (citations, keys) = read_bibliography(bbl).unwrap();
    assert_eq!(keys, ["gaff2"]);
    assert_eq!(
        citations.get("gaff2"),
        Some(&Citation {
            author: "Amber Development Team".into(),
            year: "n.d.".into()
        })
    );
}

#[test]
fn does_not_treat_email_addresses_as_unresolved_citations() {
    let citations = HashMap::from([(
        "known".to_string(),
        Citation {
            author: "Known Author".into(),
            year: "2024".into(),
        },
    )]);
    let result = resolve_citations("Contact author@example.edu; [@known].", &citations).unwrap();
    assert!(result.contains("author@example.edu"));
    assert!(result.contains("[Known Author, 2024](#ref-known)"));
}

#[test]
fn reports_unknown_citation_keys() {
    let citations = HashMap::from([(
        "known".to_string(),
        Citation {
            author: "Known Author".into(),
            year: "2024".into(),
        },
    )]);
    let error = resolve_citations("[@missing]", &citations).unwrap_err();
    assert!(error.to_string().contains("missing"));
}

#[test]
fn names_output_folders_in_snake_case() {
    assert_eq!(
        folder_name("Implicit Quantile Networks for Distributional Reinforcement Learning"),
        "implicit_quantile_networks_for_distributional_reinforcement_learning"
    );
}

#[test]
fn names_media_directory_after_the_markdown_file() {
    assert_eq!(
        media_dir_for(Path::new("output/example_paper.md")).unwrap(),
        PathBuf::from("output/example_paper")
    );
}

#[test]
fn rewrites_pdf_media_links_to_png() {
    let markdown = r#"<embed src="paper/figures/plot.pdf" />"#;
    assert_eq!(
        replace_pdf_media_link(markdown, "paper", Path::new("figures/plot.pdf")).unwrap(),
        r#"<embed src="paper/figures/plot.png" />"#
    );
}

#[test]
fn converts_html_figures_to_obsidian_embeds_and_keeps_captions() {
    let markdown = r#"<figure id="fig:plot"><div class="center"><embed src="paper/figures/plot.png" /></div><figcaption>Figure caption.</figcaption></figure>"#;
    let converted = obsidianize_media(markdown, "paper").unwrap();
    assert!(converted.contains("<span id=\"fig:plot\"></span>"));
    assert!(converted.contains("![[paper/figures/plot.png]]"));
    assert!(converted.contains("Figure caption."));
    assert!(!converted.contains("<figure"));
    assert!(!converted.contains("<embed"));
}

#[test]
fn converts_html_image_paragraphs_and_keeps_figure_anchors() {
    let markdown = r#"<div class="minipage"><p><img src="paper/image/figure.png" alt="image" /> <span id="fig:linear_probe" data-label="fig:linear_probe"></span></p></div>"#;
    let converted = obsidianize_media(markdown, "paper").unwrap();
    assert!(converted.contains("<span id=\"fig:linear_probe\"></span>"));
    assert!(converted.contains("![[paper/image/figure.png]]"));
    assert!(!converted.contains("<div"));
    assert!(!converted.contains("<img"));
}

#[test]
fn reads_standard_latex_titles() {
    assert_eq!(
        paper_title("\\title{Manifold-Weighted Neural Networks}").unwrap(),
        "Manifold-Weighted Neural Networks"
    );
}

#[test]
fn reads_titles_with_optional_options_and_footnote_markers() {
    assert_eq!(
        paper_title(r"\title [mode = title]{A Static Analysis Framework}").unwrap(),
        "A Static Analysis Framework"
    );
    assert_eq!(
        paper_title(r"\title{NP-hardness of $L(2,1)$\tnoteref{t1}}").unwrap(),
        "NP-hardness of L(2,1)"
    );
    assert_eq!(
        paper_title(
            r"\newcommand{\sysName}{{\sf PredLock}\xspace}\title{\sysName: Static Analysis}"
        )
        .unwrap(),
        "PredLock: Static Analysis"
    );
}

#[test]
fn prefers_paper_tex_over_supplementary_tex() {
    let directory = TemporaryDirectory::create().unwrap();
    let paper = directory.path().join("Paper.tex");
    fs::write(&paper, "\\title{Paper}\n\\begin{document}").unwrap();
    fs::write(
        directory.path().join("SI.tex"),
        "\\title{Supplement}\n\\begin{document}",
    )
    .unwrap();
    assert_eq!(find_main_tex(directory.path()).unwrap(), paper);
}

#[test]
fn prefers_pdf_title_metadata_and_handles_nested_title_braces() {
    let latex = r"\title{\raisebox{-0.1ex}{\includegraphics{logo.pdf}}\enspace StaDy}\hypersetup{pdftitle={StaDy: Factorizing the World}}";
    assert_eq!(paper_title(latex).unwrap(), "StaDy: Factorizing the World");
    assert_eq!(
        paper_title(r"\title{A {nested} title}").unwrap(),
        "A nested title"
    );
}

#[test]
fn removes_maketitle_before_pandoc_parsing() {
    assert_eq!(
        strip_maketitle("Before \\maketitle after").unwrap(),
        "Before  after"
    );
}

#[test]
fn removes_recursive_hyff_style_before_pandoc_parsing() {
    let latex = "\\usepackage{hyff_report}\n\\maketitle\nPaper body";
    assert_eq!(prepare_latex_for_pandoc(latex).unwrap(), "\nPaper body");
}

#[test]
fn expands_hyff_figure_commands_before_pandoc() {
    let latex = r"\figfile{architecture.pdf}{width=\linewidth}";
    assert_eq!(
        prepare_latex_for_pandoc(latex).unwrap(),
        r"\includegraphics[width=\linewidth]{figures/architecture.pdf}"
    );
}

#[test]
fn normalizes_cancelasx_macros_to_mathjax_cancel_commands() {
    let latex = r#"\newcommand{\cancelasX}[1]{\mathpalette\cancelasX@{#1}}
\newcommand{\cancelasX@}[2]{\ooalign{\hfil$\m@th#1\cancel{\phantom{x}}$\hfil\cr$\m@th#1#2$\cr}}
$v_\theta(x_\tau, \tau; z, \cancelasX{x_s})$"#;
    let normalized = prepare_latex_for_pandoc(latex).unwrap();
    assert!(normalized.contains(r"\cancel{x_s}"));
    assert!(!normalized.contains(r"\cancelasX"));
    assert!(!normalized.contains(r"\mathpalette"));
    assert!(!normalized.contains(r"\ooalign"));
}

#[test]
fn unwraps_subfloat_commands_so_pandoc_extracts_each_image() {
    let latex = r"\begin{figure}
\subfloat[First panel\label{fig:first}]{\includegraphics[width=0.48\linewidth]{plots/first.pdf}}\hfill
\subfloat[Second panel\label{fig:second}]{\includegraphics[width=0.48\linewidth]{plots/second.pdf}}
\end{figure}";
    let normalized = prepare_latex_for_pandoc(latex).unwrap();
    assert!(normalized.contains(r"\includegraphics[width=0.48\linewidth]{plots/first.pdf}"));
    assert!(normalized.contains(r"\includegraphics[width=0.48\linewidth]{plots/second.pdf}"));
    assert!(!normalized.contains(r"\subfloat"));
}

#[test]
fn unwraps_nested_figure_environments_for_pandoc() {
    let latex = r"\begin{figure}
\begin{minipage}{0.5\textwidth}
\begin{figure}[H]Panel content\end{figure}
\end{minipage}
\end{figure}";
    let normalized = prepare_latex_for_pandoc(latex).unwrap();
    assert_eq!(normalized.matches(r"\begin{figure}").count(), 1);
    assert_eq!(normalized.matches(r"\end{figure}").count(), 1);
    assert!(normalized.contains("Panel content"));
}

#[test]
fn omits_only_nested_tikz_pictures_and_keeps_captions() {
    let latex = r"\begin{figure}
\begin{tikzpicture}
\node {outer \begin{tikzpicture}inner\end{tikzpicture};}
\end{tikzpicture}
\caption{Diagram caption}
\end{figure}";
    let normalized = prepare_latex_for_pandoc(latex).unwrap();
    assert!(normalized.contains("[Nested TikZ diagram omitted during conversion]"));
    assert!(normalized.contains(r"\caption{Diagram caption}"));
    assert!(!normalized.contains(r"\begin{tikzpicture}"));

    let simple = prepare_latex_for_pandoc(r"\begin{tikzpicture}simple\end{tikzpicture}").unwrap();
    assert!(simple.contains(r"\begin{tikzpicture}"));
}

#[test]
fn removes_auxiliary_absfile_commands_before_pandoc() {
    let latex = r"\newwrite\absfile
\immediate\openout\absfile=\jobname.abs
\immediate\write\absfile{\noexpand\input{abstract}}
\immediate\closeout\absfile
Paper body";
    let normalized = prepare_latex_for_pandoc(latex).unwrap();
    assert!(normalized.contains("Paper body"));
    assert!(!normalized.contains("absfile"));
    assert!(!normalized.contains(r"\jobname"));
}

#[test]
fn removes_optional_type_from_latex_labels() {
    let normalized = prepare_latex_for_pandoc(r"\label[lemma]{lem:P4}").unwrap();
    assert_eq!(normalized, r"\label{lem:P4}");
}

#[test]
fn preserves_tikz_loop_variables_named_label() {
    let normalized = prepare_latex_for_pandoc(r"\foreach \label in {1,2} {$V_{\label}$}").unwrap();
    assert!(normalized.contains(r"\foreach \label in {1,2}"));
}

#[test]
fn unwraps_revision_markup_and_removes_reviewer_comments() {
    let latex = r"\newcommand{\rev}[1]{#1}
\newcommand{\saminICDE}[1]{\textcolor{blue}{#1}}
\newcommand{\xiao}[1]{[xiao: #1]}
\rev{Text \rev{kept}} \saminICDE{\saminICDE{also kept}} \xiao{remove this}";
    let normalized = prepare_latex_for_pandoc(latex).unwrap();
    assert!(normalized.contains("Text kept"));
    assert!(normalized.contains("also kept"));
    assert!(!normalized.contains("remove this"));
}

#[test]
fn removes_blank_paragraphs_from_captions() {
    let normalized = prepare_latex_for_pandoc("\\caption{Caption text.\n\n}").unwrap();
    assert_eq!(normalized, "\\caption{Caption text.\n}");
}

#[test]
fn replaces_pdf_tex_inputs_with_their_companion_pdf() {
    let directory = TemporaryDirectory::create().unwrap();
    let main = directory.path().join("main.tex");
    fs::write(
        &main,
        "\\def\\svgwidth{0.8\\linewidth}\\input{diagram.pdf_tex}",
    )
    .unwrap();
    fs::write(directory.path().join("diagram.pdf_tex"), "overlay").unwrap();
    fs::write(directory.path().join("diagram.pdf"), "pdf").unwrap();
    let expanded = expand_tex_file(&main, directory.path(), &mut HashSet::new()).unwrap();
    assert!(expanded.contains(r"\includegraphics[width=0.8\linewidth]{diagram.pdf}"));
    assert!(!expanded.contains("overlay"));
}

#[test]
fn removes_unmatched_opening_braces_before_prose() {
    let latex =
        "First paragraph.\n\n{Among the results, this sentence continues.\n\nNext paragraph.";
    let normalized = prepare_latex_for_pandoc(latex).unwrap();
    assert!(!normalized.contains("{Among"));
    assert!(normalized.contains("Among the results, this sentence continues."));
}

#[test]
fn converts_inline_html_and_mathml_to_markdown() {
    let html = r##"<strong>Qualitative probing of target leakage.</strong> Probe decoder <math display="inline" xmlns="http://www.w3.org/1998/Math/MathML"><semantics><mi mathvariant="script">𝒫</mi><annotation encoding="application/x-tex">\mathcal{P}</annotation></semantics></math> links to <a href="#tab:probe">Table</a>; <u>best</u> value."##;
    let markdown = markdownize_html(html).unwrap();
    assert_eq!(
        markdown,
        r#"**Qualitative probing of target leakage.** Probe decoder $\mathcal{P}$ links to [Table](#tab:probe); ==best== value."#
    );
}

#[test]
fn preserves_inequalities_inside_math_while_converting_inline_html() {
    let markdown = r#"$$d_{\mathrm{peel}}(k)=\inf_{0<u<1}\frac{-\log(1-u)}{u^{(k-1)^2}}$$ and <em>italic</em>."#;
    let converted = markdownize_html(markdown).unwrap();
    assert_eq!(
        converted,
        r#"$$d_{\mathrm{peel}}(k)=\inf_{0<u<1}\frac{-\log(1-u)}{u^{(k-1)^2}}$$ and *italic*."#
    );
}

#[test]
fn flattens_line_breaks_inside_inline_math_in_list_items() {
    let markdown = r#"1. **Lexicographic Order:** $\boldsymbol{p}\preceq_{\mathrm{lex}}\boldsymbol{q}
  \iff (p^1<q^1)\;\lor\;
  (p^1=q^1\,\land\,p^2\le q^2)$
2. **Colexicographic Order:** next item"#;
    let converted = markdownize_html(markdown).unwrap();
    assert!(converted.contains(
        r"1. **Lexicographic Order:** $\boldsymbol{p}\preceq_{\mathrm{lex}}\boldsymbol{q} \iff (p^1<q^1)\;\lor\; (p^1=q^1\,\land\,p^2\le q^2)$"
    ));
    assert!(converted.contains("\n2. **Colexicographic Order:** next item"));
}

#[test]
fn escapes_math_vertical_bars_inside_markdown_tables() {
    let markdown = markdownize_html(
        r#"| **Notation** | **Definition** |
|:--:|:---|
| $Q = \{q_i\}_{i=1}^{|Q|}$ | The cardinality $|Q|$. |
| $x \| y$ | A norm. |

Outside tables, $|Q|$ stays unchanged."#,
    )
    .unwrap();
    assert!(
        markdown.contains(r"^{\vert{}Q\vert{}}$"),
        "unexpected table normalization:\n{markdown}"
    );
    assert!(markdown.contains(r"The cardinality $\vert{}Q\vert{}$."));
    assert!(markdown.contains(r"$x \Vert{} y$"));
    assert!(markdown.contains("Outside tables, $|Q|$ stays unchanged."));
}

#[test]
fn converts_nested_html_figures_to_markdown_and_preserves_anchors() {
    let html = r#"<figure id="fig:outer"><figure id="fig:inner"><figcaption>Inner caption.</figcaption></figure><div>Plot</div><figcaption>Outer caption.</figcaption></figure>"#;
    let markdown = markdownize_html(html).unwrap();
    assert!(markdown.contains("[]{#fig:outer}"));
    assert!(markdown.contains("[]{#fig:inner}"));
    assert!(markdown.contains("Plot"));
    assert!(markdown.contains("Inner caption."));
    assert!(markdown.contains("Outer caption."));
    assert!(!markdown.contains("<figure"));
    assert!(!markdown.contains("<figcaption"));
    assert!(!markdown.contains("<div"));
}

#[test]
fn converts_pandoc_source_code_html_to_fenced_markdown() {
    let html = r#"<div class="sourceCode" data-language="SPARQL"><pre class="sourceCode"><span class="kw">SELECT</span> &lt;value&gt;
[]{#cb1-2}[](#cb1-2)<span class="kw">WHERE</span></pre></div>"#;
    let markdown = markdownize_html(html).unwrap();
    assert!(markdown.contains("```sparql\nSELECT <value>\nWHERE\n```"));
    assert!(!markdown.contains("<span"));
    assert!(!markdown.contains("sourceCode"));
}

#[test]
fn converts_rowspanned_html_tables_to_pipe_tables() {
    let html = r#"<table><tbody><tr><td rowspan="2" style="text-align: left;">Setting</td><td><strong>First</strong></td></tr><tr><td>Second</td></tr></tbody></table>"#;
    let markdown = markdownize_html(html).unwrap();
    assert_eq!(
        markdown,
        "| Setting | **First** |\n| :--- | --- |\n| Setting | Second |"
    );
}

#[test]
fn normalizes_latex_table_macros_for_pandoc() {
    let latex = r"\begin{tabular}{lcc}
\grouprow{Model family}{Force}{Energy}
\multicolumn{2}{c}{Accuracy} \\
\makecell[r]{Active\\ per atom} & \rowcolor{gray}0.5 \\
\cmidrule(lr){1-2}
\end{tabular}";
    let normalized = normalize_tabular_environments(latex).unwrap();
    assert!(
        normalized
            .contains(r"\textit{Model family} & & & & & & \textit{Force} & \textit{Energy}\\[1pt]")
    );
    assert!(normalized.contains(r"Accuracy & \\"));
    assert!(normalized.contains("Active"));
    assert!(normalized.contains("per atom"));
    assert!(normalized.contains("0.5"));
    assert!(!normalized.contains(r"\grouprow"));
    assert!(!normalized.contains(r"\multicolumn"));
    assert!(!normalized.contains(r"\makecell"));
    assert!(!normalized.contains(r"\rowcolor"));
    assert!(!normalized.contains(r"\cmidrule"));
}

#[test]
fn separates_display_math_from_prose_without_reformatting_tables() {
    let latex =
        "Before.\n\\[\nx=1\n\\]\nAfter.\n\\begin{tabular}{c}\n\\[\nx=2\n\\]\n\\end{tabular}";
    let normalized = prepare_latex_for_pandoc(latex).unwrap();
    assert!(normalized.contains("Before.\n\n\\[\nx=1\n\\]\n\nAfter."));
    assert!(normalized.contains("\\begin{tabular}{c}\n\\[\nx=2\n\\]\n\\end{tabular}"));
}

#[test]
fn normalizes_vline_to_a_mathjax_compatible_vertical_bar() {
    let normalized = prepare_latex_for_pandoc(
        r"\begin{equation}T = \begin{pmatrix} K & \vline & [d_{p+1}] \end{pmatrix}\end{equation}",
    )
    .unwrap();
    assert!(normalized.contains(r"K & \vert & [d_{p+1}]"));
    assert!(!normalized.contains(r"\vline"));
}

#[test]
fn normalizes_stacked_results_and_grouped_table_headers() {
    let latex = r"\begin{tabular*}{\columnwidth}{@{\extracolsep{\fill}}lcccccc@{}}
\toprule
\multirow{2}{*}{\textbf{Method}} & \multicolumn{3}{c}{\textbf{Science}} & \multicolumn{3}{c}{\textbf{Writing}} \\
\cmidrule(lr){2-4}
& $K=10$ & $K=50$ & $K=100$ & $K=10$ & $K=50$ & $K=100$ \\
\midrule
PLAID & \recqps{\underline{0.895}}{110} & \recqps{0.883}{84} \\
\addlinespace[1pt]
\bottomrule
\end{tabular*}";
    let normalized = normalize_tabular_environments(latex).unwrap();
    assert!(normalized.contains(
        r"\textbf{Method} & \textbf{Science} ($K=10$) & \textbf{Science} ($K=50$) & \textbf{Science} ($K=100$) & \textbf{Writing} ($K=10$)"
    ));
    assert!(normalized.contains(r"\underline{0.895} / 110"));
    assert!(normalized.contains(r"0.883 / 84"));
    assert!(!normalized.contains(r"\textbf{Science} & &"));
    assert!(!normalized.contains(r"\multirow"));
    assert!(!normalized.contains(r"\recqps"));
    assert!(!normalized.contains(r"\addlinespace"));
    assert!(!normalized.contains(r"\toprule"));
    assert!(!normalized.contains(r"\bottomrule"));
}

#[test]
fn flattens_shortstack_header_cells_in_tables() {
    let latex = r"\begin{tabular}{lccc}
\textbf{Method} & \shortstack{\textbf{Mean proposed}\\\textbf{objective}} & \shortstack{\textbf{Mean centroid}\\\textbf{norm}} & \shortstack{\textbf{Docs entering}\\\textbf{$b$-bit stage}} \\
\end{tabular}";
    let normalized = normalize_tabular_environments(latex).unwrap();
    assert!(normalized.contains(
        r"\textbf{Method} & \textbf{Mean proposed} \textbf{objective} & \textbf{Mean centroid} \textbf{norm} & \textbf{Docs entering} \textbf{$b$-bit stage}"
    ));
    assert!(!normalized.contains(r"\shortstack"));
}

#[test]
fn repairs_parenthesized_bibtex_string_declarations() {
    let (normalized, changed) =
        normalize_bibtex("@String(PAMI = {IEEE TPAMI})\n@article{key}").unwrap();
    assert!(changed);
    assert!(normalized.starts_with("@String{PAMI = {IEEE TPAMI}}"));
}

#[test]
fn removes_markdown_link_syntax_from_bibtex_fields() {
    let bibtex = r#"@misc{example,
  howpublished = {Preprint at [https://arxiv.org/abs/1234.56789](https://arxiv.org/abs/1234.56789)},
  url = {https://arxiv.org/abs/1234.56789}
}"#;
    let (normalized, changed) = normalize_bibtex(bibtex).unwrap();
    assert!(changed);
    assert!(normalized.contains("Preprint at https://arxiv.org/abs/1234.56789"));
    assert!(!normalized.contains("[https://"));
    assert!(normalized.contains("url = {https://arxiv.org/abs/1234.56789}"));
}

#[test]
fn removes_escaped_underscores_from_bibtex_keys_only() {
    let (normalized, changed) = normalize_bibtex("@article{doi\\_key,\n title={A\\_B}\n}").unwrap();
    assert!(changed);
    assert!(normalized.contains("@article{doi_key,"));
    assert!(normalized.contains(r"title={A\_B}"));
}

#[test]
fn converts_csl_divs_to_obsidian_markdown_and_preserves_citation_links() {
    let markdown = r#"Before.

:::::::::::::::::::::::: {#refs .references .csl-bib-body .hanging-indent}

::: {#ref-first .csl-entry}

Doe, Jane. 2024. [https://example.com](https://example.com){.uri}.

:::

::: {#ref-second .csl-entry}

[L[ö]{.nocase}pez]{.nocase}, Alex. 2023.

:::

::::::::::::::::::::::::

Citation: [Doe, 2024](#ref-first)."#;
    let converted = markdownize_csl_bibliography(markdown).unwrap();
    assert!(converted.contains("## References"));
    assert!(
        converted
            .contains("1. Doe, Jane. 2024. [https://example.com](https://example.com). ^ref-first")
    );
    assert!(converted.contains("2. Löpez, Alex. 2023. ^ref-second"));
    assert!(converted.contains("[Doe, 2024](#^ref-first)"));
    assert!(!converted.contains(":::"));
    assert!(!converted.contains(".csl-entry"));
    assert!(!converted.contains("{.uri}"));
    assert!(!converted.contains("{.nocase}"));
}

#[test]
fn removes_equation_reference_attributes() {
    let cleaned = clean_cross_references(
        "Equation [3](#eq:test){reference-type=\"eqref\" reference=\"eq:test\"}.",
        &HashMap::new(),
        &HashMap::new(),
    )
    .unwrap();
    assert_eq!(cleaned, "Equation [3](#eq:test).");
}
