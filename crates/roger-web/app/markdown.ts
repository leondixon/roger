import { el } from "./dom";

function renderInline(text: string): Node[] {
  const out: Node[] = [];
  const codeParts = text.split("`");
  for (let index = 0; index < codeParts.length; index++) {
    const part = codeParts[index];
    if (!part) continue;
    if (index % 2 === 1) {
      out.push(el("code", { text: part }));
      continue;
    }
    const boldParts = part.split("**");
    for (let bold = 0; bold < boldParts.length; bold++) {
      const piece = boldParts[bold];
      if (!piece) continue;
      if (bold % 2 === 1) {
        out.push(el("strong", { text: piece }));
      } else {
        out.push(document.createTextNode(piece));
      }
    }
  }
  return out;
}

function flushParagraph(lines: string[], out: Node[]): void {
  if (lines.length === 0) return;
  const text = lines.join("\n");
  lines.length = 0;
  out.push(el("p", null, ...renderInline(text)));
}

function flushList(items: string[], out: Node[]): void {
  if (items.length === 0) return;
  const rows = items.splice(0, items.length).map((item) => el("li", null, ...renderInline(item)));
  out.push(el("ul", null, ...rows));
}

export function renderMarkdown(source: string): HTMLDivElement {
  const out: Node[] = [];
  const paragraph: string[] = [];
  const list: string[] = [];
  let code: string[] | null = null;

  for (const line of source.split(/\r?\n/)) {
    if (line.trimStart().startsWith("```")) {
      if (code !== null) {
        out.push(el("pre", null, el("code", { text: code.join("\n") })));
        code = null;
      } else {
        flushParagraph(paragraph, out);
        flushList(list, out);
        code = [];
      }
      continue;
    }
    if (code !== null) {
      code.push(line);
      continue;
    }
    const trimmed = line.trim();
    if (!trimmed) {
      flushParagraph(paragraph, out);
      flushList(list, out);
      continue;
    }
    let hashes = 0;
    while (hashes < trimmed.length && trimmed[hashes] === "#") hashes++;
    if (hashes >= 1 && hashes <= 6 && trimmed[hashes] === " ") {
      flushParagraph(paragraph, out);
      flushList(list, out);
      const text = trimmed.slice(hashes).trim();
      out.push(el("h4", { className: `h${hashes}` }, ...renderInline(text)));
      continue;
    }
    const bullet = trimmed.startsWith("- ")
      ? trimmed.slice(2)
      : trimmed.startsWith("* ")
        ? trimmed.slice(2)
        : null;
    if (bullet !== null) {
      flushParagraph(paragraph, out);
      list.push(bullet);
      continue;
    }
    flushList(list, out);
    paragraph.push(line);
  }

  if (code !== null) {
    out.push(el("pre", null, el("code", { text: code.join("\n") })));
  }
  flushParagraph(paragraph, out);
  flushList(list, out);

  return el("div", { className: "md" }, ...out);
}
