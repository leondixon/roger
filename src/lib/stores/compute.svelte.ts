import { api } from '../api';
import type { ComputeSnapshot } from '../types';

class ComputeStore {
  snapshot = $state<ComputeSnapshot | null>(null);
  loading = $state(false);
  private fetchSeq = 0;

  async refresh(): Promise<ComputeSnapshot | null> {
    const seq = ++this.fetchSeq;
    this.loading = true;
    try {
      const snap = await api.getComputeSnapshot();
      if (seq === this.fetchSeq) {
        this.snapshot = snap;
      }
      return snap;
    } catch {
      return this.snapshot;
    } finally {
      if (seq === this.fetchSeq) {
        this.loading = false;
      }
    }
  }

  handleWsSnapshot(snap: ComputeSnapshot): void {
    this.fetchSeq += 1;
    this.snapshot = snap;
    this.loading = false;
  }
}

export const computeStore = new ComputeStore();
