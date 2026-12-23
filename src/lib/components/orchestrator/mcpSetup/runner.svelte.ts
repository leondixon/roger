export function errorMessage(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** One request at a time per card, with its error shown on the card. */
export class McpSetupRunner {
  busy = $state<string | null>(null);
  error = $state<string | null>(null);

  async run(
    action: string,
    work: () => Promise<unknown>,
    describe: (e: unknown) => string = errorMessage
  ) {
    if (this.busy) return;
    this.busy = action;
    this.error = null;
    try {
      await work();
    } catch (e) {
      this.error = describe(e);
    } finally {
      this.busy = null;
    }
  }
}
