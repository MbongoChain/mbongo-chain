/**
 * A per-process limit on concurrent RPC calls: at most `maxActive` run at once,
 * at most `maxQueued` wait, and any further call is refused at once.
 *
 * It bounds what one Explorer process asks of its node, and how much response
 * memory it can hold (each active call may read up to `MAX_RPC_RESPONSE_BYTES`).
 * It is not global protection: several processes, or a public deployment, need
 * their own rate limits and admission control in front of the Explorer.
 */

/** Thrown when the queue is full: the call is refused, not delayed. */
export class LimiterOverloadedError extends Error {
  constructor() {
    super("too many RPC calls are waiting");
    this.name = "LimiterOverloadedError";
  }
}

/** Thrown when a waiting call's signal aborts (its timeout, or a caller). */
export class LimiterAbortedError extends Error {
  constructor() {
    super("the call was abandoned while it waited");
    this.name = "LimiterAbortedError";
  }
}

interface Waiter {
  grant: () => void;
  signal: AbortSignal;
  onAbort: () => void;
}

export class ConcurrencyLimiter {
  private active = 0;
  private readonly queue: Waiter[] = [];

  constructor(
    readonly maxActive = 2,
    readonly maxQueued = 8,
  ) {
    if (!Number.isInteger(maxActive) || maxActive < 1) throw new RangeError("maxActive must be at least 1");
    if (!Number.isInteger(maxQueued) || maxQueued < 0) throw new RangeError("maxQueued must be at least 0");
  }

  /** Calls running now, and calls waiting. */
  stats(): { active: number; queued: number } {
    return { active: this.active, queued: this.queue.length };
  }

  /**
   * Waits for a slot. Resolves to a `release` function, which must be called
   * once the call is over; calling it again does nothing.
   *
   * @throws {LimiterOverloadedError} the queue is full.
   * @throws {LimiterAbortedError} `signal` aborted before a slot was free.
   */
  acquire(signal: AbortSignal): Promise<() => void> {
    if (signal.aborted) return Promise.reject(new LimiterAbortedError());
    if (this.active < this.maxActive) {
      this.active++;
      return Promise.resolve(this.releaser());
    }
    if (this.queue.length >= this.maxQueued) return Promise.reject(new LimiterOverloadedError());
    return new Promise((resolve, reject) => {
      const waiter: Waiter = {
        signal,
        grant: () => {
          signal.removeEventListener("abort", waiter.onAbort);
          resolve(this.releaser());
        },
        onAbort: () => {
          const i = this.queue.indexOf(waiter);
          if (i !== -1) this.queue.splice(i, 1);
          reject(new LimiterAbortedError());
        },
      };
      signal.addEventListener("abort", waiter.onAbort, { once: true });
      this.queue.push(waiter);
    });
  }

  private releaser(): () => void {
    let released = false;
    return () => {
      if (released) return;
      released = true;
      // Hand the slot straight to the next waiter that is still waiting.
      for (;;) {
        const next = this.queue.shift();
        if (next === undefined) {
          this.active--;
          return;
        }
        if (!next.signal.aborted) {
          next.grant();
          return;
        }
      }
    };
  }
}
