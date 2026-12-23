import { tick } from 'svelte';
import { store } from '../../stores/app.svelte';
import { BASE_ENTRIES, SECTIONS, type SectionId, type SettingEntry } from './model';

export interface HighlightPart {
  text: string;
  match: boolean;
}

/** Settings search query plus which entries/sections it reveals. Shared by the modal and every section. */
export class SettingsSearch {
  query = $state('');

  entries = $derived(
    BASE_ENTRIES.map((e) => {
      if (e.id === 'agents-list') {
        return { ...e, keywords: `${e.keywords} ${store.agents.map((a) => `${a.id} ${a.name}`).join(' ')}` };
      }
      if (e.id === 'mcp-list') {
        return {
          ...e,
          keywords: `${e.keywords} ${store.mcpServers.map((s) => `${s.id} ${s.name} ${s.transport}`).join(' ')}`
        };
      }
      return e;
    })
  );

  entryById = $derived(new Map(this.entries.map((e) => [e.id, e])));

  terms = $derived(this.query.trim().toLowerCase().split(/\s+/).filter(Boolean));

  searching = $derived(this.terms.length > 0);

  matchedIds = $derived.by(() => {
    const ids = new Set<string>();
    if (!this.searching) return ids;
    for (const e of this.entries) {
      // Its row only renders in dev mode, so it must not count as a match elsewhere.
      if (e.id === 'auto-fix-errors' && !store.devBackendStatus?.enabled) continue;
      const sectionLabel = SECTIONS.find((s) => s.id === e.section)?.label ?? e.section;
      const hay = `${e.label} ${e.description} ${e.keywords ?? ''} ${sectionLabel}`.toLowerCase();
      if (this.terms.every((t) => hay.includes(t))) ids.add(e.id);
    }
    return ids;
  });

  matchCountBySection = $derived.by(() => {
    const counts = new Map<SectionId, number>();
    for (const id of this.matchedIds) {
      const section = this.entryById.get(id)?.section;
      if (section) counts.set(section, (counts.get(section) ?? 0) + 1);
    }
    return counts;
  });

  visibleSections = $derived(
    this.searching
      ? SECTIONS.filter((s) => (this.matchCountBySection.get(s.id) ?? 0) > 0)
      : SECTIONS.filter((s) => s.id === store.settingsTab)
  );

  entry(id: string): SettingEntry {
    const entry = this.entryById.get(id);
    if (!entry) throw new Error(`Unknown settings entry: ${id}`);
    return entry;
  }

  show(id: string): boolean {
    if (this.searching) return this.matchedIds.has(id);
    return this.entryById.get(id)?.section === store.settingsTab;
  }

  highlightParts(text: string): HighlightPart[] {
    if (!this.searching) return [{ text, match: false }];
    const escaped = this.terms.map((t) => t.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'));
    const re = new RegExp(`(${escaped.join('|')})`, 'gi');
    return text
      .split(re)
      .filter(Boolean)
      .map((part) => ({ text: part, match: this.terms.includes(part.toLowerCase()) }));
  }

  async openSection(id: SectionId) {
    this.query = '';
    store.settingsTab = id;
    await tick();
  }

  /** Clears any search that hides the target, then focuses it. */
  async focusSetting(section: SectionId, elementId: string) {
    if (!document.getElementById(elementId)) await this.openSection(section);
    document.getElementById(elementId)?.focus();
  }
}
