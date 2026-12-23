import './lib/legacyNames';
import { mount } from 'svelte';
import './app.css';
import App from './App.svelte';
import { installErrorReporter } from './lib/errorReporter';
import { initMermaidObserver } from './lib/mermaid';

installErrorReporter();

const app = mount(App, {
  target: document.getElementById('app')!
});

initMermaidObserver();

export default app;
