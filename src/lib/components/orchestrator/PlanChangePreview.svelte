<script lang="ts">
  import { renderMarkdown } from '../../markdown';
  import {
    buildPlanChangePreview,
    markChangedText,
    type PlanChangePart
  } from '../../orchestratorPlanChange';
  import { statusChips } from '../../statusRefMount';
  import type { OrchPlanChange } from '../../types';
  import IssueLinkedText from '../IssueLinkedText.svelte';
  import { useFileThread } from './fileThread';

  interface Props {
    planMarkdown: string;
    change: OrchPlanChange;
    onMarkdownClick?: (e: MouseEvent) => void;
  }

  let { planMarkdown, change, onMarkdownClick }: Props = $props();

  const liveRefs = statusChips(useFileThread());

  const SIGNS = { add: '+', del: '−', eq: ' ', gap: ' ' };
  const CHANGE_LABELS = { add: 'Added', del: 'Removed' };

  const sections = $derived(
    buildPlanChangePreview(planMarkdown, change.edits).map((section) => ({
      heading: section.heading,
      parts: section.parts.map(renderPart)
    }))
  );

  function renderPart(part: PlanChangePart) {
    if (part.kind === 'prose') {
      const html = markChangedText(renderMarkdown(part.before), renderMarkdown(part.after));
      return {
        kind: 'prose' as const,
        sides: [
          { type: 'del' as const, label: 'Before', html: html.before },
          { type: 'add' as const, label: 'After', html: html.after }
        ].filter((side) => side.html)
      };
    }
    if (part.kind === 'table') {
      const columns = Math.max(
        part.header?.length ?? 0,
        ...part.rows.map((row) => row.cells.length)
      );
      return {
        kind: 'table' as const,
        header: part.header?.map((text) => renderMarkdown(text)) ?? null,
        rows: part.rows.map((row) => ({
          type: row.type,
          header: row.header,
          padding: columns - row.cells.length,
          cells: row.cells.map((cell) => ({
            html: renderMarkdown(cell.text),
            changed: cell.changed
          }))
        }))
      };
    }
    return part;
  }
</script>

{#snippet markdown(html: string, className: string)}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class={`md-content selectable ${className}`} onclick={onMarkdownClick} {@attach liveRefs}>
    {@html html}
  </div>
{/snippet}

<section class="change" aria-label="Proposed change">
  {#if change.summary}
    <p class="change-summary selectable"><IssueLinkedText text={change.summary} status /></p>
  {/if}

  {#each sections as section, i (i)}
    <div class="change-section">
      <h3 class="change-heading"><IssueLinkedText text={section.heading ?? 'Plan'} /></h3>
      {#if section.parts.length === 0}
        <p class="spacing-note">Only spacing changes here.</p>
      {/if}

      {#each section.parts as part, j (j)}
        <div class="part">
          {#if part.kind === 'prose'}
            {#each part.sides as side (side.type)}
              <div class="prose-side {side.type}" role="group" aria-label={side.label}>
                <span class="sign" aria-hidden="true">{SIGNS[side.type]}</span>
                {@render markdown(side.html, 'prose')}
              </div>
            {/each}
          {:else if part.kind === 'table'}
            <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
            <div
              class="scroll"
              tabindex="0"
              role="group"
              aria-label="Changed table rows, scrolls horizontally"
            >
              <table aria-label="Changed table rows">
                {#if part.header}
                  <thead>
                    <tr>
                      <th class="sign" scope="col"><span class="sr-only">Change</span></th>
                      {#each part.header as html, c (c)}
                        <th scope="col">{@render markdown(html, 'cell')}</th>
                      {/each}
                    </tr>
                  </thead>
                {/if}
                <tbody>
                  {#each part.rows as row, r (r)}
                    <tr class={row.type}>
                      <td class="sign">
                        <span aria-hidden="true">{SIGNS[row.type]}</span>
                        <span class="sr-only">{CHANGE_LABELS[row.type]}</span>
                      </td>
                      {#each row.cells as cell, c (c)}
                        <svelte:element this={row.header ? 'th' : 'td'} class:changed={cell.changed}>
                          {@render markdown(cell.html, 'cell')}
                        </svelte:element>
                      {/each}
                      {#each { length: row.padding } as _, c (c)}
                        <td></td>
                      {/each}
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
          {:else}
            <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
            <div
              class="scroll"
              tabindex="0"
              role="group"
              aria-label="Changed code lines, scrolls horizontally"
            >
              <div class="code-lines">
                {#each part.lines as line, l (l)}
                  <div class="code-line {line.type}">
                    <span class="sign" aria-hidden="true">{SIGNS[line.type]}</span>
                    {#if line.type === 'add' || line.type === 'del'}
                      <span class="sr-only">{CHANGE_LABELS[line.type]}</span>
                    {/if}
                    {#if line.type === 'gap'}
                      <span class="code-gap" aria-hidden="true">⋯</span>
                      <span class="sr-only">Unchanged lines hidden</span>
                    {:else}
                      <span class="code-text selectable">{line.text}</span>
                    {/if}
                  </div>
                {/each}
              </div>
            </div>
          {/if}
        </div>
      {/each}
    </div>
  {/each}
</section>

<style>
  .change {
    margin-top: 14px;
    padding: 10px 12px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
  }

  .change-summary {
    margin: 0;
    color: var(--text-primary);
    font-size: var(--text-sm);
    line-height: 1.55;
  }

  .change-summary + .change-section,
  .change-section + .change-section {
    margin-top: 12px;
  }

  .change-heading {
    margin: 0 0 6px;
    color: var(--text-secondary);
    font-size: var(--text-xs);
    font-weight: 600;
  }

  .spacing-note {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .part {
    overflow: hidden;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
  }

  .part + .part {
    margin-top: 6px;
  }

  .prose-side {
    display: grid;
    grid-template-columns: 22px minmax(0, 1fr);
    padding: 6px 10px 6px 0;
  }

  .prose-side + .prose-side {
    border-top: 1px solid var(--border-subtle);
  }

  .prose-side.del,
  tr.del,
  .code-line.del {
    background: var(--diff-del-bg);
  }

  .prose-side.add,
  tr.add,
  .code-line.add {
    background: var(--diff-add-bg);
  }

  .sign {
    color: var(--text-muted);
    font-family: var(--font-mono);
    text-align: center;
    user-select: none;
  }

  .del .sign {
    color: var(--diff-del-sign);
  }

  .add .sign {
    color: var(--diff-add-sign);
  }

  .prose {
    color: var(--text-primary);
    font-size: var(--text-sm);
    line-height: 1.5;
  }

  .prose :global(h1),
  .prose :global(h2),
  .prose :global(h3),
  .prose :global(h4),
  .prose :global(h5),
  .prose :global(h6) {
    margin: 6px 0 4px;
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .prose :global(ul),
  .prose :global(ol) {
    margin: 0 0 6px;
    padding-left: 18px;
  }

  .prose > :global(:first-child) {
    margin-top: 0;
  }

  .prose > :global(:last-child) {
    margin-bottom: 0;
  }

  .prose :global(mark.chg) {
    border-radius: 2px;
    color: inherit;
  }

  .del :global(:is(mark.chg, .status-ref-changed)) {
    background: var(--diff-del-word-bg);
  }

  .add :global(:is(mark.chg, .status-ref-changed)) {
    background: var(--diff-add-word-bg);
  }

  .scroll {
    position: relative;
    overflow-x: auto;
    background: var(--diff-bg);
  }

  .scroll:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
  }

  table {
    width: 100%;
    border-collapse: collapse;
    color: var(--text-primary);
    font-size: var(--text-xs);
    line-height: 1.5;
  }

  th,
  tbody :global(th),
  tbody :global(td) {
    padding: 5px 8px;
    text-align: left;
    vertical-align: top;
  }

  th,
  tbody :global(th) {
    font-weight: 600;
  }

  thead tr {
    background: var(--diff-header-bg);
  }

  tbody tr {
    border-top: 1px solid var(--border-subtle);
  }

  thead th.sign,
  tbody td.sign {
    width: 22px;
    padding: 5px 0;
    text-align: center;
  }

  tr.del :global(.changed) {
    background: color-mix(in srgb, var(--diff-del-word-bg) 45%, transparent);
  }

  tr.add :global(.changed) {
    background: color-mix(in srgb, var(--diff-add-word-bg) 45%, transparent);
  }

  .md-content.cell {
    min-width: 72px;
    overflow-wrap: break-word;
  }

  .cell :global(p) {
    margin: 0;
  }

  .code-lines {
    width: max-content;
    min-width: 100%;
    padding: 4px 0;
    color: var(--diff-code-color);
    font-family: var(--font-mono);
    font-size: 11.5px;
    line-height: 1.55;
    tab-size: 2;
  }

  .code-line {
    position: relative;
    display: flex;
    min-height: 1.55em;
    padding-right: 10px;
  }

  .code-line .sign {
    flex: 0 0 22px;
    white-space: pre;
  }

  .code-text {
    white-space: pre;
  }

  .code-gap {
    color: var(--text-muted);
    user-select: none;
  }
</style>
