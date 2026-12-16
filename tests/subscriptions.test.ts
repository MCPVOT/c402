import { describe, expect, it } from 'vitest'
import { MemoryStore } from '../src/stores/memory.js'
import {
  API_TIERS,
  activateTier,
  getActiveTier,
  getPurchase,
  getTierPriceCents,
  isValidTier,
  recordPurchase,
  type TierPurchase,
} from '../src/subscriptions.js'
import type { Challenge, ChallengeStore } from '../src/types.js'

/** MemoryStore wrapper that records the TTL each setJson() call asked for. */
class TtlRecordingStore implements ChallengeStore {
  readonly ttls = new Map<string, number>()
  constructor(private readonly inner: MemoryStore = new MemoryStore()) {}
  put(c: Challenge, ttl: number) {
    return this.inner.put(c, ttl)
  }
  get(nonce: string) {
    return this.inner.get(nonce)
  }
  patch(nonce: string, f: Partial<Challenge>, ttl: number) {
    return this.inner.patch(nonce, f, ttl)
  }
  claimOnce(nonce: string, ttl: number) {
    return this.inner.claimOnce(nonce, ttl)
  }
  releaseClaim(nonce: string) {
    return this.inner.releaseClaim(nonce)
  }
  incr(k: string, by: number, ttl: number) {
    return this.inner.incr(k, by, ttl)
  }
  getNumber(k: string) {
    return this.inner.getNumber(k)
  }
  setJson(k: string, v: unknown, ttl: number) {
    this.ttls.set(k, ttl)
    return this.inner.setJson(k, v, ttl)
  }
  getJson<T>(k: string) {
    return this.inner.getJson<T>(k)
  }
}

const purchase = (over: Partial<TierPurchase> = {}): TierPurchase => ({
  apiKeyId: 'key-1',
  tier: 'AGENTE',
  amountCents: 4_900_000,
  paidAt: null,
  ...over,
})

describe('subscription tiers', () => {
  it('prices every tier in integer centavos (COP x 100)', () => {
    for (const [tier, spec] of Object.entries(API_TIERS)) {
      const cents = getTierPriceCents(tier as keyof typeof API_TIERS)
      expect(Number.isSafeInteger(cents)).toBe(true)
      expect(cents).toBe(spec.priceCop * 100)
    }
    expect(getTierPriceCents('AGENTE')).toBe(4_900_000)
  })

  it('isValidTier only accepts declared tiers, not prototype keys', () => {
    expect(isValidTier('AGENTE')).toBe(true)
    expect(isValidTier('CONSTRUCTORA')).toBe(true)
    expect(isValidTier('agente')).toBe(false)
    expect(isValidTier('toString')).toBe(false)
    expect(isValidTier('')).toBe(false)
  })

  it('recordPurchase / getPurchase round-trips on the store', async () => {
    const store = new MemoryStore()
    expect(await getPurchase(store, 'p-1')).toBeNull()
    await recordPurchase(store, 'p-1', purchase())
    expect(await getPurchase(store, 'p-1')).toEqual(purchase())
  })

  it('activateTier activates for 30 days by default and records paidAt', async () => {
    const store = new MemoryStore()
    const now = Date.parse('2026-11-01T00:00:00.000Z')
    const active = await activateTier(store, 'p-1', purchase(), undefined, now)

    expect(active.tier).toBe('AGENTE')
    expect(active.activatedAt).toBe('2026-11-01T00:00:00.000Z')
    expect(active.expiresAt).toBe('2026-12-01T00:00:00.000Z')
    expect(await getActiveTier(store, 'key-1')).toEqual(active)
    expect((await getPurchase(store, 'p-1'))?.paidAt).toBe('2026-11-01T00:00:00.000Z')
  })

  it('activateTier keeps the tier record alive for activations longer than the default TTL', async () => {
    const store = new TtlRecordingStore()
    const now = Date.parse('2026-11-01T00:00:00.000Z')
    await activateTier(store, 'p-1', purchase(), 60, now)

    // A 60-day tier stored under the fixed 40-day TTL would disappear on day
    // 40 while the customer still has 20 days left.
    const ttl = store.ttls.get('c402:tier:key-1')
    expect(ttl).toBeDefined()
    expect(ttl!).toBeGreaterThanOrEqual(61 * 86400)
  })

  it('activateTier on a store that reports nothing returns null from getActiveTier', async () => {
    const store = new MemoryStore()
    expect(await getActiveTier(store, 'never-activated')).toBeNull()
  })
})
