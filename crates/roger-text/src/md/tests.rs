//! Ported from the Svelte app's `tests/markdown*.test.ts`.

use super::cases::{self, Case};
use super::html::{blocks, escape};
use super::*;

fn render(md: &str) -> String {
    blocks(&parse(md, &MdOptions::default()))
}

/// Drops link chrome so expectations show structure only.
fn html(md: &str) -> String {
    let out = render(md).replace(r#"<svg class="md-file-link-ico"></svg>"#, "");
    let out = replace_all(
        &regex(r#"<span class="md-file-link-label">([\s\S]*?)</span></a>"#),
        &out,
        |c| format!("{}</a>", &c[1]),
    );
    replace_all(&regex(r#"<a href="([^"]*)"[^>]*>"#), &out, |c| format!("<a {}>", &c[1]))
}

fn check(cases: &[Case], wrap: bool) {
    let failures: Vec<String> = cases
        .iter()
        .filter_map(|(name, md, expected)| {
            let expected = if wrap { format!("<p>{expected}</p>") } else { expected.to_string() };
            let got = html(md);
            (got != expected).then(|| format!("{name}\n  want {expected}\n  got  {got}"))
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn inline_cases_match_the_svelte_renderer() {
    for table in [
        cases::EMPHASIS_NESTING,
        cases::BOLD_SPANS_CODE_AND_PUNCTUATION,
        cases::UNDERSCORES_AND_IDENTIFIERS,
        cases::LITERAL_AND_UNMATCHED_MARKERS,
        cases::INLINE_CODE,
        cases::LINKS,
    ] {
        check(table, true);
    }
}

#[test]
fn block_cases_match_the_svelte_renderer() {
    for table in [
        cases::REPORTED_REPLY_CARD_BUG,
        cases::LISTS,
        cases::CODE_BLOCKS,
        cases::QUOTES_HEADINGS_RULES_AND_TABLES,
    ] {
        check(table, false);
    }
}

#[test]
fn unclosed_backtick_does_not_swallow_the_next_block() {
    assert_eq!(html("- a ` b\n- c ` d"), "<ul><li>a ` b</li><li>c ` d</li></ul>");
    assert_eq!(
        html("- a `b \\` c\n- d ` e"),
        "<ul><li>a <code>b \\</code> c</li><li>d ` e</li></ul>"
    );
    assert_eq!(html("- a `b\n- c \\` d"), "<ul><li>a `b</li><li>c ` d</li></ul>");
    assert_eq!(html("# a ` b\nc ` d"), r#"<h1 id="a-b">a ` b</h1><p>c ` d</p>"#);
}

#[test]
fn escaped_backticks_stay_inside_a_table_row() {
    assert_eq!(
        html("| Col |\n|---|\n| `'Authorization': \\`Bearer ${tok}\\`` and `ok` |"),
        "<table><thead><tr><th scope=\"col\">Col</th></tr></thead><tbody><tr><td><code>'Authorization': `Bearer ${tok}`</code> and <code>ok</code></td></tr></tbody></table>"
    );
}

#[test]
fn image_alt_text_is_plain_and_linked_images_nest() {
    let blocks = parse(
        "[![a `b` \"c\"](https://x.com/i.png)](https://x.com)",
        &MdOptions::default(),
    );
    assert_eq!(
        blocks,
        vec![Block::Paragraph(vec![Inline::Link {
            target: LinkTarget::Url("https://x.com".into()),
            content: vec![Inline::Image {
                src: "https://x.com/i.png".into(),
                alt: "a b \"c\"".into(),
            }],
        }])]
    );
}

#[test]
fn absurdly_deep_nesting_still_shows_its_content() {
    assert!(html(&format!("{}deep", "- ".repeat(5000))).contains("deep"));
    assert!(html(&format!("{}deep", "> ".repeat(5000))).contains("deep"));
}

#[test]
fn long_single_token_input_stays_fast_and_intact() {
    let started = std::time::Instant::now();
    for unit in ["a", "*a", "`a", "[a](", "https://x.com/(", "a/b.m", "_[thinking ", "AB-1"] {
        let input = unit.repeat(20_000);
        let words = strip_for_plain_text(&input);
        assert!(!words.is_empty());
        assert!(!parse(&input, &MdOptions::default()).is_empty() || unit.starts_with("_["));
    }
    assert!(started.elapsed().as_secs() < 20, "took {:?}", started.elapsed());
}

fn link_targets(nodes: &[Inline], out: &mut Vec<LinkTarget>, images: &mut Vec<String>) {
    for node in nodes {
        match node {
            Inline::Link { target, content } => {
                out.push(target.clone());
                link_targets(content, out, images);
            }
            Inline::Strong(c) | Inline::Emphasis(c) | Inline::Strike(c) => {
                link_targets(c, out, images);
            }
            Inline::Image { src, .. } => images.push(src.clone()),
            _ => {}
        }
    }
}

fn links_and_images(md: &str) -> (Vec<LinkTarget>, Vec<String>) {
    let (mut links, mut images) = (Vec::new(), Vec::new());
    for block in parse(md, &MdOptions::default()) {
        match block {
            Block::Paragraph(c) => link_targets(&c, &mut links, &mut images),
            Block::Table { head, rows, .. } => {
                for cell in head.iter().chain(rows.iter().flatten()) {
                    link_targets(cell, &mut links, &mut images);
                }
            }
            _ => {}
        }
    }
    (links, images)
}

#[test]
fn unsafe_schemes_never_become_links_or_images() {
    for payload in [
        "<script>alert(1)</script>",
        "<img src=x onerror=alert(1)>",
        "**<svg onload=alert(1)>**",
        "[a](javascript:alert(1))",
        "[a](javascript\\:alert(1))",
        "[a](javascript&colon;alert(1))",
        "[a](javascript&#58;alert(1))",
        "[a](&#106;avascript:alert(1))",
        "[a](<javascript:alert(1)>)",
        "<javascript:alert(1)>",
        "[a](data:text/html;base64,PHNjcmlwdD4=)",
        "[a](vbscript:x)",
        "![a](javascript:alert(1))",
        "![a\" onerror=\"alert(1)](https://x.com/i.png)",
        "[a](https://x.com/\"onmouseover=\"alert(1))",
        "[a](https://x.com/&quot;onmouseover=&quot;alert(1))",
        "https://x.com/\"onmouseover=\"alert(1)",
        "| <script>x</script> |\n|---|\n| <img src=x onerror=y> |",
        "```\"><img src=x onerror=alert(1)>\na\n```",
        "&#60;script&#62;alert(1)&#60;/script&#62;",
        "\u{FDD0}L0\u{FDD1} [a](https://x.com)",
        "&#xFDD0;L0&#xFDD1; [a](https://x.com)",
        "[x](javascript:alert(1)//a.md)",
        "[x](JaVaScRiPt:alert(1)//a.md)",
        "[x](data:text/html,<script>alert(1)</script>.md)",
        "[x](\u{1}javascript:alert(1)//a.md)",
        "[x](\tjavascript:alert(1)//a.md)",
        "[x](java\nscript:alert(1)//a.md)",
        "[x](\u{7f}javascript:alert(1)//a.md)",
    ] {
        let (links, images) = links_and_images(payload);
        assert!(links.len() <= 1, "{payload}: {links:?}");
        for link in links {
            let LinkTarget::Url(url) = &link else {
                panic!("{payload}: {link:?}");
            };
            assert!(url.starts_with("https://x.com"), "{payload}: {url}");
        }
        assert!(images.iter().all(|src| src.starts_with("https://")), "{payload}: {images:?}");
    }
    assert_eq!(links_and_images("[x](docs/<img src=x onerror=1>.md)").1, Vec::<String>::new());
}

#[test]
fn heading_ids_match_between_outline_and_document() {
    let md = "# **a** *b* `c_d`\n\n- x\n  # nested\n\n> # quoted\n\n## [e](https://x.com) __init__ \\*\n\n## C#";
    let ids: Vec<String> = parse(md, &MdOptions::default())
        .into_iter()
        .filter_map(|b| match b {
            Block::Heading { id, .. } => id,
            _ => None,
        })
        .collect();
    let outline = extract_headings(md);
    assert_eq!(outline.iter().map(|h| h.id.clone()).collect::<Vec<_>>(), ids);
    let texts: Vec<_> = outline.iter().map(|h| h.text.as_str()).collect();
    assert_eq!(texts, ["a b c_d", "e __init__ *", "C#"]);
}

#[test]
fn thread_messages_format_mentions_beside_nested_emphasis() {
    let bots = ["Release Bot".to_string()];
    let opts = MdOptions {
        mentions: true,
        bot_names: &bots,
        ..MdOptions::default()
    };
    assert_eq!(
        blocks(&parse("@all **a *b***", &opts)),
        r#"<p><span class="mention-pill mention-all">@all</span> <strong>a <em>b</em></strong></p>"#
    );
    let out = blocks(&parse("@release bot wrote docs/spec.md, a@b.c", &opts));
    assert!(out.contains(r#"<span class="mention-pill">@release bot</span>"#));
    assert!(out.contains(r#"data-file-path="docs/spec.md""#));
    assert_eq!(out.matches("mention-pill").count(), 1);
}

#[test]
fn plain_text_strips_syntax_but_keeps_identifiers_and_code() {
    for (raw, plain) in [
        (
            "Switch `'Authorization': \\`Bearer ${tok}\\`` with `ok`",
            "Switch 'Authorization': `Bearer ${tok}` with ok",
        ),
        (
            "**a *b*** `c_d` foo_bar_baz __init__.py [e **f**](https://x.com)",
            "a b c_d foo_bar_baz __init__.py e f",
        ),
        ("**a**\n```py\n**kw = `x`\n```", "a\n```py\n**kw = `x`\n```"),
    ] {
        assert_eq!(strip_for_plain_text(raw), plain);
    }
}

#[test]
fn ordered_lists_keep_numbering_across_blank_lines_and_code() {
    let loose = render(
        "1. **Single-user vs. Multiplayer**\n   - First bullet\n   - Second bullet\n\n2. **Cloud-only execution vs. Mac-local work**\n   - Another bullet\n\n3. **\"AI Slack spam\" fatigue**\n   - Final bullet\n\n4. **Screen real estate**",
    );
    assert_eq!(loose.matches("<ol").count(), 1);
    assert!(loose.contains("<li><strong>Single-user vs. Multiplayer</strong><ul>"));
    assert!(loose.contains("</li><li><strong>&quot;AI Slack spam&quot; fatigue</strong><ul>"));
    assert!(loose.ends_with("</li><li><strong>Screen real estate</strong></li></ol>"));
    assert_eq!(
        render("1. First option\n\n1. Second option\n\n1. Third option"),
        "<ol><li>First option</li><li>Second option</li><li>Third option</li></ol>"
    );
    assert_eq!(
        render("1. First step\n\n```bash\necho hi\n```\n\n2. Second step\n3. Third step"),
        r#"<ol><li>First step</li></ol><pre>echo hi</pre><ol start="2"><li>Second step</li><li>Third step</li></ol>"#
    );
    assert_eq!(render("0. Zero\n1. One"), r#"<ol start="0"><li>Zero</li><li>One</li></ol>"#);
    assert_eq!(
        render("- Parent\n  3. Sub three\n  4. Sub four"),
        r#"<ul><li>Parent<ol start="3"><li>Sub three</li><li>Sub four</li></ol></li></ul>"#
    );
    assert_eq!(
        render("- Bullet A\n\n2. Ordered two\n3. Ordered three"),
        r#"<ul><li>Bullet A</li></ul><ol start="2"><li>Ordered two</li><li>Ordered three</li></ol>"#
    );
}

#[test]
fn gfm_tables_accept_short_separators_and_alignment() {
    assert_eq!(
        render("| Name | Role |\n| - | - |\n| Alice | Engineer |\n| Bob | Designer |"),
        r#"<table><thead><tr><th scope="col">Name</th><th scope="col">Role</th></tr></thead><tbody><tr><td>Alice</td><td>Engineer</td></tr><tr><td>Bob</td><td>Designer</td></tr></tbody></table>"#
    );
    assert_eq!(
        render("| A | B | C | D |\n| -- | -- | -- | -- |\n| 1 | 2 | 3 | 4 |").matches("<td>").count(),
        4
    );
    assert_eq!(
        render("| Left | Right | Center |\n| :- | -: | :-: |\n| a | b | c |"),
        r#"<table><thead><tr><th scope="col">Left</th><th scope="col" style="text-align:right">Right</th><th scope="col" style="text-align:center">Center</th></tr></thead><tbody><tr><td>a</td><td style="text-align:right">b</td><td style="text-align:center">c</td></tr></tbody></table>"#
    );
    assert_eq!(
        render("Name | Score\n:- | -:\nAlice | 10"),
        r#"<table><thead><tr><th scope="col">Name</th><th scope="col" style="text-align:right">Score</th></tr></thead><tbody><tr><td>Alice</td><td style="text-align:right">10</td></tr></tbody></table>"#
    );
    assert!(!render("| A | B |\n| : | : |\n| 1 | 2 |").contains("<table>"));
}

#[test]
fn cache_holds_finished_text_and_skips_the_streaming_tail() {
    let mut cache = ParseCache::default();
    let opts = MdOptions::default();
    let first = cache.get_or_parse("**Hello cached**", &opts);
    assert!(Arc::ptr_eq(&first, &cache.get_or_parse("**Hello cached**", &opts)));
    let chips = MdOptions {
        domain_chips: true,
        ..opts
    };
    cache.get_or_parse("**Hello cached**", &chips);
    assert_eq!(cache.entries.len(), 2);
    for i in 0..CACHE_MAX + 20 {
        cache.get_or_parse(&format!("message {i}"), &opts);
    }
    assert_eq!(cache.entries.len(), CACHE_MAX);
    assert_eq!(cache.order.len(), CACHE_MAX);

    let full = "Streaming cache block.\n\n- streaming tail item";
    let a = parse_streaming(full, &opts);
    let b = parse_streaming(&format!("{full} grows"), &opts);
    assert!(Arc::ptr_eq(&a[0], &b[0]));
    assert!(CACHE.lock().entries.keys().all(|k| !k.contains("streaming tail item")));
}

fn split(input: &str) -> (Vec<String>, String) {
    let s = split_streaming_blocks(input);
    (s.completed, s.tail)
}

#[test]
fn streaming_split_seals_only_finished_blocks() {
    for (input, completed, tail) in [
        ("", vec![], ""),
        ("Hello world", vec![], "Hello world"),
        ("Hello world\n", vec![], "Hello world\n"),
        ("Hello world\n\n", vec!["Hello world"], ""),
        ("Para 1\n\nPara 2\n\nPara 3", vec!["Para 1", "Para 2"], "Para 3"),
        (
            "Intro paragraph\n\n```ts\nconst a = 1;\n\nconst b = 2;",
            vec!["Intro paragraph"],
            "```ts\nconst a = 1;\n\nconst b = 2;",
        ),
        (
            "Intro\n\n```ts\nconst x = 1;\n```\nAfter",
            vec!["Intro", "```ts\nconst x = 1;\n```"],
            "After",
        ),
        (
            "Intro\n```ts\nconst x = 1;\n```\n",
            vec!["Intro", "```ts\nconst x = 1;\n```"],
            "",
        ),
        (
            "Here is code:\n```js\nconsole.log(1);",
            vec!["Here is code:"],
            "```js\nconsole.log(1);",
        ),
        (
            "# Steps\n\n1. First\n\n2. Second\n\n",
            vec!["# Steps"],
            "1. First\n\n2. Second\n\n",
        ),
        (
            "# Steps\n\n1. First\n\n2. Second\n\nDone!",
            vec!["# Steps", "1. First\n\n2. Second"],
            "Done!",
        ),
        (
            "1. a\n\n   ```sh\n   ls\n   ```\n\n   b\n\n2. c\n\nd",
            vec!["1. a\n\n   ```sh\n   ls\n   ```\n\n   b\n\n2. c"],
            "d",
        ),
    ] {
        let completed: Vec<String> = completed.into_iter().map(String::from).collect();
        assert_eq!(split(input), (completed, tail.to_string()), "{input:?}");
    }
}

#[test]
fn completed_streaming_blocks_never_change() {
    let full = "First block.\n\n```ts\nconst a = 1;\n```\n\nFinal words here.";
    let mut previous: Vec<String> = Vec::new();
    for end in 1..=full.len() {
        let (completed, _) = split(&full[..end]);
        assert_eq!(completed[..previous.len()], previous[..]);
        previous = completed;
    }
    assert_eq!(previous, ["First block.", "```ts\nconst a = 1;\n```"]);
}

#[test]
fn action_links_carry_their_action_and_argument() {
    for (md, name, arg) in [
        (
            "[Reconnect](<roger-action:mcp-reconnect:linear>)",
            "mcp-reconnect",
            "linear",
        ),
        (
            "[Sign in](<roger-action:open-url:https://mcp.linear.app/authorize?client_id=a&state=b>)",
            "open-url",
            "https://mcp.linear.app/authorize?client_id=a&state=b",
        ),
        (
            "[Reconnect](<clankers-action:mcp-reconnect:linear>)",
            "mcp-reconnect",
            "linear",
        ),
    ] {
        let expected = LinkTarget::Action {
            name: name.into(),
            arg: arg.into(),
        };
        assert_eq!(links_and_images(md).0, vec![expected]);
    }
}

/// Path, first line, last line and label of every file link in `md`.
type FileLinkInfo = (String, Option<u32>, Option<u32>, String);

fn file_links(md: &str) -> Vec<FileLinkInfo> {
    fn walk(nodes: &[Inline], out: &mut Vec<FileLinkInfo>) {
        for node in nodes {
            match node {
                Inline::Link {
                    target: LinkTarget::File(f),
                    content,
                } => out.push((f.path.clone(), f.line_start, f.line_end, html::inlines(content))),
                Inline::Strong(c) | Inline::Emphasis(c) | Inline::Link { content: c, .. } => {
                    walk(c, out);
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for block in parse(md, &MdOptions::default()) {
        match block {
            Block::Paragraph(c) => walk(&c, &mut out),
            Block::List { items, .. } => {
                for item in items {
                    for b in item.body {
                        if let Block::Paragraph(c) = b {
                            walk(&c, &mut out);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

#[test]
fn file_links_parse_paths_lines_and_labels() {
    const SPACED: &str = "/Users/dev/Library/Application Support/Clankers/worktrees/web/app/(settings)/profile/page.tsx";
    let spaced = |suffix: &str| format!("Direct: [page.tsx]({SPACED}{suffix})");
    type Expected = (&'static str, Option<u32>, Option<u32>, &'static str);
    let cases: Vec<(String, Vec<Expected>)> = vec![
        (
            "Check [routes.rs](file:///repo/src/routes.rs#L753-L774) for it.".into(),
            vec![("/repo/src/routes.rs", Some(753), Some(774), "routes.rs")],
        ),
        (
            "See [app.svelte.ts](file:///repo/app.svelte.ts#L42).".into(),
            vec![("/repo/app.svelte.ts", Some(42), None, "app.svelte.ts")],
        ),
        (
            "Open [README.md](file:///Users/dev/project/README.md)".into(),
            vec![("/Users/dev/project/README.md", None, None, "README.md")],
        ),
        (
            "Updated file:///repo/src/routes.rs#L10-L25.".into(),
            vec![("/repo/src/routes.rs", Some(10), Some(25), "routes.rs")],
        ),
        (
            "[file:///Users/dev/My%20Projects/design%20notes.md#L12](file:///Users/dev/My%20Projects/design%20notes.md#L12)".into(),
            vec![("/Users/dev/My Projects/design notes.md", Some(12), None, "design notes.md")],
        ),
        (
            "[`/repo/src/lib/markdown.ts`](file:///repo/src/lib/markdown.ts#L5)".into(),
            vec![("/repo/src/lib/markdown.ts", Some(5), None, "markdown.ts")],
        ),
        (
            "Read [Spec Audit](docs/spec-audit.md) now.".into(),
            vec![("docs/spec-audit.md", None, None, "Spec Audit")],
        ),
        (
            "[SPEC](./SPEC.md#L12-L24) [notes](../specs/audit.md#L5) [x](a.mdx) [Goals](docs/spec.md#goals)".into(),
            vec![
                ("./SPEC.md", Some(12), Some(24), "SPEC"),
                ("../specs/audit.md", Some(5), None, "notes"),
                ("a.mdx", None, None, "x"),
                ("docs/spec.md", None, None, "Goals"),
            ],
        ),
        (
            "[/Users/foo/specs/audit.md](/Users/foo/specs/audit.md)".into(),
            vec![("/Users/foo/specs/audit.md", None, None, "audit.md")],
        ),
        (
            "[App](src/App.svelte#L12-L30) [Routes](backend/src/routes.rs:42) [Shot](assets/shot.png) [Docker](Dockerfile)".into(),
            vec![
                ("src/App.svelte", Some(12), Some(30), "App"),
                ("backend/src/routes.rs", Some(42), None, "Routes"),
                ("assets/shot.png", None, None, "Shot"),
                ("Dockerfile", None, None, "Docker"),
            ],
        ),
        (
            "Created docs/spec-audit.md and ./SPEC.md#L10-L20 plus /Users/foo/specs/audit.md.".into(),
            vec![
                ("docs/spec-audit.md", None, None, "docs/spec-audit.md"),
                ("./SPEC.md", Some(10), Some(20), "./SPEC.md#L10-L20"),
                ("/Users/foo/specs/audit.md", None, None, "/Users/foo/specs/audit.md"),
            ],
        ),
        (
            "**SPEC_AUDIT.md:12-20** is ready".into(),
            vec![("SPEC_AUDIT.md", Some(12), Some(20), "SPEC_AUDIT.md:12-20")],
        ),
        (
            "Open `docs/spec-audit.md` or `/Users/foo/audit.md#L12`.".into(),
            vec![
                ("docs/spec-audit.md", None, None, "<code>docs/spec-audit.md</code>"),
                ("/Users/foo/audit.md", Some(12), None, "<code>/Users/foo/audit.md#L12</code>"),
            ],
        ),
        (
            "[`docs/spec.md`](docs/spec.md)".into(),
            vec![("docs/spec.md", None, None, "<code>docs/spec.md</code>")],
        ),
        (
            "[x](docs/a\"onmouseover=\"x.md)".into(),
            vec![("docs/a\"onmouseover=\"x.md", None, None, "x")],
        ),
        (spaced("#L15-L30"), vec![(SPACED, Some(15), Some(30), "page.tsx")]),
        (spaced(":42"), vec![(SPACED, Some(42), None, "page.tsx")]),
        (
            format!("- **Schema** ([page.tsx](file://{SPACED})): Added.\n- **B** ([page.tsx](<file://{SPACED}>), [b.ts](file:///b.ts)): Ok."),
            vec![
                (SPACED, None, None, "page.tsx"),
                (SPACED, None, None, "page.tsx"),
                ("/b.ts", None, None, "b.ts"),
            ],
        ),
        (
            "Updated file:///Users/dev/Library/Application Support/web/profile-step.tsx#L12 and file:///repo/other.ts plus docs/spec.md.".into(),
            vec![
                ("/Users/dev/Library/Application Support/web/profile-step.tsx", Some(12), None, "profile-step.tsx"),
                ("/repo/other.ts", None, None, "other.ts"),
                ("docs/spec.md", None, None, "docs/spec.md"),
            ],
        ),
    ];
    for (md, expected) in cases {
        let expected: Vec<FileLinkInfo> = expected
            .into_iter()
            .map(|(path, start, end, label)| (path.into(), start, end, label.into()))
            .collect();
        assert_eq!(file_links(&md), expected, "{md}");
    }
}

#[test]
fn text_that_only_resembles_a_path_is_not_a_file_link() {
    for md in [
        "Inline `file:///repo/secret.rs` and:\n```txt\nfile:///repo/other.rs\n```",
        "[a](https://github.com/a/b/README.md) [b](mailto:x@y.md) [c](#intro) [d](ftp://h/a.md) [e](just-a-word) [f](docs/)",
        "See https://github.com/a/b/README.md and notes.md.bak and foo_bar.mdx2",
        "`use docs/spec.md here` `file:///repo/a.md` `https://x.com/a.md` `src/a.ts` `a.md --flag`",
        "```md\nSee docs/spec.md and [x](docs/a.md)\n```",
        "[note](see v1.2) and [item](plain words here)",
    ] {
        assert_eq!(file_links(md), Vec::<FileLinkInfo>::new(), "{md}");
    }
}

#[test]
fn file_href_parsers_handle_ranges_and_reject_schemes() {
    let parsed = parse_file_link_href("file://localhost/tmp/foo%20bar.rs#L40-L12").unwrap();
    assert_eq!(parsed.path, "/tmp/foo bar.rs");
    assert_eq!((parsed.line_start, parsed.line_end), (Some(12), Some(40)));
    assert_eq!(parsed.basename(), "foo bar.rs");
    assert_eq!(parsed.title(), "/tmp/foo bar.rs:12-40");

    let range = |s: &str| parse_relative_file_href(s).map(|f| (f.path, f.line_start, f.line_end));
    assert_eq!(range("README.md:10-20"), Some(("README.md".into(), Some(10), Some(20))));
    assert_eq!(range("./src/main.rs#L5"), Some(("./src/main.rs".into(), Some(5), None)));
    assert_eq!(range("Makefile"), Some(("Makefile".into(), None, None)));
    for bad in [
        "javascript:alert(1)",
        "javascript:123",
        "data:image/png;base64,abc",
        "//evil.com/app.ts",
        "docs/",
        "plainword",
    ] {
        assert_eq!(range(bad), None, "{bad}");
    }
    assert_eq!(parse_markdown_path_ref("docs/a.md:3").unwrap().line_start, Some(3));
    assert_eq!(parse_markdown_path_ref("docs/a.ts"), None);
}

#[test]
fn carousels_split_on_slides_outside_nested_fences() {
    let body = "![First](/a.png)\n<!-- slide -->\n```html\n<!-- slide -->\n```\n<!-- slide -->\n![Third](/c.png)";
    assert_eq!(
        split_carousel_slides(body),
        ["![First](/a.png)", "```html\n<!-- slide -->\n```", "![Third](/c.png)"]
    );

    let resolve = |src: &str| Some(format!("chat:{src}"));
    let opts = MdOptions {
        resolve_image: Some(&resolve),
        ..MdOptions::default()
    };
    let md = "````carousel\n![Space path](/Users/me/Library/Application Support/shot (1).png)\n<!-- slide -->\n![File URL](file:///Users/me/shot%20two.png)\n<!-- slide -->\n```ts\nconst nested = 1;\n```\n````";
    assert_eq!(
        parse(md, &opts),
        vec![Block::Carousel(vec![
            Slide::Image {
                src: "chat:/Users/me/Library/Application Support/shot (1).png".into(),
                alt: "Space path".into(),
            },
            Slide::Image {
                src: "chat:/Users/me/shot two.png".into(),
                alt: "File URL".into(),
            },
            Slide::Blocks(vec![Block::Code {
                lang: "ts".into(),
                code: "const nested = 1;".into(),
            }]),
        ])]
    );
    let bad = parse("![bad](javascript:alert(1)) ![b](data:text/html;base64,PHNj)", &opts);
    assert!(!blocks(&bad).contains("<img"));
}

#[test]
fn long_fences_keep_inner_fences_intact() {
    let md = "````markdown\n```ts\n# not a heading\nconst x = 1;\n```\n````";
    assert_eq!(
        parse(md, &MdOptions::default()),
        vec![Block::Code {
            lang: "markdown".into(),
            code: "```ts\n# not a heading\nconst x = 1;\n```".into(),
        }]
    );
    assert_eq!(extract_headings(md), []);
    assert_eq!(split(&format!("{md}\n\nAfter")), (vec![md.to_string()], "After".into()));
}

#[test]
fn alerts_and_quotes_are_told_apart() {
    let out = render("> [!NOTE]\n> Storybook crashes.\n> Rendered via `design:build`.\n\n> [!WARNING]\n> Breaking change ahead.\n\n> Plain blockquote line");
    assert_eq!(
        out,
        r#"<div class="md-alert md-alert-note">Storybook crashes.<br>Rendered via <code>design:build</code>.</div><div class="md-alert md-alert-warning">Breaking change ahead.</div><blockquote>Plain blockquote line</blockquote>"#
    );
}

#[test]
fn mermaid_blocks_keep_their_source_and_know_when_they_are_open() {
    let source = "flowchart LR\n  A[\"<script>alert(1)</script>\"] --> B[(\"a & b\")]";
    let block = |closed| {
        vec![Block::Mermaid {
            source: source.into(),
            closed,
        }]
    };
    let opts = MdOptions::default();
    assert_eq!(parse(&format!("```mermaid\n{source}\n```"), &opts), block(true));
    assert_eq!(parse(&format!("```MERMAID\n{source}\n```"), &opts), block(true));
    assert_eq!(parse(&format!("```mermaid\n{source}"), &opts), block(false));
    assert_eq!(parse(&format!("```mermaid\n{source}\n"), &opts), block(false));
    assert!(render(&format!("```mermaid\n{source}\n```")).contains(&escape(source)));
    assert_eq!(
        close_open_fence("```mermaid\nflowchart LR\n  A --> B\n"),
        "```mermaid\nflowchart LR\n  A --> B\n```"
    );
    assert_eq!(close_open_fence("> ~~~\n> a"), "> ~~~\n> a\n>~~~");
}

#[test]
fn tickets_threads_and_artifacts_become_references() {
    let teams = ["ROG".to_string()];
    let opts = MdOptions {
        issues: Some(IssueLinks {
            url_key: "acme",
            team_keys: &teams,
        }),
        ..MdOptions::default()
    };
    let thread = "otask_0123abcd-0123-4567-89ab-0123456789ab";
    let out = blocks(&parse(
        &format!("ROG-12, UTF-8, feat/ROG-13-x `ROG-14` {thread} [Plan](artifact:oart_1) [T](status:ROG-9) [bad](status:nope)"),
        &opts,
    ));
    assert!(out.contains(r#"data-status-ref="ROG-12"><a href="https://linear.app/acme/issue/ROG-12""#));
    assert!(out.contains(&format!(r#"data-status-ref="{thread}">{thread}"#)));
    assert!(out.contains(r#"data-artifact-ref="oart_1">Plan"#));
    assert!(out.contains(r#"data-status-ref="ROG-9">T"#));
    assert_eq!(out.matches("data-status-ref").count(), 3);
    assert!(out.ends_with(" bad</p>"));
}

#[test]
fn domain_chips_replace_bare_urls_and_citation_labels() {
    let opts = MdOptions {
        domain_chips: true,
        ..MdOptions::default()
    };
    assert_eq!(
        blocks(&parse("https://www.x.com/a [1](https://y.com/b) [docs](https://z.com)", &opts)),
        r#"<p><a href="https://www.x.com/a" class="md-domain-chip">x.com</a> <a href="https://y.com/b" class="md-domain-chip">y.com</a> <a href="https://z.com" target="_blank" rel="noopener noreferrer" data-md-link="true">docs</a></p>"#
    );
}

#[test]
fn acp_markers_are_removed_without_touching_code() {
    assert_eq!(
        strip_acp_activity_markers("_[Thinking...]_\n\n  - a\n_[Using tool: Read\nfile]_\n\n\nb\n```\n\n\nx\n```\n_[Using tool: ru"),
        "  - a\n\nb\n```\n\n\nx\n```"
    );
}
