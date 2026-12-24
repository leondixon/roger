import { api } from '../api';
import type {
  LinearAssigneeScope,
  TicketBatchSpawnRequest,
  TicketBatchSpawnResponse,
  TicketWaveResponse
} from '../types';

class TicketManagerStore {
  wave = $state<TicketWaveResponse | null>(null);
  loading = $state(false);
  spawning = $state(false);
  cardOpen = $state(false);
  error = $state<string | null>(null);
  private fetchSeq = 0;
  private lastAssignee: LinearAssigneeScope | undefined = undefined;

  async refresh(opts?: { assignee?: LinearAssigneeScope; force?: boolean }): Promise<TicketWaveResponse | null> {
    const assignee = opts?.assignee ?? this.lastAssignee;
    this.lastAssignee = assignee;
    const seq = ++this.fetchSeq;
    this.loading = true;
    try {
      const res = await api.getTicketWaves({ assignee, force: opts?.force });
      if (seq === this.fetchSeq) {
        this.wave = res;
        this.error = res.error;
      }
      return res;
    } catch (e: unknown) {
      if (seq === this.fetchSeq) {
        this.error = e instanceof Error ? e.message : 'Failed to load ticket waves';
      }
      return null;
    } finally {
      if (seq === this.fetchSeq) {
        this.loading = false;
      }
    }
  }

  openWaveCard(assignee?: LinearAssigneeScope): void {
    this.cardOpen = true;
    void this.refresh({ assignee, force: true });
  }

  closeWaveCard(): void {
    this.cardOpen = false;
  }

  async spawnBatch(req: TicketBatchSpawnRequest): Promise<TicketBatchSpawnResponse> {
    this.spawning = true;
    this.error = null;
    try {
      const res = await api.spawnTicketBatch(req);
      await this.refresh({ assignee: this.lastAssignee, force: true });
      return res;
    } catch (e: unknown) {
      this.error = e instanceof Error ? e.message : 'Failed to queue ticket batch';
      throw e;
    } finally {
      this.spawning = false;
    }
  }
}

export const ticketManagerStore = new TicketManagerStore();
