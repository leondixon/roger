import {
  escapeHtml,
  holdSlot,
  restoreSlotHtml,
  restoreSlotText,
  stripSlotMarkers,
  type InlineSlot
} from './markdownInline';

export type SlackBlock = { kind: 'line' | 'quote' | 'list' | 'code'; src: string; joiner: string; html: string };

type Person = { id: string; name: string };
type Entry = { text: string; joiner?: string };

const FENCE_RE = /```([\s\S]+?)```(?!`)/g;
const QUOTE_RE = /^(?:>|&gt;) ?/;
const LIST_RE = /^ *(?:[-*•]|\d+\.) /;
const CODE_SPAN_RE = /(?<!`)`([^`\n]+)`(?!`)/g;
const TOKEN_RE = /<([^<>\n]*)>/g;
const LINK_HEAD_RE = /^(?:https?:\/\/|mailto:)[^\s\uFDD0\uFDD1]+$/i;
const BARE_URL_RE = /(?<![\p{L}\p{N}])https?:\/\/(?:(?!&lt;|&gt;)[^\s<>"`\uFDD0\uFDD1])+/giu;
const ENTITY_RE = /&(amp|lt|gt);/g;
const ENTITIES: Record<string, string> = { amp: '&', lt: '<', gt: '>' };
const WORD_RE = /[\p{Alphabetic}\p{N}_]/u;
const EMPHASIS_TAGS: Record<string, string> = { '*': 'b', _: 'i', '~': 's' };
const MARK_TAGS: Record<string, string> = {
  B: '*',
  STRONG: '*',
  I: '_',
  EM: '_',
  S: '~',
  STRIKE: '~',
  DEL: '~'
};
const BLOCK_TAGS = new Set(['DIV', 'P', 'PRE', 'LI', 'UL', 'OL', 'BLOCKQUOTE', 'H1', 'H2', 'H3', 'H4', 'H5', 'H6']);

const mounted = new WeakMap<Node, { src: string; joiner: string; previous: Node | null; html: string }>();

const decode = (text: string) => text.replace(ENTITY_RE, (_, name: string) => ENTITIES[name]);

function readPeople(mentions: unknown): Person[] {
  if (!Array.isArray(mentions)) return [];
  return mentions.filter(
    (m): m is Person => typeof m?.id === 'string' && typeof m.name === 'string' && m.name !== ''
  );
}

function renderToken(body: string, source: string, people: Person[]): string | null {
  const bar = body.indexOf('|');
  const head = bar === -1 ? body : body.slice(0, bar);
  const label = bar === -1 ? '' : body.slice(bar + 1);
  const atomic = `contenteditable="false" data-smk-src="${escapeHtml(source)}"`;
  const mention = (shown: string) =>
    `<span class="smk-mention" ${atomic}>${escapeHtml(decode(shown))}</span>`;

  if (/^!(?:here|channel|everyone)$/.test(head)) return mention(`@${head.slice(1)}`);
  if (/^@[A-Z0-9]+$/i.test(head)) {
    const id = head.slice(1);
    const name = label.replace(/^@/, '') || people.find((p) => p.id === id)?.name || id;
    return mention(`@${name}`);
  }
  if (/^#[A-Z0-9]+$/i.test(head)) return mention(`#${label.replace(/^#/, '') || head.slice(1)}`);
  // why: editing a line escapes literal `<`, so a group ping left as text would stop notifying.
  if (head.startsWith('!subteam^')) return mention(`@${label.replace(/^@/, '') || head.slice(9)}`);
  if (/^![a-z]+\^/.test(head)) return mention(label || head.slice(1));
  if (!LINK_HEAD_RE.test(head)) return null;
  const shown = label || head.replace(/^mailto:/i, '');
  return `<a href="${escapeHtml(decode(head))}" target="_blank" rel="noopener noreferrer" ${atomic}>${escapeHtml(decode(shown))}</a>`;
}

function trimUrl(url: string, before: string): string {
  const count = (ch: string) => url.split(ch).length - 1;
  for (;;) {
    const last = url.at(-1)!;
    const punctuation = /[.,;:!?'’”]/.test(last);
    const unbalanced =
      (last === ')' && count('(') < count(')')) ||
      (last === ']' && count('[') < count(']')) ||
      (last === '}' && count('{') < count('}'));
    const closesEmphasis = last in EMPHASIS_TAGS && before.includes(last);
    if (!punctuation && !unbalanced && !closesEmphasis) return url;
    url = url.slice(0, -1);
  }
}

function emphasize(text: string): string {
  const unclosed = new Set<string>();
  const canOpen = (at: number) => {
    const ch = text[at];
    const before = text[at - 1] ?? '';
    const after = text[at + 1] ?? ' ';
    return !WORD_RE.test(before) && before !== ch && after !== ch && !/\s/.test(after);
  };
  const canClose = (at: number) => {
    const ch = text[at];
    const before = text[at - 1];
    const after = text[at + 1] ?? '';
    return !/\s/.test(before) && before !== ch && after !== ch && !WORD_RE.test(after);
  };

  let out = '';
  let done = 0;
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (!Object.hasOwn(EMPHASIS_TAGS, ch) || unclosed.has(ch) || !canOpen(i)) continue;
    let end = text.indexOf(ch, i + 2);
    while (end !== -1 && !canClose(end)) end = text.indexOf(ch, end + 1);
    if (end === -1) {
      unclosed.add(ch);
      continue;
    }
    const tag = EMPHASIS_TAGS[ch];
    out += `${text.slice(done, i)}<${tag}>${emphasize(text.slice(i + 1, end))}</${tag}>`;
    done = end + 1;
    i = end;
  }
  return out + text.slice(done);
}

function renderInline(line: string, people: Person[]): string {
  const slots: InlineSlot[] = [];
  let text = stripSlotMarkers(line).replace(CODE_SPAN_RE, (source, code: string) =>
    holdSlot(slots, 'C', `<code>${escapeHtml(decode(code))}</code>`, source)
  );
  text = text.replace(TOKEN_RE, (token, body: string) => {
    const source = restoreSlotText(token, slots);
    const html = renderToken(body, source, people);
    return html === null ? token : holdSlot(slots, 'L', html, source);
  });

  if (people.length > 0) {
    // why: mirrors `restore_mentions` in the Slack backend, so the card shows exactly who gets pinged.
    const names = people
      .map((p) => p.name)
      .sort((a, b) => b.length - a.length)
      .map((name) => name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'));
    const pattern = new RegExp(
      `(?<!${WORD_RE.source})@(?:${names.join('|')})(?!${WORD_RE.source})`,
      'gu'
    );
    text = text.replace(pattern, (source) => {
      const attr = escapeHtml(source);
      const html = `<span class="smk-mention" contenteditable="false" data-smk-src="${attr}">${escapeHtml(decode(source))}</span>`;
      return holdSlot(slots, 'R', html, source);
    });
  }

  text = text.replace(BARE_URL_RE, (match, offset: number, whole: string) => {
    const url = trimUrl(match, whole.slice(0, offset));
    if (/^https?:\/*$/i.test(url)) return match;
    const shown = escapeHtml(decode(url));
    const html = `<a href="${shown}" target="_blank" rel="noopener noreferrer" contenteditable="false" data-smk-src="${escapeHtml(url)}">${shown}</a>`;
    return holdSlot(slots, 'L', html, url) + match.slice(url.length);
  });

  text = text.replace(ENTITY_RE, (entity) => holdSlot(slots, 'E', escapeHtml(decode(entity)), entity));
  let html = restoreSlotHtml(emphasize(escapeHtml(text)), slots);

  // why: without a text position beside them the caret cannot get past a code, link or mention.
  if (/^(?:<[bis]>)*<(?:a|span) /.test(html)) html = `\u200B${html}`;
  if (/<\/(?:code|a|span)>(?:<\/[bis]>)*$/.test(html)) html += '\u200B';
  return html || '<br>';
}

function renderLine(src: string, joiner: string, startsLine: boolean, people: Person[]): SlackBlock {
  const quote = startsLine ? QUOTE_RE.exec(src) : null;
  if (quote) return { kind: 'quote', src, joiner, html: renderInline(src.slice(quote[0].length), people) };
  const kind = startsLine && LIST_RE.test(src) ? 'list' : 'line';
  return { kind, src, joiner, html: renderInline(src, people) };
}

function renderCode(src: string, joiner: string, body: string): SlackBlock {
  const shown = stripSlotMarkers(decode(body.replace(/^\n/, '').replace(/\n$/, '')));
  // why: `pre-wrap` hides a final newline unless something follows it.
  const placeholder = shown === '' || shown.endsWith('\n') ? '<br>' : '';
  return { kind: 'code', src, joiner, html: escapeHtml(shown) + placeholder };
}

export function renderSlackBlocks(text: string, mentions?: unknown): SlackBlock[] {
  const people = readPeople(mentions);
  const blocks: SlackBlock[] = [];
  let cursor = 0;
  let joiner = '';

  const addLines = (segment: string, beforeFence: boolean) => {
    const afterFence = cursor > 0;
    if (afterFence && segment === (beforeFence ? '\n' : '')) {
      joiner = segment;
      return;
    }
    if (beforeFence && segment === '') {
      joiner = '';
      return;
    }
    const lead = afterFence && segment.startsWith('\n');
    const tail = beforeFence && segment.endsWith('\n');
    segment
      .slice(lead ? 1 : 0, tail ? -1 : undefined)
      .split('\n')
      .forEach((src, index) => {
        const lineJoiner = index > 0 || lead ? '\n' : '';
        blocks.push(renderLine(src, lineJoiner, !afterFence || lineJoiner === '\n', people));
      });
    joiner = tail ? '\n' : '';
  };

  for (const fence of text.matchAll(FENCE_RE)) {
    addLines(text.slice(cursor, fence.index), true);
    blocks.push(renderCode(fence[0], joiner, fence[1]));
    cursor = fence.index + fence[0].length;
  }
  addLines(text.slice(cursor), false);
  return blocks;
}

export function mountSlackMrkdwn(root: HTMLElement, text: string, mentions?: unknown): void {
  root.replaceChildren();
  let previous: Node | null = null;
  for (const block of renderSlackBlocks(text, mentions)) {
    const element = root.ownerDocument.createElement(block.kind === 'code' ? 'pre' : 'div');
    element.className =
      block.kind === 'code' ? 'smk-code' : block.kind === 'line' ? 'smk-line' : `smk-line smk-${block.kind}`;
    element.innerHTML = block.html;
    root.append(element);
    mounted.set(element, { src: block.src, joiner: block.joiner, previous, html: element.innerHTML });
    previous = element;
  }
}

const isElement = (node: Node): node is HTMLElement => node.nodeType === 1;
const isText = (node: Node): node is Text => node.nodeType === 3;
const isBlock = (node: Node): node is HTMLElement => isElement(node) && BLOCK_TAGS.has(node.tagName);
const typed = (node: Text) => stripSlotMarkers(node.data).replace(/\u200B/g, '').replace(/\u00a0/g, ' ');
const escapeTyped = (text: string) => text.replace(/&(?=(?:amp|lt|gt);)/g, '&amp;').replace(/</g, '&lt;');

function lastLeaf(nodes: ArrayLike<Node>): Node | null {
  for (let i = nodes.length - 1; i >= 0; i--) {
    const node = nodes[i];
    if (isText(node) && typed(node)) return node;
    if (!isElement(node)) continue;
    if (node.tagName === 'BR' || node.hasAttribute('data-smk-src')) return node;
    const leaf = lastLeaf(node.childNodes);
    if (leaf) return leaf;
  }
  return null;
}

function placeholderBreak(nodes: ArrayLike<Node>): Node | null {
  const leaf = lastLeaf(nodes);
  return leaf?.nodeName === 'BR' ? leaf : null;
}

const newLine = (out: string) => (out && !out.endsWith('\n') ? `${out}\n` : out);

function plainText(nodes: ArrayLike<Node>, skip: Node | null): string {
  let out = '';
  for (const node of Array.from(nodes)) {
    if (isText(node)) out += typed(node);
    else if (!isElement(node)) continue;
    else if (node.tagName === 'BR') out += node === skip ? '' : '\n';
    else {
      if (isBlock(node)) out = newLine(out);
      out += plainText(node.childNodes, skip);
    }
  }
  return out;
}

function marksOf(element: HTMLElement): string[] {
  const { fontWeight, fontStyle, textDecoration, textDecorationLine } = element.style;
  const marks = [
    MARK_TAGS[element.tagName],
    /^(?:bold|bolder|[6-9]00)$/.test(fontWeight) && '*',
    fontStyle === 'italic' && '_',
    `${textDecoration} ${textDecorationLine}`.includes('line-through') && '~'
  ];
  return [...new Set(marks.filter((mark): mark is string => !!mark))];
}

function wrapMark(text: string, mark: string): string {
  return text
    .split('\n')
    .map((line) => {
      const [, lead, body, tail] = /^(\s*)([\s\S]*?)(\s*)$/.exec(line)!;
      return body ? `${lead}${mark}${body}${mark}${tail}` : line;
    })
    .join('\n');
}

function inlineSource(
  nodes: Node[],
  active: string[],
  slots: InlineSlot[],
  skip: Node | null
): string {
  let out = '';
  for (let i = 0; i < nodes.length; i++) {
    const node = nodes[i];
    if (isText(node)) out += typed(node);
    if (!isElement(node)) continue;
    const source = node.getAttribute('data-smk-src');
    if (node.tagName === 'BR') {
      out += node === skip ? '' : '\n';
    } else if (source !== null) {
      out += holdSlot(slots, 'L', '', source);
    } else if (node.tagName === 'CODE') {
      out += plainText(node.childNodes, skip)
        .split('\n')
        .map((line) => (line ? `\`${line}\`` : ''))
        .join('\n');
    } else {
      if (isBlock(node)) out = newLine(out);
      const marks = marksOf(node);
      const children = Array.from(node.childNodes);
      // why: `*a**b*` is literal in Slack, so neighbours with the same style share one pair of markers.
      while (marks.length > 0) {
        const next = nodes[i + 1];
        if (!next || !isElement(next) || marksOf(next).join('') !== marks.join('')) break;
        children.push(...Array.from(next.childNodes));
        i++;
      }
      const added = marks.filter((mark) => !active.includes(mark));
      out += added.reduceRight(wrapMark, inlineSource(children, [...active, ...added], slots, skip));
    }
  }
  return out;
}

function lineSource(nodes: ArrayLike<Node>, quote: boolean): string {
  const slots: InlineSlot[] = [];
  const skip = placeholderBreak(nodes);
  let out = inlineSource(Array.from(nodes), [], slots, skip);
  if (!skip && out.endsWith('\n\n')) out = out.slice(0, -1);
  out = restoreSlotText(escapeTyped(out), slots);
  return quote ? out.replace(/^/gm, '> ') : out;
}

function codeSource(element: HTMLElement, original: string | undefined): string {
  const skip = placeholderBreak(element.childNodes);
  let body = plainText(element.childNodes, skip);
  if (!skip && body.endsWith('\n\n')) body = body.slice(0, -1);
  body = escapeTyped(body);
  const inline = original !== undefined && !original.startsWith('```\n');
  return inline && body ? `\`\`\`${body}\`\`\`` : `\`\`\`\n${body}\n\`\`\``;
}

function previousBlock(node: Node): Node | null {
  let previous = node.previousSibling;
  while (previous && !isElement(previous) && !(isText(previous) && typed(previous))) {
    previous = previous.previousSibling;
  }
  return previous;
}

function readBlock(element: HTMLElement, quoted: boolean, entries: Entry[]) {
  const known = mounted.get(element);
  const start = entries.length;
  const quote = quoted || element.tagName === 'BLOCKQUOTE' || element.classList.contains('smk-quote');

  if (known && element.innerHTML === known.html) {
    entries.push({ text: known.src });
  } else if (element.tagName === 'PRE' || element.classList.contains('smk-code')) {
    entries.push({ text: codeSource(element, known?.src) });
  } else if (Array.from(element.childNodes).some(isBlock)) {
    readNodes(element.childNodes, quote, entries);
  } else {
    entries.push({ text: lineSource(element.childNodes, quote) });
  }

  if (known && entries[start] && previousBlock(element) === known.previous) {
    entries[start].joiner = known.joiner;
  }
}

function readNodes(nodes: ArrayLike<Node>, quote: boolean, entries: Entry[]) {
  let run: Node[] = [];
  const flush = () => {
    entries.push({ text: lineSource(run, quote) });
    run = [];
  };
  for (const node of Array.from(nodes)) {
    if (isBlock(node)) {
      if (run.length > 0) flush();
      readBlock(node, quote, entries);
    } else if (node.nodeName === 'BR') {
      flush();
    } else if (isElement(node) || (isText(node) && typed(node))) {
      run.push(node);
    }
  }
  if (run.length > 0) flush();
}

export function readSlackMrkdwn(root: HTMLElement): string {
  const entries: Entry[] = [];
  readNodes(root.childNodes, false, entries);
  return entries.map(({ text, joiner = '\n' }, index) => (index === 0 ? text : joiner + text)).join('');
}
