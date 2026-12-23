<script lang="ts">
  import type { ParsedDiffFile } from '../diff';

  interface Props {
    file: ParsedDiffFile;
    compact?: boolean;
    /** Soft-wrap long lines; when false, long lines scroll horizontally instead of breaking mid-token. */
    wrapLines?: boolean;
  }

  let { file, compact = false, wrapLines = false }: Props = $props();
</script>

<div class="gh-body" class:compact class:wrap={wrapLines}>
  {#if file.hunks.length === 0}
    <div class="gh-empty-notice">
      {file.notice || 'No text changes in this file.'}
    </div>
  {:else}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <div
      class="gh-table-scroll"
      tabindex={wrapLines ? undefined : 0}
      role={wrapLines ? undefined : 'group'}
      aria-label={wrapLines ? undefined : `Diff for ${file.displayPath}, scrolls horizontally`}
    >
      <table class="gh-diff-table" aria-label={`Changes in ${file.displayPath}`}>
        <colgroup>
          <col class="gh-col-ln" />
          <col class="gh-col-ln" />
          <col class="gh-col-sign" />
          <col class="gh-col-code" />
        </colgroup>
        <thead class="sr-only">
          <tr>
            <th scope="col">Old line</th>
            <th scope="col">New line</th>
            <th scope="col">Change</th>
            <th scope="col">Code</th>
          </tr>
        </thead>
        <tbody>
          {#each file.hunks as hunk}
            <tr class="gh-row-hunk">
              <td class="gh-ln gh-hunk-ln" colspan="2" aria-hidden="true">···</td>
              <td class="gh-sign gh-hunk-sign" aria-hidden="true"></td>
              <td class="gh-code gh-hunk-code selectable">
                <span class="gh-hunk-range">
                  @@ -{hunk.oldStart},{hunk.oldCount} +{hunk.newStart},{hunk.newCount} @@
                </span>
                {#if hunk.sectionHeading}
                  <span class="gh-hunk-ctx"> {hunk.sectionHeading}</span>
                {/if}
              </td>
            </tr>

            {#each hunk.lines as line}
              {#if line.kind === 'meta'}
                <tr class="gh-row-meta">
                  <td class="gh-ln" aria-hidden="true"></td>
                  <td class="gh-ln" aria-hidden="true"></td>
                  <td class="gh-sign" aria-hidden="true"></td>
                  <td class="gh-code gh-meta-code selectable">{line.text}</td>
                </tr>
              {:else}
                <tr class={`gh-row-${line.kind}`}>
                  <td class="gh-ln gh-ln-old" data-line-number={line.oldLine ?? ''}>
                    {line.oldLine ?? ''}
                  </td>
                  <td class="gh-ln gh-ln-new" data-line-number={line.newLine ?? ''}>
                    {line.newLine ?? ''}
                  </td>
                  <td class="gh-sign" aria-hidden="true">
                    {#if line.kind === 'add'}+{:else if line.kind === 'del'}−{:else}&nbsp;{/if}
                  </td>
                  <td class="gh-code selectable">
                    <span class="gh-code-inner">{@html line.html || '&nbsp;'}</span>
                  </td>
                </tr>
              {/if}
            {/each}
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</div>

<style>
  .gh-empty-notice {
    padding: 12px 14px;
    font-size: 11.5px;
    color: var(--text-secondary);
    font-style: italic;
  }

  .gh-body {
    --tok-kw: #569cd6;
    --tok-meta: #c586c0;
    --tok-fn: #dcdcaa;
    --tok-type: #4ec9b0;
    --tok-str: #ce9178;
    --tok-num: #b5cea8;
    --tok-attr: #9cdcfe;
    --tok-tag: #569cd6;
    --tok-comment: #6a9955;
    --tok-punct: #d4d8e0;
  }

  :global(:root[data-theme='light']) .gh-body {
    --tok-kw: #cf222e;
    --tok-meta: #8250df;
    --tok-fn: #8250df;
    --tok-type: #953800;
    --tok-str: #0a3069;
    --tok-num: #0550ae;
    --tok-attr: #0550ae;
    --tok-tag: #116329;
    --tok-comment: #6e7781;
    --tok-punct: #1f2328;
  }

  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    margin: -1px;
    overflow: hidden;
    clip: rect(0, 0, 0, 0);
    white-space: nowrap;
    border: 0;
  }

  .gh-table-scroll {
    overflow-x: auto;
    overflow-y: hidden;
    background: var(--diff-bg);
  }

  .gh-body.wrap .gh-table-scroll {
    overflow: hidden;
  }

  .gh-table-scroll:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
  }

  .gh-diff-table {
    width: max-content;
    min-width: 100%;
    table-layout: auto;
    border-collapse: collapse;
    font-family: var(--font-mono);
    font-size: 11.5px;
    line-height: 1.55;
    tab-size: 2;
  }

  .gh-body.compact .gh-diff-table {
    font-size: 11px;
    line-height: 1.48;
  }

  .gh-col-ln {
    width: 38px;
  }

  .gh-col-sign {
    width: 18px;
  }

  .gh-col-code {
    width: auto;
  }

  .gh-ln {
    min-width: 34px;
    padding: 0 7px;
    text-align: right;
    vertical-align: top;
    color: var(--diff-ln-color);
    font-variant-numeric: tabular-nums;
    user-select: none;
    white-space: nowrap;
    border-right: 1px solid var(--diff-ln-border);
  }

  .gh-ln-new {
    border-right-color: transparent;
  }

  .gh-sign {
    width: 18px;
    min-width: 18px;
    padding: 0 4px 0 6px;
    text-align: center;
    vertical-align: top;
    user-select: none;
    white-space: nowrap;
    font-weight: 600;
  }

  .gh-code {
    padding: 0 12px 0 4px;
    vertical-align: top;
    white-space: pre;
    color: var(--diff-code-color);
  }

  .gh-body.wrap .gh-diff-table {
    width: 100%;
    table-layout: fixed;
  }

  .gh-body.wrap .gh-code {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    word-break: break-word;
  }

  .gh-code-inner {
    display: inline;
  }

  /* Context rows */
  .gh-row-context .gh-sign {
    color: transparent;
  }

  /* Added rows */
  .gh-row-add {
    background: var(--diff-add-bg);
  }

  .gh-row-add .gh-ln {
    background: var(--diff-add-ln-bg);
    color: var(--diff-add-ln-color);
  }

  .gh-row-add .gh-sign {
    color: var(--diff-add-sign);
  }

  /* Deleted rows */
  .gh-row-del {
    background: var(--diff-del-bg);
  }

  .gh-row-del .gh-ln {
    background: var(--diff-del-ln-bg);
    color: var(--diff-del-ln-color);
  }

  .gh-row-del .gh-sign {
    color: var(--diff-del-sign);
  }

  /* Hunk header rows */
  .gh-row-hunk {
    background: var(--diff-hunk-bg);
  }

  .gh-row-hunk .gh-hunk-ln {
    background: var(--diff-hunk-ln-bg);
    color: var(--diff-hunk-color);
    text-align: center;
    letter-spacing: 1px;
    font-size: 11px;
  }

  .gh-row-hunk .gh-hunk-code {
    color: var(--diff-hunk-color);
    padding-top: 2px;
    padding-bottom: 2px;
    font-size: 11px;
  }

  .gh-hunk-ctx {
    opacity: 0.78;
  }

  /* Meta rows (e.g. \ No newline at end of file) */
  .gh-row-meta .gh-meta-code {
    color: var(--text-muted);
    font-style: italic;
    font-size: 11px;
  }

  /* Inline word-level diff highlights */
  .gh-code :global(mark.diff-word-add) {
    background: var(--diff-add-word-bg);
    color: inherit;
    border-radius: 2px;
    padding: 0;
  }

  .gh-code :global(mark.diff-word-del) {
    background: var(--diff-del-word-bg);
    color: inherit;
    border-radius: 2px;
    padding: 0;
  }

  /* Syntax highlighting: app-level --diff-tok-* tokens win; local --tok-* carry per-theme defaults. */
  .gh-code :global(.hljs-keyword),
  .gh-code :global(.hljs-selector-tag),
  .gh-code :global(.hljs-literal),
  .gh-code :global(.hljs-section) {
    color: var(--diff-tok-kw, var(--tok-kw));
  }

  .gh-code :global(.hljs-doctag),
  .gh-code :global(.hljs-meta),
  .gh-code :global(.hljs-meta .hljs-keyword) {
    color: var(--diff-tok-meta, var(--tok-meta));
  }

  .gh-code :global(.hljs-title),
  .gh-code :global(.hljs-title.function_),
  .gh-code :global(.hljs-built_in) {
    color: var(--diff-tok-fn, var(--tok-fn));
  }

  .gh-code :global(.hljs-title.class_),
  .gh-code :global(.hljs-type),
  .gh-code :global(.hljs-class .hljs-title) {
    color: var(--diff-tok-type, var(--tok-type));
  }

  .gh-code :global(.hljs-string),
  .gh-code :global(.hljs-regexp),
  .gh-code :global(.hljs-addition) {
    color: var(--diff-tok-str, var(--tok-str));
  }

  .gh-code :global(.hljs-number),
  .gh-code :global(.hljs-symbol),
  .gh-code :global(.hljs-bullet) {
    color: var(--diff-tok-num, var(--tok-num));
  }

  .gh-code :global(.hljs-attr),
  .gh-code :global(.hljs-attribute),
  .gh-code :global(.hljs-variable),
  .gh-code :global(.hljs-property),
  .gh-code :global(.hljs-params) {
    color: var(--diff-tok-attr, var(--tok-attr));
  }

  .gh-code :global(.hljs-tag),
  .gh-code :global(.hljs-name) {
    color: var(--diff-tok-tag, var(--tok-tag));
  }

  .gh-code :global(.hljs-comment),
  .gh-code :global(.hljs-quote) {
    color: var(--diff-tok-comment, var(--tok-comment));
    font-style: italic;
  }

  .gh-code :global(.hljs-subst),
  .gh-code :global(.hljs-punctuation) {
    color: var(--diff-tok-punct, var(--tok-punct));
  }
</style>
