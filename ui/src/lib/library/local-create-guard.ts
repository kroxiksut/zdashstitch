import { ApiFailure } from '../api';

/** A lost create response may mean a local draft was already created. */
export class LocalCreateGuard {
  private uncertain = false;

  get blocked(): boolean { return this.uncertain; }
  permitRetry(): void { this.uncertain = false; }

  async run<T>(create: () => Promise<T>): Promise<T> {
    if (this.uncertain) throw new Error('local_create_outcome_unknown');
    try { return await create(); }
    catch (error) {
      if (!(error instanceof ApiFailure) || error.status >= 500 || error.status === 408) this.uncertain = true;
      throw error;
    }
  }
}
