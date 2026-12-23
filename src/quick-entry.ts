import './lib/legacyNames';
import { mount } from 'svelte';
import QuickEntryApp from './QuickEntryApp.svelte';
import { initApiBase } from './lib/api';
import { installErrorReporter } from './lib/errorReporter';

installErrorReporter();
void initApiBase();

const target = document.getElementById('quick-entry');
if (!target) throw new Error('quick-entry.html is missing the #quick-entry mount node');

mount(QuickEntryApp, { target });
