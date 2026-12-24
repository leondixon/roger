export interface FormattedQuestionAnswerItem {
  index: number;
  question: string;
  answer: string;
}

const OPTION_INDEX_PREFIX_RE =
  /^(?:\[(?:\d+|[A-Ha-h])\]|\((?:\d+|[A-Ha-h])\)|(?:\d+|[A-Ha-h])[.)])(?:\s*[:.)\-—–])?\s+/;

function stripOptionIndexPrefix(text: string): string {
  return text.replace(OPTION_INDEX_PREFIX_RE, '').trim();
}

function stripRecommendedMarker(text: string): string {
  return text
    .replace(/^\s*(?:\(\s*recommended\s*\)|\[\s*recommended\s*\])\s*/i, '')
    .replace(/\s*(?:\(\s*recommended\s*\)|\[\s*recommended\s*\]|(?:—|--|-|:)\s*recommended)\s*$/i, '')
    .trim();
}

function cleanAnswerText(text: string): string {
  const stripped = stripRecommendedMarker(stripOptionIndexPrefix(text.trim()));
  return stripped || text.trim();
}

export function parseFormattedQuestionAnswers(
  content: string
): FormattedQuestionAnswerItem[] | null {
  const trimmed = content.replace(/\r\n/g, '\n').trim();
  if (!trimmed) return null;

  const blocks = trimmed.split(/\n{2,}/);
  if (blocks.length === 0) return null;

  const items: FormattedQuestionAnswerItem[] = [];
  for (let idx = 0; idx < blocks.length; idx += 1) {
    const lines = blocks[idx].split('\n');
    if (lines.length < 2) return null;
    const headerMatch = lines[0].match(/^(\d+)\.\s+(.+)$/);
    if (!headerMatch) return null;
    const num = Number.parseInt(headerMatch[1], 10);
    if (num !== idx + 1) return null;

    const answerLines: string[] = [];
    for (let j = 1; j < lines.length; j += 1) {
      const indentedMatch = lines[j].match(/^[ \t]{2,}(.+)$/);
      if (!indentedMatch) return null;
      answerLines.push(indentedMatch[1].trim());
    }
    const rawAnswer = answerLines.join('\n').trim();
    if (!rawAnswer) return null;

    items.push({
      index: num,
      question: headerMatch[2].trim(),
      answer: cleanAnswerText(rawAnswer)
    });
  }

  return items.length > 0 ? items : null;
}
