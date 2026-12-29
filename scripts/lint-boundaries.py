#!/usr/bin/env python3
"""Checks backend module boundaries and workspace crate dependencies."""

import re
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BACKEND_SRC = ROOT / "crates" / "roger-backend" / "src"
CRATES_DIR = ROOT / "crates"

# why: strings, chars and comments are tokenized so `crate::x` inside them is ignored.
TOKEN = re.compile(
    r"""//[^\n]*|/\*|(?<!\w)[bc]?r(\#*)"[\s\S]*?"\1|"(?:\\[\s\S]|[^"\\])*"|'(?:\\.[^'\n]*|[^\\'\n])'|[^\W\d]\w*"""
)
BLOCK_DELIMITER = re.compile(r"/\*|\*/")
CRATE_USE = re.compile(r"\bcrate::(?:\{([^}]*)\}|([A-Za-z_][A-Za-z0-9_]*))")
CFG_TEST = re.compile(r"#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]")

ALL_BACKEND_MODULES = frozenset(
    {
        "models",
        "ticket_prefix",
        "events",
        "db",
        "workspace",
        "llm",
        "runtime",
        "auth",
        "integrations",
        "mcp",
        "vault",
        "worker",
        "coordination",
        "http",
        "hub",
        "sync",
        "main",
        "app",
        "ports",
        "server",
        "sandbox_mode",
    }
)

BACKEND_ALLOWED = {
    "models": frozenset(),
    "ticket_prefix": frozenset({"models"}),
    "events": frozenset({"models"}),
    "db": frozenset({"models", "events", "ticket_prefix"}),
    "workspace": frozenset({"models", "events", "ticket_prefix", "db"}),
    "llm": frozenset({"models", "events", "ticket_prefix", "db"}),
    "runtime": frozenset({"models", "events", "ticket_prefix", "db", "workspace", "llm"}),
    "auth": frozenset(
        {"models", "events", "ticket_prefix", "db", "workspace", "llm", "runtime", "worker", "coordination"}
    ),
    "integrations": frozenset(
        {"models", "events", "ticket_prefix", "db", "workspace", "llm", "runtime", "auth"}
    ),
    "mcp": frozenset(
        {
            "models",
            "events",
            "ticket_prefix",
            "db",
            "workspace",
            "llm",
            "runtime",
            "auth",
            "integrations",
        }
    ),
    "vault": frozenset(
        {
            "models",
            "events",
            "ticket_prefix",
            "db",
            "workspace",
            "llm",
            "runtime",
            "auth",
            "integrations",
            "mcp",
        }
    ),
    "build_stamp": frozenset({"worker"}),
    "worker": frozenset(
        {
            "models",
            "events",
            "ticket_prefix",
            "db",
            "workspace",
            "llm",
            "runtime",
            "integrations",
            "mcp",
            "vault",
        }
    ),
    "coordination": frozenset(
        {
            "models",
            "events",
            "ticket_prefix",
            "db",
            "workspace",
            "llm",
            "runtime",
            "integrations",
            "mcp",
            "vault",
            "worker",
        }
    ),
    "sync": frozenset(
        {
            "models",
            "events",
            "ticket_prefix",
            "db",
            "llm",
            "coordination",
            "app",
        }
    ),
    "http": ALL_BACKEND_MODULES,
    "hub": ALL_BACKEND_MODULES,
    "main": ALL_BACKEND_MODULES,
    "app": ALL_BACKEND_MODULES,
    "ports": ALL_BACKEND_MODULES,
    "server": ALL_BACKEND_MODULES,
    "sandbox_mode": ALL_BACKEND_MODULES,
}

KNOWN_EXCEPTIONS = {
    ("events", "coordination"): 1,
    ("events", "worker"): 1,
    ("mcp", "app"): 9,
    ("mcp", "coordination"): 21,
    ("mcp", "sync"): 1,
    ("workspace", "app"): 1,
    ("workspace", "runtime"): 2,
}

CRATE_ALLOWED = {
    "roger-protocol": frozenset(),
    "roger-sync": frozenset({"roger-protocol"}),
    "roger-core": frozenset({"roger-protocol"}),
    "roger-tokens": frozenset({"roger-protocol", "roger-core"}),
    "roger-text": frozenset({"roger-protocol", "roger-core"}),
    "roger-layout": frozenset({"roger-protocol", "roger-core"}),
    "roger-gpu": frozenset({"roger-protocol", "roger-core"}),
    "roger-shell": frozenset({"roger-protocol", "roger-core"}),
    "roger-kit": frozenset(
        {"roger-protocol", "roger-core", "roger-tokens", "roger-text", "roger-layout"}
    ),
    "roger-state": frozenset(
        {
            "roger-protocol",
            "roger-sync",
            "roger-core",
            "roger-tokens",
            "roger-text",
            "roger-layout",
            "roger-kit",
        }
    ),
    "roger-views": frozenset(
        {
            "roger-protocol",
            "roger-sync",
            "roger-core",
            "roger-tokens",
            "roger-text",
            "roger-layout",
            "roger-kit",
            "roger-state",
        }
    ),
    "roger-web": frozenset(
        {
            "roger-protocol",
            "roger-sync",
            "roger-core",
            "roger-tokens",
            "roger-text",
            "roger-layout",
            "roger-gpu",
            "roger-kit",
            "roger-state",
            "roger-views",
        }
    ),
    "roger-test": frozenset(
        {
            "roger-protocol",
            "roger-sync",
            "roger-core",
            "roger-tokens",
            "roger-text",
            "roger-layout",
            "roger-gpu",
            "roger-kit",
            "roger-state",
        }
    ),
    "roger-app": frozenset(
        {
            "roger-protocol",
            "roger-sync",
            "roger-core",
            "roger-tokens",
            "roger-text",
            "roger-layout",
            "roger-gpu",
            "roger-shell",
            "roger-kit",
            "roger-state",
            "roger-views",
            "roger-test",
        }
    ),
    "roger-backend-models": frozenset({"roger-protocol"}),
    "roger-creator": frozenset(),
    "roger-workspace": frozenset({"roger-protocol", "roger-backend-models"}),
    "roger-db": frozenset({"roger-protocol", "roger-backend-models", "roger-workspace"}),
    "roger-integrations": frozenset(
        {"roger-protocol", "roger-backend-models", "roger-workspace", "roger-db"}
    ),
    "roger-runtime": frozenset(
        {"roger-protocol", "roger-backend-models", "roger-workspace", "roger-db"}
    ),
    "roger-mcp": frozenset(
        {
            "roger-protocol",
            "roger-backend-models",
            "roger-workspace",
            "roger-db",
            "roger-runtime",
        }
    ),
    "roger-worker": frozenset(
        {
            "roger-protocol",
            "roger-backend-models",
            "roger-workspace",
            "roger-db",
            "roger-runtime",
            "roger-integrations",
            "roger-mcp",
        }
    ),
    "roger-backend": frozenset(
        {
            "roger-protocol",
            "roger-sync",
            "roger-backend-models",
            "roger-creator",
            "roger-workspace",
            "roger-db",
            "roger-integrations",
            "roger-runtime",
            "roger-mcp",
            "roger-worker",
        }
    ),
}


def mask_comments_and_literals(source):
    chars = list(source)
    pos = 0
    while match := TOKEN.search(source, pos):
        pos = match.end()
        tok = match[0]
        if tok == "/*":
            depth = 1
            while depth and (found := BLOCK_DELIMITER.search(source, pos)):
                depth += 1 if found[0] == "/*" else -1
                pos = found.end()
            if depth:
                pos = len(source)
            for i in range(match.start(), pos):
                if chars[i] != "\n":
                    chars[i] = " "
        elif tok.startswith("//") or tok[0] in ("'", '"') or (len(tok) > 1 and tok[-1] in ('"', "#")):
            for i in range(match.start(), pos):
                if chars[i] != "\n":
                    chars[i] = " "
    return "".join(chars)


def strip_cfg_test_items(cleaned):
    chars = list(cleaned)
    n = len(chars)
    i = 0
    while m := CFG_TEST.search(cleaned, i):
        start = m.start()
        j = m.end()
        while j < n:
            if chars[j] == "#":
                while j < n and chars[j] != "]":
                    j += 1
                j += 1
                continue
            if chars[j] == ";":
                j += 1
                break
            if chars[j] == "{":
                depth = 1
                j += 1
                while j < n and depth > 0:
                    if chars[j] == "{":
                        depth += 1
                    elif chars[j] == "}":
                        depth -= 1
                    j += 1
                break
            j += 1
        for k in range(start, j):
            if chars[k] != "\n":
                chars[k] = " "
        i = j
    return "".join(chars)


def is_test_only_file(rel):
    parts = rel.parts
    if parts[0] == "bin":
        return True
    name = rel.name
    return "tests" in parts or name == "e2e_tests.rs" or name == "tests.rs" or name.endswith("_tests.rs")


def scan_backend_boundaries():
    errors = []
    unknown_modules = set()
    disallowed = defaultdict(list)

    for path in sorted(BACKEND_SRC.rglob("*.rs")):
        rel = path.relative_to(BACKEND_SRC)
        if is_test_only_file(rel):
            continue
        src_mod = rel.parts[0].removesuffix(".rs")
        if src_mod not in BACKEND_ALLOWED:
            unknown_modules.add(src_mod)
            continue

        raw = path.read_text(encoding="utf-8")
        non_test = strip_cfg_test_items(mask_comments_and_literals(raw))
        allowed = BACKEND_ALLOWED[src_mod]

        for lineno, line in enumerate(non_test.splitlines(), 1):
            for match in CRATE_USE.finditer(line):
                targets = []
                if match.group(1) is not None:
                    for item in match.group(1).split(","):
                        head = item.strip().split("::", 1)[0].strip()
                        if head and head != "self":
                            targets.append(head)
                else:
                    targets.append(match.group(2))

                for raw_target in targets:
                    target_mod = raw_target if raw_target in ALL_BACKEND_MODULES else "main"
                    if target_mod == src_mod or target_mod in allowed:
                        continue
                    disallowed[(src_mod, target_mod)].append(f"{rel}:{lineno}")

    for mod in sorted(unknown_modules):
        errors.append(
            f"Unknown backend module `{mod}` under crates/roger-backend/src; add it to BACKEND_ALLOWED."
        )

    for pair, locs in sorted(disallowed.items()):
        actual = len(locs)
        if pair not in KNOWN_EXCEPTIONS:
            sample = ", ".join(locs[:5])
            extra = f" (+{actual - 5} more)" if actual > 5 else ""
            errors.append(
                f"Disallowed dependency {pair[0]} -> {pair[1]} ({actual}): {sample}{extra}"
            )
        else:
            limit = KNOWN_EXCEPTIONS[pair]
            if actual > limit:
                sample = ", ".join(locs[:5])
                extra = f" (+{actual - 5} more)" if actual > 5 else ""
                errors.append(
                    f"Known exception {pair[0]} -> {pair[1]} grew from {limit} to {actual}: {sample}{extra}"
                )

    for pair, limit in sorted(KNOWN_EXCEPTIONS.items()):
        actual = len(disallowed.get(pair, ()))
        if actual < limit:
            if actual == 0:
                errors.append(
                    f"Known exception {pair[0]} -> {pair[1]} is now 0 (was {limit}); remove it from KNOWN_EXCEPTIONS."
                )
            else:
                errors.append(
                    f"Known exception {pair[0]} -> {pair[1]} dropped from {limit} to {actual}; lower its count in KNOWN_EXCEPTIONS."
                )

    return errors


def parse_workspace_deps(cargo_toml):
    deps = []
    seen = set()
    section = ""
    for raw_line in cargo_toml.read_text(encoding="utf-8").splitlines():
        line = raw_line.split("#", 1)[0].strip()
        if not line:
            continue
        if line.startswith("[") and line.endswith("]"):
            section = line[1:-1].strip()
            for prefix in ("dependencies.", "build-dependencies."):
                idx = section.find(prefix)
                if idx != -1 and (idx == 0 or section[idx - 1] == "."):
                    sub = section[idx + len(prefix) :].split(".", 1)[0].strip('"').strip("'")
                    if sub.startswith("roger-") and (sub, section) not in seen:
                        seen.add((sub, section))
                        deps.append((sub, section))
            continue
        is_prod_dep = (
            section in ("dependencies", "build-dependencies")
            or section.endswith(".dependencies")
            or section.endswith(".build-dependencies")
        )
        if not is_prod_dep or "=" not in line:
            continue
        raw_key, raw_val = line.split("=", 1)
        key = raw_key.strip().split(".", 1)[0].strip('"').strip("'")
        pkg_match = re.search(r'\bpackage\s*=\s*"(roger-[A-Za-z0-9_-]+)"', raw_val)
        dep = pkg_match.group(1) if pkg_match else key
        if dep.startswith("roger-") and (dep, section) not in seen:
            seen.add((dep, section))
            deps.append((dep, section))
    return deps


def scan_crate_boundaries():
    errors = []
    for cargo_toml in sorted(CRATES_DIR.glob("*/Cargo.toml")):
        crate_name = cargo_toml.parent.name
        if crate_name not in CRATE_ALLOWED:
            errors.append(
                f"Unknown workspace crate `{crate_name}` in {cargo_toml.relative_to(ROOT)}; add it to CRATE_ALLOWED."
            )
            continue
        allowed = CRATE_ALLOWED[crate_name]
        for dep, section in parse_workspace_deps(cargo_toml):
            if dep not in allowed:
                errors.append(
                    f"Disallowed crate dependency {crate_name} -> {dep} in [{section}] ({cargo_toml.relative_to(ROOT)})"
                )
    return errors


def main():
    errors = scan_backend_boundaries() + scan_crate_boundaries()
    if errors:
        print(f"Boundary lint failed with {len(errors)} issue(s):\n", file=sys.stderr)
        for err in errors:
            print(f"  {err}", file=sys.stderr)
        sys.exit(1)
    print("Boundary lint passed.")


if __name__ == "__main__":
    main()
