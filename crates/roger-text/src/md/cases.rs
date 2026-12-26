//! why: carried over from the Svelte app's `markdownEdgeCases.test.ts`, whose behaviour must match.

pub type Case = (&'static str, &'static str, &'static str);

pub const REPORTED_REPLY_CARD_BUG: &[Case] = &[
    (
        "italic inside bold does not flip later bold spans around inline code",
        "- **What it intentionally *cannot* do:** Because there's no bot user and `socket_mode_enabled: false`, **Slack can't push events to Roger** (no `@Roger` triggers). Trigger it *from inside Slack*.",
        "<ul><li><strong>What it intentionally <em>cannot</em> do:</strong> Because there's no bot user and <code>socket_mode_enabled: false</code>, <strong>Slack can't push events to Roger</strong> (no <code>@Roger</code> triggers). Trigger it <em>from inside Slack</em>.</li></ul>",
    ),
];

pub const EMPHASIS_NESTING: &[Case] = &[
    (
        "italic inside bold",
        "**a *b* c**",
        "<strong>a <em>b</em> c</strong>",
    ),
    (
        "bold inside italic",
        "*a **b** c*",
        "<em>a <strong>b</strong> c</em>",
    ),
    (
        "italic at the start of bold",
        "***a* b**",
        "<strong><em>a</em> b</strong>",
    ),
    (
        "italic at the end of bold",
        "**a *b***",
        "<strong>a <em>b</em></strong>",
    ),
    (
        "bold at the end of italic",
        "*a **b***",
        "<em>a <strong>b</strong></em>",
    ),
    (
        "bold and italic together",
        "***a***",
        "<em><strong>a</strong></em>",
    ),
    (
        "underscore italic inside bold",
        "**a _b_ c**",
        "<strong>a <em>b</em> c</strong>",
    ),
    (
        "bold inside underscore italic",
        "_a **b** c_",
        "<em>a <strong>b</strong> c</em>",
    ),
    (
        "strikethrough around bold",
        "~~a **b**~~",
        "<del>a <strong>b</strong></del>",
    ),
    (
        "bold around strikethrough",
        "**a ~~b~~**",
        "<strong>a <del>b</del></strong>",
    ),
    (
        "bold wrapped over two lines",
        "**a\nb** c",
        "<strong>a<br>b</strong> c",
    ),
];

pub const BOLD_SPANS_CODE_AND_PUNCTUATION: &[Case] = &[
    (
        "several bold spans",
        "**a** b **c** d **e**",
        "<strong>a</strong> b <strong>c</strong> d <strong>e</strong>",
    ),
    (
        "bold spanning inline code",
        "**set `x_y` now**",
        "<strong>set <code>x_y</code> now</strong>",
    ),
    (
        "bold wrapping only code",
        "**`a*b`**",
        "<strong><code>a*b</code></strong>",
    ),
    (
        "code between bold spans",
        "**a** `**` **b**",
        "<strong>a</strong> <code>**</code> <strong>b</strong>",
    ),
    (
        "colon before the closing marker",
        "**Note:** text",
        "<strong>Note:</strong> text",
    ),
    (
        "colon with no space after",
        "**Note:**text",
        "<strong>Note:</strong>text",
    ),
    (
        "paren before the closing marker",
        "**a (b)** c",
        "<strong>a (b)</strong> c",
    ),
    (
        "full stop before the closing marker",
        "**Done.** Next",
        "<strong>Done.</strong> Next",
    ),
    (
        "punctuation after the closing marker",
        "(**a**), **b**.",
        "(<strong>a</strong>), <strong>b</strong>.",
    ),
    (
        "quotes inside bold",
        "**\"a\"** b",
        "<strong>&quot;a&quot;</strong> b",
    ),
    (
        "stray space before the closing marker",
        "**Note: **text",
        "<strong>Note: </strong>text",
    ),
    (
        "bold beside CJK text",
        "这是**重点**。",
        "这是<strong>重点</strong>。",
    ),
    (
        "bold starting with an emoji",
        "**🚀 Ship** it",
        "<strong>🚀 Ship</strong> it",
    ),
];

pub const UNDERSCORES_AND_IDENTIFIERS: &[Case] = &[
    (
        "underscore italic",
        "_a b_ c",
        "<em>a b</em> c",
    ),
    (
        "underscore bold",
        "__a b__ c",
        "<strong>a b</strong> c",
    ),
    (
        "snake_case",
        "socket_mode_enabled and foo_bar_baz",
        "socket_mode_enabled and foo_bar_baz",
    ),
    (
        "snake_case inside bold",
        "**socket_mode_enabled**",
        "<strong>socket_mode_enabled</strong>",
    ),
    (
        "snake_case inside underscore italic",
        "_set foo_bar now_",
        "<em>set foo_bar now</em>",
    ),
    (
        "leading underscores",
        "_private and __dirname",
        "_private and __dirname",
    ),
    (
        "dunder names",
        "__init__ and __main__",
        "__init__ and __main__",
    ),
    (
        "dunder file paths",
        "src/__tests__/a.ts and __init__.py",
        "src/__tests__/a.ts and __init__.py",
    ),
    (
        "dunder attributes",
        "obj.__custom__ and __thing__()",
        "obj.__custom__ and __thing__()",
    ),
];

pub const LITERAL_AND_UNMATCHED_MARKERS: &[Case] = &[
    (
        "unclosed bold",
        "**a b",
        "**a b",
    ),
    (
        "unopened bold",
        "a b** c",
        "a b** c",
    ),
    (
        "unmatched bold after a good span",
        "**a** b **c",
        "<strong>a</strong> b **c",
    ),
    (
        "stray single asterisk",
        "5 * 3 * 2",
        "5 * 3 * 2",
    ),
    (
        "intraword asterisks",
        "a*b*c",
        "a*b*c",
    ),
    (
        "exponents",
        "2**10 and 2**20",
        "2**10 and 2**20",
    ),
    (
        "file globs",
        "src/*.ts and lib/*.ts",
        "src/*.ts and lib/*.ts",
    ),
    (
        "globstar paths",
        "src/**/*.ts and **/*.js",
        "src/**/*.ts and **/*.js",
    ),
    (
        "bold around a globstar path",
        "**src/**/*.ts**",
        "<strong>src/**/*.ts</strong>",
    ),
    (
        "bold absolute path",
        "**/api/users** route",
        "<strong>/api/users</strong> route",
    ),
    (
        "wildcard scopes",
        "reactions:*, files:* ok",
        "reactions:*, files:* ok",
    ),
    (
        "starred calls",
        "count(*) and sum(*)",
        "count(*) and sum(*)",
    ),
    (
        "approximate values",
        "~5 to ~10",
        "~5 to ~10",
    ),
    (
        "escaped asterisks",
        "\\*a\\* and \\*\\*b\\*\\*",
        "*a* and **b**",
    ),
    (
        "escaped underscore",
        "a \\_b\\_ c",
        "a _b_ c",
    ),
    (
        "escaped backtick",
        "\\`a\\`",
        "`a`",
    ),
    (
        "escaped backslash",
        "a \\\\ b",
        "a \\ b",
    ),
    (
        "escaped asterisk inside bold",
        "**a \\* b**",
        "<strong>a * b</strong>",
    ),
    (
        "backslashes before letters",
        "C:\\Users\\leon",
        "C:\\Users\\leon",
    ),
    (
        "backslash line break",
        "a\\\nb",
        "a<br>b",
    ),
    (
        "escaped link",
        "\\[a](b.md)",
        "[a](<a b.md>b.md</a>)",
    ),
    (
        "escaped list number",
        "1\\. a",
        "1. a",
    ),
    (
        "text that looks like an internal placeholder",
        "@@INLINECODE_0@@ `a`",
        "@@INLINECODE_0@@ <code>a</code>",
    ),
];

pub const INLINE_CODE: &[Case] = &[
    (
        "markers stay literal",
        "`**a** _b_ [c](d.md)`",
        "<code>**a** _b_ [c](d.md)</code>",
    ),
    (
        "html is escaped",
        "`<b>&</b>`",
        "<code>&lt;b&gt;&amp;&lt;/b&gt;</code>",
    ),
    (
        "entities stay literal",
        "`&amp;`",
        "<code>&amp;amp;</code>",
    ),
    (
        "double backticks hold a backtick",
        "`` a`b ``",
        "<code>a`b</code>",
    ),
    (
        "triple backticks inline",
        "```a``` b",
        "<code>a</code> b",
    ),
    (
        "backslash is literal",
        "`a\\` b",
        "<code>a\\</code> b",
    ),
    (
        "two trailing-backslash spans stay separate",
        "`C:\\` and `D:\\`",
        "<code>C:\\</code> and <code>D:\\</code>",
    ),
    (
        "trailing-backslash span before normal span",
        "`C:\\` and `foo`",
        "<code>C:\\</code> and <code>foo</code>",
    ),
    (
        "trailing-backslash span before parenthesized span",
        "`C:\\` (`foo`)",
        "<code>C:\\</code> (<code>foo</code>)",
    ),
    (
        "trailing-backslash span before unclosed backtick",
        "`C:\\` and `unclosed",
        "<code>C:\\</code> and `unclosed",
    ),
    (
        "trailing-backslash span before prose escape and code",
        "`a\\` foo \\` bar `baz`",
        "<code>a\\</code> foo ` bar <code>baz</code>",
    ),
    (
        "even backslashes before closer stay literal",
        "`a\\\\` and `b`",
        "<code>a\\\\</code> and <code>b</code>",
    ),
    (
        "trailing-backslash span before escaped-backtick span",
        "`C:\\` and `\\`foo\\``",
        "<code>C:\\</code> and <code>`foo`</code>",
    ),
    (
        "escaped template literal does not invert later code spans",
        "Switch `'X-Roger-Auth': AUTH_TOKEN` to `'Authorization': \\`Bearer ${AUTH_TOKEN}\\`` (matching `fetchLocalBackendBuffer`, `uploadLocalFileToBackend`, and `electron/devErrorReports.cjs`). Check `res.statusCode`: on non-2xx, log a `console.warn` with the HTTP status before resolving `{ pausedThreads: 0 }`.",
        "Switch <code>'X-Roger-Auth': AUTH_TOKEN</code> to <code>'Authorization': `Bearer ${AUTH_TOKEN}`</code> (matching <code>fetchLocalBackendBuffer</code>, <code>uploadLocalFileToBackend</code>, and <code>electron/devErrorReports.cjs</code>). Check <code>res.statusCode</code>: on non-2xx, log a <code>console.warn</code> with the HTTP status before resolving <code>{ pausedThreads: 0 }</code>.",
    ),
    (
        "escaped backticks at both ends of code span",
        "`\\`Bearer ${AUTH_TOKEN}\\`` and `ok`",
        "<code>`Bearer ${AUTH_TOKEN}`</code> and <code>ok</code>",
    ),
    (
        "escaped backticks inside a single-backtick span",
        "`Use \\`foo\\` here` and `bar`",
        "<code>Use `foo` here</code> and <code>bar</code>",
    ),
    (
        "multiple escaped template literals in one span",
        "`a = \\`x\\`, b = \\`y\\`` and `c`",
        "<code>a = `x`, b = `y`</code> and <code>c</code>",
    ),
    (
        "single escaped backtick inside a code span",
        "`the \\` char` and `foo`",
        "<code>the ` char</code> and <code>foo</code>",
    ),
    (
        "single escaped backtick at end of a code span",
        "`ends with \\`` and `foo`",
        "<code>ends with `</code> and <code>foo</code>",
    ),
    (
        "escaped-backtick span before trailing-backslash span",
        "`Use \\`foo\\` here` and `C:\\`",
        "<code>Use `foo` here</code> and <code>C:\\</code>",
    ),
    (
        "escaped backticks wrapped over a soft line break",
        "Use `'Authorization': \\`Bearer\n${AUTH_TOKEN}\\`` with `foo`",
        "Use <code>'Authorization': `Bearer ${AUTH_TOKEN}`</code> with <code>foo</code>",
    ),
    (
        "unclosed backtick",
        "a `b **c**",
        "a `b <strong>c</strong>",
    ),
    (
        "wraps over a line break",
        "a `b\nc` d",
        "a <code>b c</code> d",
    ),
];

pub const LINKS: &[Case] = &[
    (
        "bold label",
        "[**a** b](https://x.com)",
        "<a https://x.com><strong>a</strong> b</a>",
    ),
    (
        "bold around a link",
        "**[a](https://x.com)**",
        "<strong><a https://x.com>a</a></strong>",
    ),
    (
        "code label",
        "[`a_b`](https://x.com)",
        "<a https://x.com><code>a_b</code></a>",
    ),
    (
        "label with brackets",
        "[[WIP] a](https://x.com)",
        "<a https://x.com>[WIP] a</a>",
    ),
    (
        "title is dropped",
        "[a](https://x.com \"T\")",
        "<a https://x.com>a</a>",
    ),
    (
        "balanced parens in the url",
        "[a](https://x.com/b_(c)) d",
        "<a https://x.com/b_(c)>a</a> d",
    ),
    (
        "doubly nested parens",
        "[a](https://x.com/b(c(d)))",
        "<a https://x.com/b(c(d))>a</a>",
    ),
    (
        "link inside parens",
        "(see [a](https://x.com))",
        "(see <a https://x.com>a</a>)",
    ),
    (
        "underscores in the url",
        "_[a](https://x.com/b_c_d)_",
        "<em><a https://x.com/b_c_d>a</a></em>",
    ),
    (
        "bare url",
        "at https://x.com/a_b_c.",
        "at <a https://x.com/a_b_c>https://x.com/a_b_c</a>.",
    ),
    (
        "bare url in bold",
        "**https://x.com**, ok",
        "<strong><a https://x.com>https://x.com</a></strong>, ok",
    ),
    (
        "bold ending in a bare url",
        "**see https://x.com/a**",
        "<strong>see <a https://x.com/a>https://x.com/a</a></strong>",
    ),
    (
        "bare url with parens",
        "https://x.com/b_(c) d",
        "<a https://x.com/b_(c)>https://x.com/b_(c)</a> d",
    ),
    (
        "bare url in parens",
        "(https://x.com/a)",
        "(<a https://x.com/a>https://x.com/a</a>)",
    ),
    (
        "bare url in quotes",
        "\"https://x.com\"",
        "&quot;<a https://x.com>https://x.com</a>&quot;",
    ),
    (
        "bare url with a query",
        "https://x.com?a=1&b=2",
        "<a https://x.com?a=1&amp;b=2>https://x.com?a=1&amp;b=2</a>",
    ),
    (
        "url in code",
        "`https://x.com`",
        "<code>https://x.com</code>",
    ),
    (
        "angle-bracket url",
        "<https://x.com/a>",
        "<a https://x.com/a>https://x.com/a</a>",
    ),
    (
        "angle-bracket email",
        "<a.b@x.com>",
        "<a mailto:a.b@x.com>a.b@x.com</a>",
    ),
    (
        "bare email stays text",
        "mail a_b@x.com or icon@2x.png",
        "mail a_b@x.com or icon@2x.png",
    ),
    (
        "mailto link",
        "[a](mailto:a@x.com)",
        "<a mailto:a@x.com>a</a>",
    ),
    (
        "brackets that are not a link",
        "arr[0] (b) [c]",
        "arr[0] (b) [c]",
    ),
];

pub const LISTS: &[Case] = &[
    (
        "bullet in bullet",
        "- a\n  - b\n    - c\n- d",
        "<ul><li>a<ul><li>b<ul><li>c</li></ul></li></ul></li><li>d</li></ul>",
    ),
    (
        "numbers in bullet",
        "- a\n  1. b\n  2. c",
        "<ul><li>a<ol><li>b</li><li>c</li></ol></li></ul>",
    ),
    (
        "bullets in numbers",
        "1. a\n   - b\n2. c",
        "<ol><li>a<ul><li>b</li></ul></li><li>c</li></ol>",
    ),
    (
        "bullets under-indented in numbers",
        "1. a\n  - b\n2. c",
        "<ol><li>a<ul><li>b</li></ul></li><li>c</li></ol>",
    ),
    (
        "tab indentation",
        "- a\n\t- b",
        "<ul><li>a<ul><li>b</li></ul></li></ul>",
    ),
    (
        "one-space jitter stays one list",
        "- a\n - b\n- c",
        "<ul><li>a</li><li>b</li><li>c</li></ul>",
    ),
    (
        "first item indented",
        "  - a\n  - b",
        "<ul><li>a</li><li>b</li></ul>",
    ),
    (
        "paren numbering",
        "1) a\n2) b",
        "<ol><li>a</li><li>b</li></ol>",
    ),
    (
        "wrapped item text",
        "- a\n  b\n- c",
        "<ul><li>a<br>b</li><li>c</li></ul>",
    ),
    (
        "bold wrapped inside an item",
        "- **a\n  b** c",
        "<ul><li><strong>a<br>b</strong> c</li></ul>",
    ),
    (
        "several paragraphs in an item",
        "1. a\n\n   b\n\n2. c",
        "<ol><li><p>a</p><p>b</p></li><li>c</li></ol>",
    ),
    (
        "quote in an item",
        "- a\n  > b",
        "<ul><li>a<blockquote>b</blockquote></li></ul>",
    ),
    (
        "asterisk bullets with emphasis",
        "* **a**: *b*\n* c",
        "<ul><li><strong>a</strong>: <em>b</em></li><li>c</li></ul>",
    ),
    (
        "paragraph straight after a list",
        "- a\nb",
        "<ul><li>a</li></ul><p>b</p>",
    ),
    (
        "numbered task list",
        "1. [x] a\n2. [ ] b",
        "<ol class=\"task-list\"><li class=\"task-list-item\"><input type=\"checkbox\" class=\"task-checkbox\" disabled checked><span>a</span></li><li class=\"task-list-item\"><input type=\"checkbox\" class=\"task-checkbox\" disabled><span>b</span></li></ol>",
    ),
];

pub const CODE_BLOCKS: &[Case] = &[
    (
        "markdown and html stay literal",
        "```md\n**a** <b> &amp; [c](d.md)\n```",
        "<pre>**a** &lt;b&gt; &amp;amp; [c](d.md)</pre>",
    ),
    (
        "unclosed fence",
        "a\n\n```\n**b**",
        "<p>a</p><pre>**b**</pre>",
    ),
    (
        "tilde fence holds backticks",
        "~~~\n```\na\n~~~\nb",
        "<pre>```\na</pre><p>b</p>",
    ),
    (
        "long fence holds a short one",
        "````\n```\na\n```\n````",
        "<pre>```\na\n```</pre>",
    ),
    (
        "blank lines are kept",
        "```\na\n\n\n\nb\n```",
        "<pre>a\n\n\n\nb</pre>",
    ),
    (
        "inside a list item, dedented",
        "1. a\n   ```\n   b\n     c\n   ```\n2. d",
        "<ol><li>a<pre>b\n  c</pre></li><li>d</li></ol>",
    ),
    (
        "opened on the item line",
        "1. ```\n   a\n   ```\n2. b\n\nc",
        "<ol><li><pre>a</pre></li><li>b</li></ol><p>c</p>",
    ),
    (
        "inside a quote",
        "> a\n> ```\n> b\n> ```\n> c",
        "<blockquote><p>a</p><pre>b</pre><p>c</p></blockquote>",
    ),
    (
        "unclosed inside a quote ends with it",
        "> ```\n> a\n\nb",
        "<blockquote><pre>a</pre></blockquote><p>b</p>",
    ),
];

pub const QUOTES_HEADINGS_RULES_AND_TABLES: &[Case] = &[
    (
        "quote with formatting",
        "> **a *b***\n> c",
        "<blockquote><strong>a <em>b</em></strong><br>c</blockquote>",
    ),
    (
        "nested quote",
        "> a\n> > b",
        "<blockquote>a<blockquote>b</blockquote></blockquote>",
    ),
    (
        "list in a quote",
        "> a\n> - b\n> - c",
        "<blockquote>a<ul><li>b</li><li>c</li></ul></blockquote>",
    ),
    (
        "heading formatting",
        "## **a** `b`",
        "<h2 id=\"a-b\"><strong>a</strong> <code>b</code></h2>",
    ),
    (
        "heading ending in a hash",
        "## C#",
        "<h2 id=\"c\">C#</h2>",
    ),
    (
        "heading with closing hashes",
        "## a ##",
        "<h2 id=\"a\">a</h2>",
    ),
    (
        "hashtag is not a heading",
        "#a",
        "<p>#a</p>",
    ),
    (
        "rules",
        "---\n***\n* * *\n- - -",
        "<hr><hr><hr><hr>",
    ),
    (
        "bold line is not a rule",
        "**a**\n\n---",
        "<p><strong>a</strong></p><hr>",
    ),
    (
        "table cells with formatting",
        "| a | b |\n|---|---|\n| **c *d*** | `e|f` |",
        "<table><thead><tr><th scope=\"col\">a</th><th scope=\"col\">b</th></tr></thead><tbody><tr><td><strong>c <em>d</em></strong></td><td><code>e|f</code></td></tr></tbody></table>",
    ),
    (
        "escaped pipes in cells and code",
        "| a |\n|---|\n| b \\| `c \\| d` |",
        "<table><thead><tr><th scope=\"col\">a</th></tr></thead><tbody><tr><td>b | <code>c | d</code></td></tr></tbody></table>",
    ),
    (
        "line breaks in cells",
        "| a |\n|---|\n| b<br>c<br/>d |",
        "<table><thead><tr><th scope=\"col\">a</th></tr></thead><tbody><tr><td>b<br>c<br>d</td></tr></tbody></table>",
    ),
    (
        "pipe in prose above a rule",
        "a | b\n---",
        "<p>a | b</p><hr>",
    ),
    (
        "entities",
        "a &lt;b&gt; &amp; &#39;c&#39; &rarr; &bogus;",
        "<p>a &lt;b&gt; &amp; 'c' → &amp;bogus;</p>",
    ),
];
