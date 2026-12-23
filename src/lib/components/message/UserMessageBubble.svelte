<script lang="ts">
  import { Check, Quote, Ticket } from 'lucide-svelte';
  import {
    extractLinearPreviewFromContextItem,
    issueCode,
    issueToPreviewData,
    tokenizeComposerRichText,
    type LinearIssuePreviewData
  } from '../../linearMentions';
  import { parseFormattedQuestionAnswers } from '../../questionOptions';
  import LinearIssueHoverPreview from '../LinearIssueHoverPreview.svelte';
  import { store } from '../../stores/app.svelte';
  import type { AttachedContextItem } from '../../types';
  import { stripStatusRefs } from '../../markdownInline';

  interface Props {
    content: string;
    contextItems?: AttachedContextItem[];
  }

  let { content, contextItems = [] }: Props = $props();

  const parsedQaAnswers = $derived(parseFormattedQuestionAnswers(content));
  const linearPreviews = $derived.by(() => {
    const map = new Map<string, LinearIssuePreviewData>();
    for (const item of contextItems) {
      if (item.kind !== 'linear') continue;
      const preview = extractLinearPreviewFromContextItem(item);
      if (preview.code) map.set(preview.code, preview);
    }
    for (const issue of store.linearIssues) {
      const code = issueCode(issue);
      if (code && !map.has(code)) {
        map.set(code, issueToPreviewData(issue));
      }
    }
    return map;
  });
  const segments = $derived(
    parsedQaAnswers ? [] : tokenizeComposerRichText(content, store.skills, linearPreviews)
  );

  function handleLinearTokenClick(
    e: MouseEvent,
    url: string | null,
    fallback: (e: MouseEvent) => void
  ) {
    if ((e.metaKey || e.ctrlKey) && url) {
      e.preventDefault();
      e.stopPropagation();
      store.openExternalUrl(url);
      return;
    }
    fallback(e);
  }

  function handleUserLinkClick(e: MouseEvent, url: string) {
    e.preventDefault();
    e.stopPropagation();
    store.openExternalUrl(url);
  }
</script>

{#if parsedQaAnswers}
  <div
    class="user-bubble qa-bubble selectable"
    class:single={parsedQaAnswers.length === 1}
    role="list"
    aria-label="Submitted answers"
  >
    {#each parsedQaAnswers as item (item.index)}
      <div class="qa-item" role="listitem">
        <div class="qa-question">
          {#if parsedQaAnswers.length > 1}
            <span class="qa-num" aria-hidden="true">{item.index}</span>
          {/if}
          <span class="qa-question-text">{stripStatusRefs(item.question)}</span>
        </div>
        <div class="qa-answer">
          <Check size={13} class="qa-check" aria-hidden="true" />
          <span class="qa-answer-text">{stripStatusRefs(item.answer)}</span>
        </div>
      </div>
    {/each}
  </div>
{:else}
  <div class="user-bubble selectable">{#each segments as seg}{#if seg.skill}<span
        class="skill-token"
        title={seg.skill.description || `Skill: /${seg.skill.name}`}
      >{seg.text}</span>{:else if seg.linear}{@const linear = seg.linear}<LinearIssueHoverPreview preview={linear}>{#snippet trigger(props)}<button
          type="button"
          class="linear-mention-token"
          aria-label={`Preview Linear issue ${linear.code}: ${linear.title}`}
          aria-expanded={props.open}
          onmouseenter={props.onmouseenter}
          onmouseleave={props.onmouseleave}
          onfocus={props.onfocus}
          onblur={props.onblur}
          onclick={(e) => handleLinearTokenClick(e, linear.url, props.onclick)}
        ><Ticket size={11} aria-hidden="true" /><span>{seg.text}</span></button>{/snippet}</LinearIssueHoverPreview>{:else if seg.quote}<span class="inline-quote-token"><Quote size={11} class="inline-quote-icon" aria-hidden="true" /><span>{seg.quote}</span></span>{:else if seg.link}{@const href = seg.link}<a
        {href}
        class="user-link"
        target="_blank"
        rel="noopener noreferrer"
        onclick={(e) => handleUserLinkClick(e, href)}
      >{seg.text}</a>{:else}{seg.text}{/if}{/each}</div>
{/if}

<style>
  .user-bubble {
    background: var(--user-bubble-bg);
    border: none;
    color: var(--text-primary);
    padding: 7px 12px;
    border-radius: 12px;
    font-size: 14px;
    line-height: 1.5;
    white-space: pre-wrap;
    word-break: break-word;
    overflow-wrap: anywhere;
    max-width: 100%;
  }

  .user-bubble.qa-bubble {
    white-space: normal;
    padding: 10px 14px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .qa-item {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .qa-item + .qa-item {
    padding-top: 10px;
    border-top: 1px solid var(--border-subtle);
  }

  .qa-question {
    display: flex;
    align-items: flex-start;
    gap: 7px;
    font-size: 12px;
    line-height: 1.4;
    color: var(--text-secondary);
  }

  .qa-num {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 17px;
    height: 17px;
    padding: 0 4px;
    margin-top: 1px;
    border-radius: 4px;
    background: var(--bg-surface-hover);
    color: var(--text-muted);
    font-size: 10.5px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    flex-shrink: 0;
  }

  .qa-question-text {
    word-break: break-word;
    overflow-wrap: anywhere;
  }

  .qa-answer {
    display: flex;
    align-items: flex-start;
    gap: 7px;
    padding-left: 24px;
    font-size: 13.5px;
    font-weight: 500;
    line-height: 1.45;
    color: var(--text-strong);
  }

  .user-bubble.qa-bubble.single .qa-answer {
    padding-left: 0;
  }

  .qa-answer :global(.qa-check) {
    color: var(--accent-text);
    flex-shrink: 0;
    margin-top: 3px;
  }

  .qa-answer-text {
    white-space: pre-wrap;
    word-break: break-word;
    overflow-wrap: anywhere;
  }

  .skill-token {
    color: var(--skill-blue);
    font-weight: 500;
  }

  .inline-quote-token {
    display: inline;
    padding: 1px 6px;
    border-radius: 5px;
    background: var(--bg-surface-hover);
    color: var(--text-secondary);
    font-size: 12.5px;
    line-height: 1.45;
    box-decoration-break: clone;
    -webkit-box-decoration-break: clone;
  }

  .inline-quote-token :global(.inline-quote-icon) {
    display: inline;
    vertical-align: -1.5px;
    margin-right: 4px;
    opacity: 0.7;
  }

  .linear-mention-token {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 0 6px;
    margin: 0 1px;
    border-radius: 6px;
    border: none;
    background: var(--accent-soft);
    color: var(--accent-text);
    font-family: var(--font-mono);
    font-size: 12.5px;
    font-weight: 600;
    line-height: 1.45;
    vertical-align: baseline;
    cursor: pointer;
    transition: filter var(--motion-fast, 120ms) var(--ease-out, cubic-bezier(0.2, 0.8, 0.2, 1));
  }

  .linear-mention-token:hover {
    filter: brightness(1.1);
  }

  .linear-mention-token:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .user-link {
    color: var(--accent-text);
    text-decoration: underline;
    text-decoration-color: color-mix(in srgb, var(--accent-text) 55%, transparent);
    text-underline-offset: 2px;
    border-radius: 3px;
  }

  .user-link:hover {
    text-decoration-color: var(--accent-text);
  }

  .user-link:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }
</style>
