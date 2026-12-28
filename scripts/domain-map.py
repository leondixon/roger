#!/usr/bin/env python3
"""Checks the domain.md tree and builds it into a single-page drill-down map."""

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TEMPLATE = Path(__file__).resolve().parent / "domain-map.html"
PLACEHOLDER = "__DOMAIN_MAP_MODEL__"
# why: Roger silently truncates artifact content at 512_000 characters.
MAX_OUTPUT_CHARS = 500_000

LINK = re.compile(r"\[((?:[^\[\]]|\[[^\]]*\])*)\]\(([^)\s]+)\)")
HEADING = re.compile(r"^(#{1,6}) +(.*?)\s*$")
TICKED = re.compile(r"`([^`]+)`")
BRACES = re.compile(r"^([^{}]*)\{([^{}]*)\}([^{}]*)$")
WIRE_SHAPE = re.compile(r"^[a-z]+(?:[_:][a-z]+)+$")
DIRECTIONS = {"Produced": "produced", "Consumed": "consumed", "Internal": "internal"}


class Doc:
    def __init__(self, path, errors):
        self.path = path
        self.rel = path.relative_to(ROOT).as_posix()
        self.errors = errors
        self.lines = path.read_text(encoding="utf-8").splitlines()
        self.title = ""
        self.anchors = set()
        self.headings = []
        fenced = False
        for index, line in enumerate(self.lines):
            if line.startswith("```"):
                fenced = not fenced
            match = None if fenced else HEADING.match(line)
            if not match:
                continue
            level, text = len(match[1]), match[2]
            self.headings.append((index, level, text))
            self.anchors.add(anchor(text))
            if level == 1 and not self.title:
                self.title = text

    def error(self, message, index=0):
        self.errors.append(f"{self.rel}:{index + 1}: {message}")

    def section(self, level, name, within=None, required=True):
        start, stop = within or (0, len(self.lines))
        for position, (index, depth, text) in enumerate(self.headings):
            if not start <= index < stop or depth != level or text != name:
                continue
            end = next((i for i, d, _ in self.headings[position + 1 :] if d <= level), len(self.lines))
            return index + 1, min(end, stop)
        if required:
            self.error(f"missing heading `{'#' * level} {name}`", start)
        return None

    def subsections(self, level, span):
        found = []
        for index, depth, text in self.headings:
            if depth == level and span[0] <= index < span[1]:
                found.append((text, self.section(level, text, (index, span[1]))))
        return found

    def text(self, span):
        return "\n".join(self.lines[span[0] : span[1]]).strip() if span else ""

    def table(self, span, columns):
        rows = [
            (index, cells(self.lines[index]))
            for index in range(*span)
            if self.lines[index].startswith("|")
        ]
        if len(rows) < 3:
            self.error("expected a table with at least one row", span[0])
            return []
        for index, row in rows:
            if len(row) != columns:
                self.error(f"expected {columns} columns, found {len(row)}", index)
        return [(index, row) for index, row in rows[2:] if len(row) == columns]

    def intro(self):
        paragraph = []
        for line in self.lines[1:]:
            if line.startswith(("#", "Global maps:", "Part of ")):
                break
            if not line.strip() and paragraph:
                break
            if line.strip():
                paragraph.append(line.strip())
        return " ".join(paragraph)


def cells(line):
    return [cell.strip().replace("\\|", "|") for cell in re.split(r"(?<!\\)\|", line.strip())[1:-1]]


def anchor(heading):
    plain = LINK.sub(r"\1", heading).lower()
    return re.sub(r"[^\w\- ]", "", plain).replace(" ", "-")


def check_links(doc):
    fenced = False
    for index, line in enumerate(doc.lines):
        if line.startswith("```"):
            fenced = not fenced
        if fenced:
            continue
        for _, target in LINK.findall(TICKED.sub("", line)):
            if re.match(r"[a-z]+:", target):
                continue
            path, _, fragment = target.partition("#")
            resolved = (doc.path.parent / path).resolve() if path else doc.path
            if not resolved.exists():
                doc.error(f"broken link `{target}`", index)
            elif fragment and resolved.suffix == ".md" and fragment not in Doc(resolved, []).anchors:
                doc.error(f"broken anchor `{target}`", index)


def child_doc(doc, index, cell):
    """Returns the id, label, note and Doc of the domain.md that a table cell links to."""
    match = LINK.search(cell)
    if not match:
        doc.error("expected a link to a child domain.md", index)
        return None
    label, target = match[1].strip("*"), match[2]
    path = (doc.path.parent / target).resolve()
    if path.name != "domain.md" or path.parent.parent.name not in (doc.path.parent.name, "domains"):
        doc.error(f"`{target}` must be `<child>/domain.md`", index)
        return None
    if not path.exists():
        return None
    note = cell[match.end() :].strip().strip("*").strip("()")
    return path.parent.name, label, note, Doc(path, doc.errors)


def read_catalog(path, errors):
    doc = Doc(path, errors)
    catalog = []
    for bus, heading in (("server", "`ServerEvent` Catalog"), ("orch", "`OrchEvent` Catalog")):
        match = next((text for _, _, text in doc.headings if text.startswith(heading)), None)
        if not match:
            doc.error(f"missing {heading}")
            continue
        for index, row in doc.table(doc.section(2, match), 5):
            names = TICKED.findall(row[0])
            if not names:
                doc.error("catalog row has no backticked wire name", index)
            for name in names:
                catalog.append(
                    {
                        "name": name,
                        "bus": bus,
                        "detail": row[1],
                        "producers": row[2],
                        "consumers": row[3],
                        "payload": row[4],
                    }
                )
    return doc, catalog


def expand(token):
    match = BRACES.match(token)
    if not match:
        return [token]
    return [f"{match[1]}{part.strip()}{match[3]}" for part in match[2].split(",")]


def wire_names(doc, index, row, known):
    found = []
    checked = re.search(r"(?<!<)\b(ServerEvent|OrchEvent)\b", row[1])
    for token in TICKED.findall(row[0]):
        for name in expand(token):
            if name.endswith(":*"):
                matches = sorted(n for n in known if n.startswith(name[:-1]))
            else:
                matches = [name] if name in known else []
            if not matches and checked and WIRE_SHAPE.match(name):
                doc.error(f"`{name}` is not in the event catalog in docs/event.md", index)
            found.extend(matches)
    return list(dict.fromkeys(found))


def read_events(doc, known):
    events = []
    span = doc.section(2, "Events")
    if not span:
        return events
    for heading, sub in doc.subsections(3, span):
        direction = DIRECTIONS.get(heading.split()[0])
        if not direction:
            doc.error(f"event heading `{heading}` must start with {', '.join(DIRECTIONS)}", sub[0] - 1)
            continue
        for index, row in doc.table(sub, 4):
            events.append(
                {
                    "direction": direction,
                    "event": row[0],
                    "names": wire_names(doc, index, row, known),
                    "transport": row[1],
                    "flow": row[2],
                    "payload": row[3],
                }
            )
    return events


def read_edges(doc, span, prefix, ids):
    edges = []
    for index, row in doc.table(span, 3):
        two_way = "<->" in row[0]
        sides = re.split(r"<->|->", row[0])
        if len(sides) != 2:
            doc.error("expected `from` -> `to`", index)
            continue
        ends = []
        for side in sides:
            names = [name if "/" in name or not prefix else f"{prefix}/{name}" for name in TICKED.findall(side)]
            for name in names:
                if name not in ids:
                    doc.error(f"unknown wiring id `{name}`", index)
            if not names:
                doc.error("wiring side names no backticked id", index)
            ends.append(names)
        for source in ends[0]:
            for target in ends[1]:
                if source in ids and target in ids:
                    edges.append(
                        {"from": source, "to": target, "twoWay": two_way, "contract": row[1], "purpose": row[2]}
                    )
    return edges


def read_model():
    errors = []
    root = Doc(ROOT / "docs" / "domain.md", errors)
    event_doc, catalog = read_catalog(ROOT / "docs" / "event.md", errors)
    known = {entry["name"] for entry in catalog}
    visited = [root, event_doc]
    ids = set()
    domains = []
    pending = []

    span = root.section(2, "Domains")
    for index, row in root.table(span, 5) if span else []:
        child = child_doc(root, index, row[1])
        if not child:
            continue
        domain_id, _, _, doc = child
        visited.append(doc)
        ids.add(domain_id)
        subdomains = []
        sub_span = doc.section(2, "Sub-Domains")
        for sub_index, sub_row in doc.table(sub_span, 2) if sub_span else []:
            sub = child_doc(doc, sub_index, sub_row[0])
            if not sub:
                continue
            slug, label, note, sub_doc = sub
            visited.append(sub_doc)
            sub_id = f"{domain_id}/{slug}"
            ids.add(sub_id)
            subdomains.append(
                {
                    "id": sub_id,
                    "title": label,
                    "note": note,
                    "summary": sub_row[1],
                    "doc": sub_doc.rel,
                    "paths": sub_doc.text(sub_doc.section(2, "Owning Paths")),
                    "types": sub_doc.text(sub_doc.section(2, "Core Types")),
                    "events": read_events(sub_doc, known),
                }
            )
        domain = {
            "id": domain_id,
            "title": row[0].strip("*"),
            "summary": row[3],
            "doc": doc.rel,
            "paths": row[2],
            "state": row[4],
            "subdomains": subdomains,
        }
        domains.append(domain)
        pending.append((domain, doc))

    for domain, doc in pending:
        wiring = doc.section(2, "Sub-Domain Wiring")
        links = doc.section(3, "Links", wiring) if wiring else None
        domain["wiring"] = read_edges(doc, links, domain["id"], ids) if links else []
        domain["notes"] = doc.text((wiring[0], links[0] - 1)) if links else ""

    seams_span = root.section(2, "Cross-Domain Dependencies & Seams")
    seams = read_edges(root, seams_span, "", ids) if seams_span else []

    reached = {doc.path for doc in visited}
    for path in sorted((ROOT / "docs" / "domains").rglob("*.md")):
        if path.resolve() not in reached:
            errors.append(f"{path.relative_to(ROOT).as_posix()}:1: not linked from docs/domain.md")

    agents = ROOT / "AGENTS.md"
    for doc in visited + ([Doc(agents, errors)] if agents.exists() else []):
        check_links(doc)

    model = {
        "title": root.title,
        "summary": root.intro(),
        "commit": head_commit(),
        "domains": domains,
        "seams": seams,
        "catalog": catalog,
    }
    return model, list(dict.fromkeys(errors))


DECLARATION = re.compile(
    r"^(\s*)(?:pub(?:\([^)]*\))?\s+)?(?:(?:default|async|unsafe|const(?=\s+(?:async\s+|unsafe\s+)?fn))\s+)*"
    r"(fn|struct|enum|trait|type|const|static|union)\s+([A-Za-z_]\w*)"
)
OWNER = re.compile(r"^(?:pub(?:\([^)]*\))?\s+)?(?:unsafe\s+)?(?:impl|trait)\b(.*)")
MAX_SNIPPET_LINES = 8
MAX_SNIPPETS_PER_EDGE = 5


class Source:
    def __init__(self):
        self.files = {}
        self.names = {}
        self.modules = {}
        for path in sorted((ROOT / "crates").glob("*/src/**/*.rs")):
            if "tests" in path.relative_to(ROOT).parts or path.name == "tests.rs":
                continue
            rel = path.relative_to(ROOT).as_posix()
            lines = path.read_text(encoding="utf-8").splitlines()
            self.files[rel] = lines
            module = path.parent.name if path.name == "mod.rs" else path.stem
            self.modules.setdefault(module, []).append(rel)
            owner = ""
            for index, line in enumerate(lines):
                if line == "#[cfg(test)]" and "".join(lines[index + 1 : index + 2]).startswith(("mod ", "pub mod ")):
                    break
                header = OWNER.match(line)
                if header:
                    subject = re.sub(r"<[^<>]*(?:<[^<>]*>[^<>]*)*>", "", header[1])
                    subject = subject.split(" for ")[-1].split(" where ")[0].strip(" {:")
                    owner = re.split(r"[:\s]+", subject)[-1] if subject else ""
                elif line.startswith("}"):
                    owner = ""
                match = DECLARATION.match(line)
                if match:
                    self.names.setdefault(match[3], []).append(
                        (rel, index, match[2], owner if match[1] else "")
                    )

    def declaration(self, rel, start, kind):
        kept = []
        depth = 0
        cut = False
        for line in self.files[rel][start:]:
            stripped = line.strip()
            if stripped.startswith(("//", "#[")):
                continue
            if len(kept) < MAX_SNIPPET_LINES:
                kept.append(line)
            else:
                cut = True
            depth += line.count("{") - line.count("}")
            if kind == "fn" and ("{" in line or stripped.endswith(";")):
                kept[-1] = kept[-1].split("{")[0].rstrip()
                break
            if depth <= 0 and (stripped.endswith((";", "}"))):
                break
        indent = len(kept[0]) - len(kept[0].lstrip())
        kept = [line[indent:] for line in kept]
        if cut:
            kept += ["    …"] if kind == "fn" else ["    …", "}"]
        return "\n".join(line for line in kept if line.strip())

    def module_outline(self, rel):
        found = []
        for line in self.files[rel]:
            if line.startswith(("pub fn ", "pub async fn ", "pub(crate) fn ", "pub(crate) async fn ",
                                "pub struct ", "pub enum ", "pub trait ", "pub(super) fn ", "pub(super) async fn ")):
                found.append(line.split("{")[0].rstrip(" (;"))
        if not found:
            return ""
        more = ["…"] if len(found) > MAX_SNIPPET_LINES else []
        return "\n".join(found[:MAX_SNIPPET_LINES] + more)

    def find(self, token, scopes):
        token = re.sub(r"<.*>|\(.*\)|!$", "", token).removesuffix("::*")
        if not re.fullmatch(r"(?:[A-Za-z_][\w.]*::)*[A-Za-z_]\w*", token):
            return None
        *qualifiers, name = token.split("::")
        qualifier = qualifiers[-1].removesuffix(".rs") if qualifiers else ""

        def rank(rel):
            return max((weight for prefix, weight in scopes if rel.startswith(prefix)), default=0)

        def best(candidates, path_of):
            if not candidates:
                return None
            ranked = sorted(candidates, key=lambda c: -rank(path_of(c)))
            tied = [c for c in ranked if rank(path_of(c)) == rank(path_of(ranked[0]))]
            return None if rank(path_of(ranked[0])) == 0 and len(tied) > 1 else ranked[0]

        declarations = self.names.get(name, [])
        if qualifier:
            declarations = [
                d for d in declarations
                if d[3] == qualifier or f"/{qualifier}.rs" in d[0] or f"/{qualifier}/" in d[0]
            ]
        types = [d for d in declarations if d[2] != "fn" and not d[3]]
        if name[0].isupper() and types:
            declarations = types
        found = best(declarations, lambda d: d[0])
        module = best(self.modules.get(name, []), lambda rel: rel) if name not in ("lib", "main", "mod") else None
        if module and (not found or found[2] == "fn" and not qualifier and rank(module) >= rank(found[0])):
            code = self.module_outline(module)
            return {"path": module, "line": 1, "code": code} if code else None
        if found:
            rel, index, kind, _ = found
            return {"path": rel, "line": index + 1, "code": self.declaration(rel, index, kind)}
        return self.find(qualifier, scopes) if qualifier else None


def attach_code(model):
    source = Source()
    paths = {}
    for domain in model["domains"]:
        paths[domain["id"]] = [(prefix, 2) for prefix in path_prefixes(domain["paths"])]
    snippets = {}
    edges = model["seams"] + [edge for domain in model["domains"] for edge in domain["wiring"]]
    for edge in edges:
        target = paths[edge["to"].split("/")[0]]
        origin = [(prefix, 1) for prefix, _ in paths[edge["from"].split("/")[0]]]
        keys = []
        for ticked in TICKED.findall(edge["contract"]):
            for token in expand(ticked):
                snippet = source.find(token, target + origin)
                if not snippet or "$(" in snippet["code"]:
                    continue
                key = f"{snippet['path']}:{snippet['line']}"
                snippets[key] = snippet
                if key not in keys:
                    keys.append(key)
        edge["code"] = keys[:MAX_SNIPPETS_PER_EDGE]
    used = {key for edge in edges for key in edge["code"]}
    model["snippets"] = {key: value for key, value in snippets.items() if key in used}


def path_prefixes(cell):
    prefixes = []
    for token in TICKED.findall(cell):
        prefix = token.split("{")[0]
        if prefix.startswith("crates/"):
            prefixes.append(prefix)
    return prefixes


def head_commit():
    result = subprocess.run(
        ["git", "-C", str(ROOT), "rev-parse", "--short", "HEAD"], capture_output=True, text=True
    )
    return result.stdout.strip() or "unknown"


def render(model):
    template = TEMPLATE.read_text(encoding="utf-8")
    if template.count(PLACEHOLDER) != 1:
        sys.exit(f"{TEMPLATE.name} must contain {PLACEHOLDER} exactly once")
    data = json.dumps(model, ensure_ascii=False, separators=(",", ":")).replace("</", "<\\/")
    html = template.replace(PLACEHOLDER, data)
    if len(html) > MAX_OUTPUT_CHARS:
        sys.exit(f"map is {len(html)} characters, over the {MAX_OUTPUT_CHARS} artifact limit")
    return html


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--check", action="store_true", help="validate the docs")
    action.add_argument("--out", type=Path, help="write the map as one HTML file")
    action.add_argument("--json", action="store_true", help="print the parsed model")
    args = parser.parse_args()

    model, errors = read_model()
    if errors:
        print("\n".join(errors), file=sys.stderr)
        sys.exit(f"{len(errors)} problem(s) in the domain docs")
    if not args.check:
        attach_code(model)
    if args.json:
        print(json.dumps(model, ensure_ascii=False, indent=2))
        return
    subdomains = sum(len(domain["subdomains"]) for domain in model["domains"])
    events = sum(len(sub["events"]) for domain in model["domains"] for sub in domain["subdomains"])
    counts = (
        f"{len(model['domains'])} domains, {subdomains} sub-domains, {events} event rows, "
        f"{len(model['catalog'])} catalog events"
    )
    if args.out:
        args.out.write_text(render(model), encoding="utf-8")
        print(f"Wrote {args.out} ({counts}).")
    else:
        print(f"Domain map check passed: {counts}.")


if __name__ == "__main__":
    main()
