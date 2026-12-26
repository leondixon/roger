use super::text::basename;

/// Highlighter language name for a file path, by file name first and then extension.
pub fn detect_language_from_path(path: &str) -> Option<&'static str> {
    let base = basename(path).to_lowercase();
    if base == "dockerfile" || base.starts_with("dockerfile.") {
        return Some("dockerfile");
    }
    match base.as_str() {
        "makefile" | "gnumakefile" => return Some("makefile"),
        "cmakelists.txt" => return Some("cmake"),
        _ => {}
    }
    let (_, extension) = base.rsplit_once('.')?;
    Some(match extension {
        "rs" => "rust",
        "ts" | "mts" | "cts" | "tsx" => "typescript",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "svelte" => "svelte",
        "html" | "htm" | "xml" | "xhtml" | "plist" | "svg" | "vue" | "astro" => "xml",
        "css" => "css",
        "scss" | "sass" => "scss",
        "less" => "less",
        "json" | "jsonc" | "jsonl" | "ndjson" | "geojson" | "webmanifest" => "json",
        "py" | "pyi" => "python",
        "go" => "go",
        "swift" => "swift",
        "kt" | "kts" => "kotlin",
        "java" => "java",
        "rb" | "rake" => "ruby",
        "sql" => "sql",
        "sh" | "bash" | "zsh" | "fish" | "env" => "bash",
        "ps1" => "powershell",
        "yml" | "yaml" => "yaml",
        "toml" | "ini" | "cfg" | "conf" => "ini",
        "properties" => "properties",
        "md" | "mdx" | "markdown" => "markdown",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => "cpp",
        "cs" => "csharp",
        "php" => "php",
        "graphql" | "gql" => "graphql",
        "diff" | "patch" => "diff",
        "lua" => "lua",
        "dart" => "dart",
        "ex" | "exs" => "elixir",
        "scala" => "scala",
        "r" => "r",
        "proto" => "protobuf",
        "pl" | "pm" => "perl",
        "tex" => "latex",
        "nix" => "nix",
        "cmake" => "cmake",
        "gradle" | "groovy" => "groovy",
        "hs" => "haskell",
        "nginx" => "nginx",
        "mk" | "make" => "makefile",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_by_file_name_then_extension() {
        assert_eq!(
            detect_language_from_path("a/Dockerfile.dev"),
            Some("dockerfile")
        );
        assert_eq!(detect_language_from_path("CMakeLists.txt"), Some("cmake"));
        assert_eq!(detect_language_from_path("src/App.TSX"), Some("typescript"));
        assert_eq!(detect_language_from_path("src/v1.2/readme"), None);
        assert_eq!(detect_language_from_path("trailing."), None);
    }
}
