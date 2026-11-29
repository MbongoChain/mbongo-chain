/**
 * A small, bounded, short-lived cache for consistent read results.
 *
 * Bounded three ways: a time to live of at most 2 s, a number of entries, and
 * an approximate retained size (what the caller declares per entry). An entry
 * larger than its own bound is never stored. The least recently stored entry is
 * evicted first. Callers store only consistent results: never an error, a
 * chain mismatch or an inconsistent read.
 */

/** The longest time an entry may live. */
export const MAX_CACHE_TTL_MS = 2_000;

export interface CacheLimits {
  ttlMs: number;
  maxEntries: number;
  maxBytes: number;
  maxEntryBytes: number;
}

export const DEFAULT_CACHE_LIMITS: CacheLimits = Object.freeze({
  ttlMs: MAX_CACHE_TTL_MS,
  maxEntries: 32,
  maxBytes: 4 * 1024 * 1024,
  maxEntryBytes: 1024 * 1024,
});

interface Entry<V> {
  value: V;
  bytes: number;
  expires: number;
}

export class BoundedCache<V> {
  private readonly entries = new Map<string, Entry<V>>();
  private bytes = 0;
  readonly limits: CacheLimits;

  constructor(limits: Partial<CacheLimits> = {}, private readonly now: () => number = Date.now) {
    const l = { ...DEFAULT_CACHE_LIMITS, ...limits };
    if (!(l.ttlMs > 0 && l.ttlMs <= MAX_CACHE_TTL_MS)) throw new RangeError(`ttlMs must be in (0, ${MAX_CACHE_TTL_MS}]`);
    if (!(l.maxEntries >= 1 && l.maxBytes >= 1 && l.maxEntryBytes >= 1)) throw new RangeError("bounds must be positive");
    this.limits = l;
  }

  get(key: string): V | undefined {
    const e = this.entries.get(key);
    if (e === undefined) return undefined;
    if (this.now() >= e.expires) {
      this.drop(key, e);
      return undefined;
    }
    return e.value;
  }

  /** Stores `value`, declared as `bytes` large. Returns false if it is too large to keep. */
  set(key: string, value: V, bytes: number): boolean {
    const old = this.entries.get(key);
    if (old !== undefined) this.drop(key, old);
    if (!(bytes >= 0) || bytes > this.limits.maxEntryBytes || bytes > this.limits.maxBytes) return false;
    while (this.entries.size >= this.limits.maxEntries || this.bytes + bytes > this.limits.maxBytes) {
      const [k, e] = this.entries.entries().next().value as [string, Entry<V>];
      this.drop(k, e);
    }
    this.entries.set(key, { value, bytes, expires: this.now() + this.limits.ttlMs });
    this.bytes += bytes;
    return true;
  }

  stats(): { entries: number; bytes: number } {
    return { entries: this.entries.size, bytes: this.bytes };
  }

  clear(): void {
    this.entries.clear();
    this.bytes = 0;
  }

  private drop(key: string, e: Entry<V>): void {
    this.entries.delete(key);
    this.bytes -= e.bytes;
  }
}
