import os from 'node:os';

const IDENTIFIERS = [
  'claude', 'anthropic', 'sonnet', 'opus', 'haiku', 'fable',
  'gemini', 'helium', 'neon', 'carbon', 'hydrogen', 'antigravity', 'agy', 'google',
  'codex', 'gpt'
];
const SIGNATURES = ['co-authored-by', 'generated with', 'as an ai'];

const escapeRegex = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
const wholeWord = (word: string) => `(?<![A-Za-z0-9])${escapeRegex(word)}(?![A-Za-z0-9])`;

// Run folders can sit under "Application Support", whose space would otherwise end the match
// and leave the rest of the folder and branch name visible.
const PATH_TAIL = String.raw`(?:Application Support|[^\s'"\x60<>()\[\]{}$,;:|])*`;
const FILE_URL = String.raw`file:///(?=[\w.~%-])` + PATH_TAIL;
const HOME_PATH = escapeRegex(os.homedir()) + String.raw`(?![\w-])` + PATH_TAIL;
const TEMP_PATH = String.raw`(?<![\w.~}-])(?:/private)?(?:/var/folders|/tmp)/(?=[\w.-])` + PATH_TAIL;
const USERNAME = wholeWord(os.userInfo().username);
const HEX_ID = /(?<![A-Za-z0-9])(?:[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|[0-9a-f]{32,})(?![A-Za-z0-9])/gi;

export function scrubDiff(diff: string): string {
  return diff
    .replace(/\r\n?/g, '\n')
    .replace(/^index [0-9a-f]+(?:,[0-9a-f]+)*\.\.[0-9a-f]+(?: \d+)?(?:\n|$)/gm, '')
    .replace(new RegExp([FILE_URL, HOME_PATH, TEMP_PATH].join('|'), 'g'), '<path>')
    .replace(new RegExp(USERNAME, 'gi'), '<user>');
}

interface DiffLine {
  kind: 'added' | 'context';
  text: string;
  number: number;
}

/** File names count as added text: a model that creates `CLAUDE.md` has signed its work. */
function diffLines(diff: string): DiffLine[] {
  const lines: DiffLine[] = [];
  let inHeader = false;
  let fileLine = '';
  diff.split('\n').forEach((line, index) => {
    const push = (kind: DiffLine['kind'], text: string) => lines.push({ kind, text, number: index + 1 });
    if (line.startsWith('diff --git ')) {
      inHeader = true;
      fileLine = line;
    } else if (line.startsWith('@@')) {
      inHeader = false;
      push('context', line);
    } else if (inHeader) {
      if (line.startsWith('new file mode')) push('added', fileLine);
      else if (line.startsWith('rename to ') || line.startsWith('copy to ')) push('added', line);
      else if (line.startsWith('rename from ') || line.startsWith('copy from ')) push('context', line);
      else if (line.startsWith('--- ') && line !== '--- /dev/null') push('context', line.slice(4));
    } else if (line.startsWith('+')) {
      push('added', line.slice(1));
    } else if (line.startsWith(' ') || line.startsWith('-')) {
      push('context', line.slice(1));
    }
  });
  return lines;
}

/** Text that was already in the repo: context, removed lines and the paths of existing files. */
export function contextText(diff: string): string {
  return diffLines(diff)
    .filter((line) => line.kind === 'context')
    .map((line) => line.text)
    .join('\n');
}

export function findLeaks(scrubbedDiff: string, allowedText: string): string[] {
  const allowed = allowedText.toLowerCase();
  const leaks: string[] = [];

  for (const line of diffLines(scrubbedDiff)) {
    if (line.kind !== 'added') continue;
    const found: string[] = [];

    for (const word of IDENTIFIERS) {
      const pattern = new RegExp(wholeWord(word), 'i');
      if (pattern.test(line.text) && !pattern.test(allowedText)) found.push(word);
    }
    for (const signature of SIGNATURES) {
      if (new RegExp(wholeWord(signature), 'i').test(line.text)) found.push(signature);
    }
    for (const pattern of [USERNAME, FILE_URL, HOME_PATH, TEMP_PATH]) {
      const match = new RegExp(pattern, 'i').exec(line.text);
      if (match) found.push(match[0]);
    }
    for (const id of line.text.match(HEX_ID) ?? []) {
      if (!allowed.includes(id.toLowerCase())) found.push(id);
    }

    for (const term of new Set(found)) {
      leaks.push(`"${term}" on diff line ${line.number}: ${line.text.trim().slice(0, 160)}`);
    }
  }
  return leaks;
}
