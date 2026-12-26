<script lang="ts">
  import { Check, ChevronDown } from 'lucide-svelte';
  import {
    buildSideChatModelOptions,
    buildUnifiedModelFamilies,
    resolveSideChatModelDisplay,
    type SideChatModelOption
  } from '../../models';
  import { store } from '../../stores/app.svelte';
  import BrandLogo from '../BrandLogo.svelte';
  import { Popover } from '../ui';

  interface Props {
    modelValue: string;
    disabled?: boolean;
    taskModelLabel: string;
    fastModelLabel: string;
    onSelect: (modelOverride: string | null) => void;
  }

  let {
    modelValue,
    disabled = false,
    taskModelLabel,
    fastModelLabel,
    onSelect
  }: Props = $props();

  const uid = $props.id();
  const triggerId = `sc-model-trigger-${uid}`;
  const listboxId = `sc-model-list-${uid}`;
  const optionId = (idx: number) => `sc-model-opt-${uid}-${idx}`;

  let open = $state(false);
  let activeIndex = $state(0);
  let triggerEl = $state<HTMLButtonElement | null>(null);
  let panelEl = $state<HTMLDivElement | null>(null);

  const families = $derived(
    buildUnifiedModelFamilies(store.providerModels, store.agents, store.integrations)
  );
  const options = $derived(
    buildSideChatModelOptions({
      families,
      taskModelLabel,
      fastModelLabel,
      hasFastModel: Boolean(store.settings.orchestration_sub_model?.trim()),
      currentValue: modelValue,
      providerModels: store.providerModels
    })
  );
  const display = $derived(
    resolveSideChatModelDisplay({
      modelValue,
      options,
      taskModelLabel,
      fastModelLabel,
      providerModels: store.providerModels
    })
  );
  const selectedIndex = $derived(
    options.findIndex((opt) => opt.value.toLowerCase() === modelValue.trim().toLowerCase())
  );

  interface OptionGroup {
    key: SideChatModelOption['group'];
    label: string;
    items: Array<{ option: SideChatModelOption; index: number }>;
  }

  const groups = $derived.by((): OptionGroup[] => {
    const order: SideChatModelOption['group'][] = ['presets', 'claude', 'gemini', 'other'];
    const map = new Map<SideChatModelOption['group'], OptionGroup>();
    options.forEach((option, index) => {
      let group = map.get(option.group);
      if (!group) {
        group = { key: option.group, label: option.groupLabel, items: [] };
        map.set(option.group, group);
      }
      group.items.push({ option, index });
    });
    return order.map((key) => map.get(key)).filter((g): g is OptionGroup => Boolean(g));
  });

  $effect(() => {
    if (!open) return;
    panelEl?.setAttribute('aria-activedescendant', optionId(activeIndex));
  });

  function openMenu(startIndex: number) {
    if (disabled || options.length === 0) return;
    activeIndex = Math.max(0, Math.min(options.length - 1, startIndex));
    open = true;
  }

  function close(restoreFocus = false) {
    if (!open) return;
    open = false;
    if (restoreFocus) triggerEl?.focus();
  }

  function choose(index: number) {
    const opt = options[index];
    close(true);
    if (!opt) return;
    const next = opt.value || null;
    if ((modelValue.trim() || null) === next) return;
    onSelect(next);
  }

  function handleTriggerKeydown(e: KeyboardEvent) {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    e.preventDefault();
    const base = Math.max(0, selectedIndex);
    openMenu(e.key === 'ArrowDown' ? base : Math.max(0, base - 1));
  }

  function handleListKeydown(e: KeyboardEvent) {
    const last = options.length - 1;
    if (e.key === 'ArrowDown') activeIndex = Math.min(activeIndex + 1, last);
    else if (e.key === 'ArrowUp') activeIndex = Math.max(activeIndex - 1, 0);
    else if (e.key === 'Home') activeIndex = 0;
    else if (e.key === 'End') activeIndex = last;
    else if (e.key === 'Enter' || e.key === ' ') choose(activeIndex);
    else if (e.key === 'Tab') {
      close();
      return;
    } else return;
    e.preventDefault();
    panelEl
      ?.querySelector<HTMLElement>(`#${optionId(activeIndex)}`)
      ?.scrollIntoView({ block: 'nearest' });
  }
</script>

<button
  bind:this={triggerEl}
  type="button"
  id={triggerId}
  class="sc-model-trigger"
  {disabled}
  title={display.title}
  aria-label={`Model: ${display.label}`}
  aria-haspopup="listbox"
  aria-expanded={open}
  aria-controls={open ? listboxId : undefined}
  onclick={() => (open ? close() : openMenu(Math.max(0, selectedIndex)))}
  onkeydown={handleTriggerKeydown}
>
  {#if display.brand === 'claude' || display.brand === 'gemini'}
    <BrandLogo brand={display.brand} size={12} />
  {/if}
  <span class="sc-model-label">{display.label}</span>
  {#if display.tag}
    <span class="sc-model-tag">{display.tag}</span>
  {/if}
  <ChevronDown size={12} class="sc-model-chevron" aria-hidden="true" />
</button>

<Popover
  {open}
  anchorEl={triggerEl}
  onClose={close}
  id={listboxId}
  popoverKey={`sc-model-picker-${uid}`}
  placement="top"
  align="start"
  role="listbox"
  ariaLabel="Choose model"
  minWidth="260px"
  maxWidth="340px"
  bind:panelEl
  onkeydown={handleListKeydown}
>
  <div class="sc-model-menu">
    {#each groups as group, gi (group.key)}
      {#if gi > 0}
        <div class="sc-model-divider" role="separator"></div>
      {/if}
      {#if group.key !== 'presets'}
        <div class="sc-model-group-label" aria-hidden="true">{group.label}</div>
      {/if}
      {#each group.items as { option, index } (option.value || '__default__')}
        {@const selected = option.value.toLowerCase() === modelValue.trim().toLowerCase()}
        {@const active = index === activeIndex}
        <button
          type="button"
          id={optionId(index)}
          role="option"
          aria-selected={selected}
          tabindex="-1"
          class="sc-model-option"
          class:active
          class:selected
          onmouseenter={() => (activeIndex = index)}
          onclick={() => choose(index)}
        >
          <span class="sc-model-option-main">
            {#if option.brand === 'claude' || option.brand === 'gemini'}
              <BrandLogo brand={option.brand} size={12} />
            {/if}
            <span class="sc-model-option-text">
              <span class="sc-model-option-label">{option.label}</span>
              {#if option.subtitle}
                <span class="sc-model-option-sub">{option.subtitle}</span>
              {/if}
            </span>
          </span>
          {#if selected}
            <Check size={13} class="sc-model-check" aria-hidden="true" />
          {/if}
        </button>
      {/each}
    {/each}
  </div>
</Popover>

<style>
  .sc-model-trigger {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    max-width: 100%;
    height: 24px;
    padding: 0 7px;
    border: 1px solid transparent;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .sc-model-trigger:hover:not(:disabled) {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .sc-model-trigger[aria-expanded='true'] {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .sc-model-trigger:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .sc-model-trigger:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .sc-model-label {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sc-model-tag {
    flex: 0 0 auto;
    color: var(--text-muted);
    font-size: 10.5px;
    font-weight: 400;
  }

  .sc-model-trigger :global(.sc-model-chevron) {
    flex: 0 0 auto;
    color: var(--text-muted);
  }

  .sc-model-menu {
    display: flex;
    flex-direction: column;
    gap: 1px;
    max-height: 300px;
    overflow-y: auto;
  }

  .sc-model-divider {
    height: 1px;
    margin: 4px 6px;
    background: var(--border-subtle);
  }

  .sc-model-group-label {
    padding: 4px 8px 2px;
    color: var(--text-muted);
    font-size: 10px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
  }

  .sc-model-option {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    width: 100%;
    padding: 6px 8px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-xs);
    text-align: left;
    cursor: pointer;
    transition: background-color var(--dur-fast) var(--ease-out);
  }

  .sc-model-option.active {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .sc-model-option.selected {
    font-weight: 600;
  }

  .sc-model-option-main {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
  }

  .sc-model-option-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .sc-model-option-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sc-model-option-sub {
    color: var(--text-muted);
    font-size: 10.5px;
    font-weight: 400;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sc-model-option :global(.sc-model-check) {
    flex: 0 0 auto;
    color: var(--accent-color);
  }
</style>
