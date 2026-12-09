import { describe, expect, it } from 'vitest';
import { ApiFailure } from '../api';
import { LocalCreateGuard } from './local-create-guard';

describe('local dashboard create after an uncertain response', () => {
  it('does not send a second create until the user explicitly permits it', async () => {
    const guard = new LocalCreateGuard();
    let writes = 0;
    const lostResponse = async () => { writes++; throw new TypeError('network failure after send'); };
    await expect(guard.run(lostResponse)).rejects.toThrow();
    expect(guard.blocked).toBe(true);
    await expect(guard.run(lostResponse)).rejects.toThrow('local_create_outcome_unknown');
    expect(writes).toBe(1);
    guard.permitRetry();
    await expect(guard.run(async () => { writes++; return 'created'; })).resolves.toBe('created');
    expect(writes).toBe(2);
  });
  it('allows a new attempt after a known validation failure and blocks server errors', async () => {
    const guard = new LocalCreateGuard();
    await expect(guard.run(async () => { throw new ApiFailure(400, { code: 'invalid', params: {} }); })).rejects.toThrow();
    expect(guard.blocked).toBe(false);
    await expect(guard.run(async () => { throw new ApiFailure(500, null); })).rejects.toThrow();
    expect(guard.blocked).toBe(true);
  });
});
