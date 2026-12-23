import { FrameRecorder } from '../perfMonitor';

const STORAGE_KEY = 'roger.perfReadout';

function wasShown(): boolean {
  return typeof localStorage !== 'undefined' && localStorage.getItem(STORAGE_KEY) === 'on';
}

class PerfStore {
  recorder = $state.raw<FrameRecorder | null>(wasShown() ? new FrameRecorder() : null);

  toggle(): void {
    this.recorder = this.recorder ? null : new FrameRecorder();
    if (this.recorder) localStorage.setItem(STORAGE_KEY, 'on');
    else localStorage.removeItem(STORAGE_KEY);
  }
}

export const perfStore = new PerfStore();
