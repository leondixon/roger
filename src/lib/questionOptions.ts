import { stripMarkdownForPlainText } from './markdown';

export interface ExtractedOption {
  label: string;
  recommended: boolean;
}

export interface ExtractedQuestion {
  id: string;
  question: string;
  description?: string;
  options: ExtractedOption[];
}

export interface QuestionAnswer {
  kind: 'preset' | 'other';
  optionIndex?: number;
  text: string;
}

export interface FormattedQuestionAnswerItem {
  index: number;
  question: string;
  answer: string;
}

export interface QuestionExtractionResult {
  questions: ExtractedQuestion[];
  remainingMarkdown: string;
}

// Explicit questions or direct prompts asking the user to choose among options.
// Avoid matching bare nouns like "option", "approach", or "direction" in descriptive summaries.
const CHOICE_CUE_RE =
  /(?:(?:^|[.!?]\s+)(?:please\s+|you\s+can\s+|go\s+ahead\s+and\s+)?(?:choose|pick|select)\b|\b(?:which\s+(?:one|option|approach|direction|model|path|version|style|way)|what\s+would\s+you\s+like|how\s+would\s+you\s+like|would\s+you\s+like|do\s+you\s+want|want\s+me\s+to|should\s+(?:i|we)|how\s+should\s+(?:i|we)|reply\s+with|let\s+me\s+know\s+(?:which|what|if|how)|prefer\s+(?:to|one|which)|do\s+you\s+prefer|your\s+options|available\s+options|here\s+are\s+(?:your|the|a\s+few|two|three|\d+)\s+(?:options|approaches|directions|ways\s+to\s+proceed)|how\s+(?:to|would\s+you\s+like\s+to)\s+proceed|ready\s+to\s+proceed)\b|^(?:options|your\s+options|available\s+options|choices)\s*:?$)/i;

// Strict selection cue for a trailing line after a list: only claim the preceding list
// when the trailing line explicitly asks the user to choose/select among those options.
const TRAILING_SELECTION_CUE_RE =
  /(?:(?:^|[.!?]\s+)(?:(?:so,?\s+)?which\b(?!\s+(?:reminds?|means?)\b)(?:[^.!?]|\.(?=\S))*\?|(?:please\s+|you\s+can\s+|go\s+ahead\s+and\s+)?(?:choose|pick|select)\s+(?:one|an?\s+option|the\s+one|your|between|from|which)\b)|\blet\s+me\s+know\s+which\b|\bwhich\s+(?:one|option|options|approach|approaches|direction|model|path|version|style|way|of\s+these|of\s+the\s+above|do\s+you|would\s+you|should\s+(?:i|we)|did\s+you)\b|\b(?:(?:do|would)\s+you\s+prefer|prefer)\s+(?:one|option|approach|which|the\s+(?:first|second|third)|(?:\d+|[A-H])(?:\s*,\s*(?:\d+|[A-H]))*,?\s+or\s+(?:\d+|[A-H]))\b|\bwhat\s+(?:option|approach|direction|style|path|model|version)\s+(?:do\s+you|would\s+you|should\s+(?:i|we))\b|\breply\s+with\s+(?:a\s+number|the\s+number|the\s+letter|your\s+choice|one\s+of|\d+\b|[A-H](?=\s*(?:$|[.,!?;)]|\bor\b)))|\b(?:option|choice)\s+(?:\d+|[A-H])(?:\s*,\s*(?:or\s+)?|\s+or\s+)(?:option\s+|choice\s+)?(?:\d+|[A-H])\b|\b(?:\d+|[A-H])(?:\s*,\s*(?:\d+|[A-H]))*,?\s+or\s+(?:\d+|[A-H])\??$)/i;

// Action-offer/proceed prompts that can introduce question-phrased options in a single card
// (without loosening the strict trailing-question matcher).
const ACTION_OFFER_PROMPT_RE =
  /\b(?:would\s+you\s+like\s+(?:me\s+)?to|want\s+me\s+to|how\s+(?:would\s+you\s+like\s+to|should\s+(?:i|we))\s+proceed|one\s+of\s+these)\b/i;

const STANDALONE_BOLD_HEADING_RE = /^(?:\*\*(?:(?!\*\*).)+\*\*|__(?:(?!__).)+__)\s*:?$/;
const REPORT_NOUN_PHRASE =
  '(?:(?:key|main|remaining|open|known|other|current|minor|major|notable|additional|extra|found|discovered|detected|observed|related)\\s+)?' +
  '(?:gaps?|discrepanc(?:y|ies)|issues?|bugs?|findings?|notes?|caveats?|limitations?|risks?|problems?|errors?|failures?|warnings?|mismatches?|differences?|summary|results?|observations?|status|progress|todos?|follow-?ups?|action\\s+items?|next\\s+steps?|gotchas?|edge\\s+cases?|takeaways?|highlights?)' +
  '(?:\\s+(?:found|noted|discovered|detected|observed|seen|identified|remaining|left|to\\s+note|to\\s+know|to\\s+fix|to\\s+address|to\\s+review|to\\s+keep\\s+in\\s+mind|worth\\s+noting|so\\s+far))?';
const REPORT_SECTION_CUE_RE = new RegExp(
  [
    `^${REPORT_NOUN_PHRASE}(?:\\s*(?:\\/|&|,|\\band\\b)\\s*${REPORT_NOUN_PHRASE})*$`,
    `^(?:here(?:'s|\\s+is|\\s+are)\\s+)?what(?:'s|\\s+is|\\s+was|\\s+(?:i|we))?\\s+(?:changed|fixed|updated|added|removed|found|did|checked|noticed|saw|broken|missing|different|new)\\b`,
    `^(?:changes|fixes|updates)\\s+(?:made|applied)\\b`,
    `^(?:files?|tests?)\\s+(?:changed|modified|touched|added|updated|run|passing|failing)\\b`,
    `^(?:things|items)\\s+to\\s+(?:note|know|keep\\s+in\\s+mind|check|watch)\\b`,
    `^(?:here(?:'s|\\s+is|\\s+are)\\s+(?:a|the)\\s+)?(?:list|summary|breakdown|overview|recap)\\s+of\\s+(?:what|changes|findings|issues|bugs|gaps|discrepancies)\\b`
  ].join('|'),
  'i'
);

const OTHER_OPTION_RE = /^(?:other|something\s+else|custom)(?:\s*\([^)]*\)|\s*[:—-].*)?$/i;
const RECOMMENDED_RE = /\(\s*recommended\s*\)|\[\s*recommended\s*\]|(?:—|--|-|:)\s*recommended\b|\brecommended\b$/i;
const OPTION_INDEX_PREFIX_RE =
  /^(?:\[(?:\d+|[A-Ha-h])\]|\((?:\d+|[A-Ha-h])\)|(?:\d+|[A-Ha-h])[.)])(?:\s*[:.)\-—–])?\s+/;

const NUMBERED_ITEM_RE = /^([ \t]*)(\d+)[.)]\s+(.+)$/;
const LETTERED_ITEM_RE = /^([ \t]*)(\*\*)?([A-Ha-h])[.)](\*\*)?\s+(.+)$/;
const BRACKETED_ITEM_RE = /^([ \t]*)(\*\*)?\[(\d+|[A-Ha-h])\](?:[.):])?(\*\*)?\s+(.+)$/;
const BULLET_ITEM_RE = /^([ \t]*)[-*+]\s+(.+)$/;
const HEADING_RE = /^#{1,6}\s+(.+?)\s*#*$/;
const FENCE_RE = /^[ \t]*```/;
const OPEN_QUESTIONS_HEADING_RE =
  /^(?:open\s+questions|questions(?:\s+(?:to\s+(?:settle|answer|resolve|clarify|decide)|for\s+you))?|unresolved\s+questions|clarifying\s+questions)\s*:?$/i;

function getIndentWidth(ws: string): number {
  let w = 0;
  for (const ch of ws) w += ch === '\t' ? 2 : 1;
  return w;
}

function cleanInlineMarkdown(raw: string): string {
  return stripMarkdownForPlainText(raw).replace(/\s+/g, ' ').trim();
}

function stripQuestionPrefix(text: string): string {
  return text
    .replace(/^(?:Q\d+|\d+[.)])\s+/i, '')
    .trim();
}

function isQuestionPromptLine(rawLine: string): boolean {
  const trimmed = rawLine.trim();
  if (!trimmed) return false;
  const headingMatch = trimmed.match(HEADING_RE);
  const plain = cleanInlineMarkdown(headingMatch ? headingMatch[1] : trimmed);
  if (!plain || plain.length < 4 || plain.length > 260) return false;
  if (plain.endsWith('?')) return true;
  if (plain.endsWith(':') && CHOICE_CUE_RE.test(plain)) return true;
  if (CHOICE_CUE_RE.test(plain) && plain.length <= 140) return true;
  return false;
}

function isReportHeadingOrIntroLine(rawLine: string): boolean {
  const trimmed = rawLine.trim();
  if (!trimmed) return false;
  const headingMatch = trimmed.match(HEADING_RE);
  const plain = cleanInlineMarkdown(headingMatch ? headingMatch[1] : trimmed);
  const isHeadingOrIntro =
    Boolean(headingMatch) || STANDALONE_BOLD_HEADING_RE.test(trimmed) || plain.endsWith(':');
  if (!isHeadingOrIntro) return false;
  const normalized = plain.replace(/:\s*$/, '').trim();
  return REPORT_SECTION_CUE_RE.test(normalized);
}

function isTrailingSelectionPromptLine(rawLine: string): boolean {
  const trimmed = rawLine.trim();
  if (!trimmed) return false;
  const headingMatch = trimmed.match(HEADING_RE);
  const plain = cleanInlineMarkdown(headingMatch ? headingMatch[1] : trimmed);
  if (!plain || plain.length < 4 || plain.length > 260) return false;
  return TRAILING_SELECTION_CUE_RE.test(plain);
}

function isOptionIntroPromptLine(rawLine: string): boolean {
  if (isTrailingSelectionPromptLine(rawLine)) return true;
  const trimmed = rawLine.trim();
  if (!trimmed) return false;
  const headingMatch = trimmed.match(HEADING_RE);
  const plain = cleanInlineMarkdown(headingMatch ? headingMatch[1] : trimmed);
  if (!plain) return false;
  if (ACTION_OFFER_PROMPT_RE.test(plain)) return true;
  return plain.endsWith(':') && CHOICE_CUE_RE.test(plain);
}

function normalizeQuestionTitle(rawLine: string): string {
  const trimmed = rawLine.trim();
  const headingMatch = trimmed.match(HEADING_RE);
  const plain = cleanInlineMarkdown(headingMatch ? headingMatch[1] : trimmed);
  return stripQuestionPrefix(plain).replace(/:$/, '').trim();
}

function isOpenQuestionsHeading(rawLine: string): boolean {
  const trimmed = rawLine.trim();
  if (!trimmed) return false;
  const headingMatch = trimmed.match(HEADING_RE);
  const plain = cleanInlineMarkdown(headingMatch ? headingMatch[1] : trimmed);
  if (!plain || plain.length > 80) return false;
  return OPEN_QUESTIONS_HEADING_RE.test(plain);
}

const MAX_OPEN_QUESTION_LENGTH = 600;

function parseOpenQuestionBody(
  rawBody: string
): { question: string; description?: string } | null {
  const trimmed = rawBody.trim();
  if (!trimmed) return null;

  const boldDouble = trimmed.match(/^\*\*((?:(?!\*\*).)+\?)\*\*(?:\s+([\s\S]+))?$/);
  const boldUnder = !boldDouble ? trimmed.match(/^__((?:(?!__).)+\?)__(?:\s+([\s\S]+))?$/) : null;
  const boldMatch = boldDouble ?? boldUnder;
  if (boldMatch) {
    const question = normalizeQuestionTitle(boldMatch[1]);
    if (question.length < 4 || question.length > MAX_OPEN_QUESTION_LENGTH) return null;
    const description = boldMatch[2]?.trim();
    return description ? { question, description } : { question };
  }

  const plainMatch = trimmed.match(/^([^?\n]{4,700}\?(?:\*\*|__|\*|_)?)(?:\s+([\s\S]+))?$/);
  if (plainMatch && !plainMatch[1].includes('://')) {
    const question = normalizeQuestionTitle(plainMatch[1]);
    if (
      question.length < 4 ||
      question.length > MAX_OPEN_QUESTION_LENGTH ||
      !question.endsWith('?')
    ) {
      return null;
    }
    const description = plainMatch[2]?.trim();
    return description ? { question, description } : { question };
  }

  return null;
}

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

function parseOptionText(rawBody: string): ExtractedOption | null {
  const cleaned = stripOptionIndexPrefix(cleanInlineMarkdown(rawBody));
  if (!cleaned) return null;
  if (OTHER_OPTION_RE.test(cleaned)) return null;
  const recommended = RECOMMENDED_RE.test(cleaned);
  return { label: cleaned, recommended };
}

type ListKind = 'ordered' | 'lettered' | 'bracketed' | 'bullet';

interface ParsedItem {
  indent: number;
  kind: ListKind;
  body: string;
}

function matchListItem(line: string): ParsedItem | null {
  const num = line.match(NUMBERED_ITEM_RE);
  if (num) {
    return { indent: getIndentWidth(num[1]), kind: 'ordered', body: num[3] };
  }
  const letm = line.match(LETTERED_ITEM_RE);
  if (letm) {
    return { indent: getIndentWidth(letm[1]), kind: 'lettered', body: letm[5] };
  }
  const brk = line.match(BRACKETED_ITEM_RE);
  if (brk) {
    return { indent: getIndentWidth(brk[1]), kind: 'bracketed', body: brk[5] };
  }
  const bul = line.match(BULLET_ITEM_RE);
  if (bul) {
    return { indent: getIndentWidth(bul[1]), kind: 'bullet', body: bul[2] };
  }
  return null;
}

function markRangeRemoved(removed: Set<number>, start: number, endExclusive: number) {
  for (let idx = start; idx < endExclusive; idx += 1) {
    removed.add(idx);
  }
}

/**
 * Extracts interactive multiple-choice questions from an assistant markdown message
 * and returns the remaining markdown with the extracted question blocks stripped.
 * Designed for high precision: only returns questions when the assistant explicitly asks
 * a question or choice prompt paired with 2–8 selectable options.
 */
export function extractQuestionOptionsWithRemainder(markdown: string): QuestionExtractionResult {
  if (!markdown || !markdown.trim()) {
    return { questions: [], remainingMarkdown: markdown ?? '' };
  }

  const lines = markdown.replace(/\r\n/g, '\n').split('\n');
  const results: ExtractedQuestion[] = [];
  const removedLines = new Set<number>();

  let i = 0;
  let inFence = false;
  let lastNonEmptyLine: string | null = null;
  let lastNonEmptyLineIdx = -1;
  let openQuestionsHeadingIdx = -1;
  let openQuestionsExtracted = false;
  let openQuestionsHadUnextracted = false;

  const finalizeOpenQuestionsHeading = () => {
    if (
      openQuestionsHeadingIdx >= 0 &&
      openQuestionsExtracted &&
      !openQuestionsHadUnextracted
    ) {
      removedLines.add(openQuestionsHeadingIdx);
    }
    openQuestionsHeadingIdx = -1;
    openQuestionsExtracted = false;
    openQuestionsHadUnextracted = false;
  };

  while (i < lines.length) {
    const line = lines[i];
    const trimmed = line.trim();

    if (FENCE_RE.test(line)) {
      inFence = !inFence;
      finalizeOpenQuestionsHeading();
      lastNonEmptyLine = null;
      lastNonEmptyLineIdx = -1;
      i += 1;
      continue;
    }

    if (inFence) {
      i += 1;
      continue;
    }

    if (!trimmed) {
      i += 1;
      continue;
    }

    const firstItem = matchListItem(line);

    // Case 1: Numbered/lettered/bracketed top-level item that is itself a question with indented sub-options:
    //   1. **Which deployment model?**
    //      - Single-user (Recommended)
    //      - Multiplayer
    if (
      firstItem &&
      (firstItem.kind === 'ordered' ||
        firstItem.kind === 'lettered' ||
        firstItem.kind === 'bracketed')
    ) {
      const baseIndent = firstItem.indent;
      const topBodyPlain = cleanInlineMarkdown(firstItem.body);

      if (topBodyPlain.endsWith('?') || (topBodyPlain.endsWith(':') && CHOICE_CUE_RE.test(topBodyPlain))) {
        let j = i + 1;
        const subOptions: ExtractedOption[] = [];
        while (j < lines.length) {
          if (FENCE_RE.test(lines[j])) break;
          if (!lines[j].trim()) {
            let k = j + 1;
            while (k < lines.length && !lines[k].trim()) k += 1;
            if (k < lines.length && !FENCE_RE.test(lines[k])) {
              const nextSub = matchListItem(lines[k]);
              if (nextSub && nextSub.indent > baseIndent) {
                j = k;
                continue;
              }
            }
            break;
          }
          const sub = matchListItem(lines[j]);
          if (!sub || sub.indent <= baseIndent) break;
          const opt = parseOptionText(sub.body);
          if (opt) subOptions.push(opt);
          j += 1;
        }

        if (subOptions.length >= 2 && subOptions.length <= 8) {
          results.push({
            id: `q-${results.length + 1}`,
            question: normalizeQuestionTitle(topBodyPlain),
            options: subOptions
          });
          markRangeRemoved(removedLines, i, j);
          if (openQuestionsHeadingIdx >= 0) {
            openQuestionsExtracted = true;
          }
          lastNonEmptyLine = null;
          lastNonEmptyLineIdx = -1;
          i = j;
          continue;
        }
      }
    }

    // Case 2 & Case 3: A list block (ordered, lettered, bracketed, or bullet).
    // Check Open Questions (Case 3) before option-list matching (Case 2) whenever we are under an
    // "Open questions" heading or scanning a list of distinct questions (ordered, or bulleted
    // after a question intro prompt), so neither a preceding intro prompt nor a trailing line like
    // "Reply with your answers..." can squash separate open questions into options of one card.
    if (firstItem) {
      const baseIndent = firstItem.indent;
      const listKind = firstItem.kind;
      const inOpenSection = openQuestionsHeadingIdx >= 0;
      const hasPrecedingPrompt = Boolean(
        lastNonEmptyLine && lastNonEmptyLineIdx >= 0 && isQuestionPromptLine(lastNonEmptyLine)
      );
      const hasPrecedingReportHeadingOrIntro = Boolean(
        lastNonEmptyLine && lastNonEmptyLineIdx >= 0 && isReportHeadingOrIntroLine(lastNonEmptyLine)
      );
      const hasPrecedingOptionIntroPrompt = Boolean(
        hasPrecedingPrompt && lastNonEmptyLine && isOptionIntroPromptLine(lastNonEmptyLine)
      );

      // Case 3: Open questions list (each item is a question with optional prose/recommendation,
      // or a nested multiple-choice question within the same list) under an "Open questions" heading,
      // as an ordered list of 2+ questions, or as a bulleted list of 2+ questions after a non-selection prompt.
      if (
        inOpenSection ||
        ((listKind === 'ordered' || (listKind === 'bullet' && hasPrecedingPrompt)) &&
          !hasPrecedingOptionIntroPrompt)
      ) {
        const openItems: Array<{
          question: string;
          description?: string;
          options: ExtractedOption[];
        }> = [];
        let allItemsMatched = true;
        let k = i;

        while (k < lines.length) {
          if (FENCE_RE.test(lines[k])) break;
          if (!lines[k].trim()) {
            let peekIdx = k + 1;
            while (peekIdx < lines.length && !lines[peekIdx].trim()) peekIdx += 1;
            if (peekIdx < lines.length && !FENCE_RE.test(lines[peekIdx])) {
              const peekItem = matchListItem(lines[peekIdx]);
              if (peekItem && peekItem.indent === baseIndent && peekItem.kind === listKind) {
                k = peekIdx;
                continue;
              }
            }
            break;
          }

          const item = matchListItem(lines[k]);
          if (!item || item.indent !== baseIndent || item.kind !== listKind) break;

          const bodyParts: string[] = [item.body];
          const subOptions: ExtractedOption[] = [];
          const rawSubBullets: string[] = [];
          let m = k + 1;

          while (m < lines.length) {
            if (FENCE_RE.test(lines[m])) break;
            if (!lines[m].trim()) {
              let nextIdx = m + 1;
              while (nextIdx < lines.length && !lines[nextIdx].trim()) nextIdx += 1;
              if (nextIdx < lines.length && !FENCE_RE.test(lines[nextIdx])) {
                const nextSub = matchListItem(lines[nextIdx]);
                if (nextSub && nextSub.indent > baseIndent) {
                  m = nextIdx;
                  continue;
                }
              }
              break;
            }
            const sub = matchListItem(lines[m]);
            if (sub) {
              if (sub.indent <= baseIndent) break;
              rawSubBullets.push(sub.body.trim());
              const opt = parseOptionText(sub.body);
              if (opt) subOptions.push(opt);
              m += 1;
              continue;
            }
            const lineIndent = getIndentWidth(lines[m].match(/^[ \t]*/)?.[0] ?? '');
            if (lineIndent > baseIndent) {
              bodyParts.push(lines[m].trim());
              m += 1;
              continue;
            }
            break;
          }

          const parsed = parseOpenQuestionBody(bodyParts.join('\n'));
          if (parsed && subOptions.length >= 2 && subOptions.length <= 8) {
            openItems.push({
              question: parsed.question,
              ...(parsed.description ? { description: parsed.description } : {}),
              options: subOptions
            });
          } else if (parsed && subOptions.length === 0) {
            openItems.push({
              question: parsed.question,
              ...(parsed.description ? { description: parsed.description } : {}),
              options: []
            });
          } else if (parsed && rawSubBullets.length === 1) {
            const combinedDescription = [parsed.description, rawSubBullets[0]]
              .filter(Boolean)
              .join('\n\n');
            openItems.push({
              question: parsed.question,
              ...(combinedDescription ? { description: combinedDescription } : {}),
              options: []
            });
          } else {
            allItemsMatched = false;
            break;
          }
          k = m;
        }

        const minCount = inOpenSection ? 1 : 2;
        if (allItemsMatched && openItems.length >= minCount) {
          for (const item of openItems) {
            results.push({
              id: `q-${results.length + 1}`,
              question: item.question,
              ...(item.description ? { description: item.description } : {}),
              options: item.options
            });
          }
          markRangeRemoved(removedLines, i, k);
          if (inOpenSection) {
            openQuestionsExtracted = true;
          }
          lastNonEmptyLine = null;
          lastNonEmptyLineIdx = -1;
          i = k;
          continue;
        } else if (inOpenSection) {
          openQuestionsHadUnextracted = true;
        }
      }

      // Case 2: A list block (ordered, lettered, bracketed, or bullet) preceded or followed by a question prompt
      const rawOptions: string[] = [];
      let j = i;

      while (j < lines.length) {
        if (FENCE_RE.test(lines[j])) break;
        if (!lines[j].trim()) {
          let k = j + 1;
          while (k < lines.length && !lines[k].trim()) k += 1;
          if (k < lines.length && !FENCE_RE.test(lines[k])) {
            const peek = matchListItem(lines[k]);
            if (peek && peek.indent >= baseIndent && (peek.indent > baseIndent || peek.kind === listKind)) {
              j = k;
              continue;
            }
          }
          break;
        }

        const item = matchListItem(lines[j]);
        if (!item) break;
        if (item.indent > baseIndent) {
          // Skip nested sub-bullets belonging to the current option
          j += 1;
          continue;
        }
        if (item.indent < baseIndent || item.kind !== listKind) break;
        rawOptions.push(item.body);
        j += 1;
      }

      const parsedOptions = rawOptions
        .map(parseOptionText)
        .filter((o): o is ExtractedOption => o !== null);

      if (parsedOptions.length >= 2 && parsedOptions.length <= 8) {
        let questionTitle: string | null = null;
        let removeStart = i;
        let removeEnd = j;

        if (hasPrecedingPrompt && lastNonEmptyLine) {
          questionTitle = normalizeQuestionTitle(lastNonEmptyLine);
          removeStart = lastNonEmptyLineIdx;
          removeEnd = j;
        } else if (
          !inOpenSection &&
          !hasPrecedingReportHeadingOrIntro &&
          (listKind !== 'bullet' ||
            rawOptions.every((r) => OPTION_INDEX_PREFIX_RE.test(r.trim())))
        ) {
          // Check if a strict trailing selection prompt immediately follows this ordered/lettered/bracketed/indexed list
          let afterIdx = j;
          while (afterIdx < lines.length && !lines[afterIdx].trim()) afterIdx += 1;
          if (
            afterIdx < lines.length &&
            !FENCE_RE.test(lines[afterIdx]) &&
            !matchListItem(lines[afterIdx]) &&
            isTrailingSelectionPromptLine(lines[afterIdx])
          ) {
            // Ensure this is near the end of the message (at most 1 non-empty line after it)
            let trailingNonEmpty = 0;
            for (let t = afterIdx + 1; t < lines.length; t += 1) {
              if (lines[t].trim()) trailingNonEmpty += 1;
            }
            if (trailingNonEmpty <= 1) {
              questionTitle = normalizeQuestionTitle(lines[afterIdx]);
              removeStart = i;
              removeEnd = afterIdx + 1;
              j = afterIdx + 1;
            }
          }
        }

        if (questionTitle) {
          results.push({
            id: `q-${results.length + 1}`,
            question: questionTitle,
            options: parsedOptions
          });
          markRangeRemoved(removedLines, removeStart, removeEnd);
          lastNonEmptyLine = null;
          lastNonEmptyLineIdx = -1;
          i = j;
          continue;
        }
      }

      lastNonEmptyLine = null;
      lastNonEmptyLineIdx = -1;
      i = j;
      continue;
    }

    finalizeOpenQuestionsHeading();
    if (isOpenQuestionsHeading(trimmed)) {
      openQuestionsHeadingIdx = i;
      openQuestionsExtracted = false;
      openQuestionsHadUnextracted = false;
    }

    lastNonEmptyLine = trimmed;
    lastNonEmptyLineIdx = i;
    i += 1;
  }

  finalizeOpenQuestionsHeading();

  if (results.length === 0) {
    return { questions: [], remainingMarkdown: markdown };
  }

  const remainingMarkdown = lines
    .filter((_, idx) => !removedLines.has(idx))
    .join('\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();

  return { questions: results, remainingMarkdown };
}

/**
 * Extracts interactive multiple-choice questions from an assistant markdown message.
 * Designed for high precision: only returns questions when the assistant explicitly asks
 * a question or choice prompt paired with 2–8 selectable options.
 */
export function extractQuestionOptions(markdown: string): ExtractedQuestion[] {
  return extractQuestionOptionsWithRemainder(markdown).questions;
}

export function formatQuestionAnswers(
  questions: ExtractedQuestion[],
  answers: Record<string, QuestionAnswer>
): string {
  const answered = questions
    .map((q) => ({ q, a: answers[q.id] }))
    .filter(({ a }) => a && a.text.trim().length > 0);

  if (answered.length === 0) return '';

  return answered
    .map(({ q, a }, idx) => {
      const indentedAnswer = cleanAnswerText(a.text)
        .replace(/\r\n/g, '\n')
        .split('\n')
        .map((line) => line.trim())
        .filter(Boolean)
        .map((line) => `   ${line}`)
        .join('\n');
      return `${idx + 1}. ${q.question}\n${indentedAnswer}`;
    })
    .join('\n\n');
}

/**
 * Detects a multi-question reply formatted by `formatQuestionAnswers` so the UI can render
 * it as a structured Q&A summary instead of raw indented plain text.
 */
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
