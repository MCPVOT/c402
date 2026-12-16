import { afterEach, describe, expect, it, vi } from 'vitest'
import { UpstashRestStore } from '../src/stores/upstash-rest.js'
import { settleAndGrant } from '../src/challenge.js'
import { StoreCreditLedger } from '../src/ledger.js'
import type { Challenge, CreditLedger, SettlementEvent } from '../src/types.js'

const challenge = (nonce: string): Challenge => ({
  nonce,
  apiKeyId: 'key-1',
  amountCents: 2500,
  currency: 'COP',
  calls: 50,
  createdAt: new Date().toISOString(),
  expiresAt: new Date(Date.now() + 600_000).toISOString(),
  paid: false,
})

interface Reply {
  ok: boolean
  result?: unknown
}

/** Stub fetch with a scripted list of Upstash REST replies, recording every URL. */
function scriptFetch(replies: Reply[]): { urls: string[] } {
  const urls: string[] = []
  vi.stubGlobal('fetch', async (url: string) => {
    urls.push(String(url))
    const next = replies.shift() ?? { ok: true, result: null }
    return {
      ok: next.ok,
      json: async () => ({ result: next.result ?? null }),
    }
  })
  return { urls }
}

const newStore = () => new UpstashRestStore({ url: 'https://example.upstash.io/', token: 'tok' })

const eventFor = (nonce: string): SettlementEvent => ({
  reference: `c402_${nonce}`,
  status: 'APPROVED',
  amountInCents: 2500,
  currency: 'COP',
  transactionId: 'tx-1',
})

const memoryLedger = (): CreditLedger => {
  const balances = new Map<string, number>()
  return {
    async add(k, n) {
      const v = (balances.get(k) ?? 0) + n
      balances.set(k, v)
      return v
    },
    async balance(k) {
      return balances.get(k) ?? 0
    },
    async deduct(k) {
      const v = (balances.get(k) ?? 0) - 1
      balances.set(k, v)
      return v < 0 ? -1 : v
    },
  }
}

afterEach(() => {
  vi.unstubAllGlobals()
})

describe('UpstashRestStore transport', () => {
  it('strips a trailing slash and sends the bearer token on every call', async () => {
    const seen: { url: string; headers: Record<string, string> }[] = []
    vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
      seen.push({ url: String(url), headers: init.headers as Record<string, string> })
      return { ok: true, json: async () => ({ result: 'OK' }) }
    })
    const store = newStore()
    await store.put(challenge('n-1'), 60)
    expect(seen[0]!.url.startsWith('https://example.upstash.io/set/')).toBe(true)
    expect(seen[0]!.headers.Authorization).toBe('Bearer tok')
  })

  it('flips available to false after a transport failure and back after a success', async () => {
    vi.stubGlobal('fetch', async () => {
      throw new Error('ECONNREFUSED')
    })
    const store = newStore()
    expect(store.available).toBe(true)
    expect(await store.get('n-1')).toBeNull()
    expect(store.available).toBe(false)

    vi.stubGlobal('fetch', async () => ({ ok: true, json: async () => ({ result: null }) }))
    expect(await store.get('n-1')).toBeNull()
    expect(store.available).toBe(true)
  })

  it('treats a non-2xx response as unavailable', async () => {
    scriptFetch([{ ok: false }])
    const store = newStore()
    expect(await store.get('n-1')).toBeNull()
    expect(store.available).toBe(false)
  })
})

describe('UpstashRestStore wire contract', () => {
  it('put sends SET ... EX ... NX so a nonce can never be overwritten', async () => {
    const { urls } = scriptFetch([{ ok: true, result: 'OK' }])
    await newStore().put(challenge('n-1'), 60)
    expect(urls[0]).toContain('/set/c402%3Achallenge%3An-1/')
    expect(urls[0]).toContain('EX=60')
    expect(urls[0]).toContain('NX=true')
  })

  it('put throws "already exists" when SET NX answers nil on a healthy store', async () => {
    scriptFetch([{ ok: true, result: null }])
    await expect(newStore().put(challenge('n-1'), 60)).rejects.toThrow(/already exists/)
  })

  it('put reports an outage, not a duplicate nonce, when the call fails', async () => {
    vi.stubGlobal('fetch', async () => {
      throw new Error('ECONNREFUSED')
    })
    await expect(newStore().put(challenge('n-1'), 60)).rejects.toThrow(/store unavailable/)
  })

  it('claimOnce sends SET ... EX ... NX and returns true on OK', async () => {
    const { urls } = scriptFetch([{ ok: true, result: 'OK' }])
    expect(await newStore().claimOnce('n-1', 60)).toBe(true)
    expect(urls[0]).toContain('/set/c402%3Apaid%3An-1/')
    expect(urls[0]).toContain('NX=true')
    expect(urls[0]).toContain('EX=60')
  })

  it('claimOnce returns false when SET NX answers nil on a healthy store (already claimed)', async () => {
    scriptFetch([{ ok: true, result: null }])
    const store = newStore()
    expect(await store.claimOnce('n-1', 60)).toBe(false)
    expect(store.available).toBe(true)
  })

  it('claimOnce throws on a transport failure instead of reporting a lost claim', async () => {
    vi.stubGlobal('fetch', async () => {
      throw new Error('ECONNREFUSED')
    })
    const store = newStore()
    await expect(store.claimOnce('n-1', 60)).rejects.toThrow(/claim store unavailable/)
    expect(store.available).toBe(false)
  })

  it('claimOnce throws on a non-2xx response instead of reporting a lost claim', async () => {
    scriptFetch([{ ok: false }])
    await expect(newStore().claimOnce('n-1', 60)).rejects.toThrow(/claim store unavailable/)
  })

  it('releaseClaim deletes the paid key (idempotent DEL)', async () => {
    const { urls } = scriptFetch([{ ok: true, result: 0 }])
    await newStore().releaseClaim('n-1')
    expect(urls[0]).toContain('/del/c402%3Apaid%3An-1')
  })

  it('get parses a stored challenge and rejects a corrupt record', async () => {
    scriptFetch([
      { ok: true, result: JSON.stringify(challenge('n-1')) },
      { ok: true, result: '{not json' },
    ])
    const store = newStore()
    expect((await store.get('n-1'))?.nonce).toBe('n-1')
    expect(await store.get('n-1')).toBeNull()
  })

  it('patch merges the fields into the stored challenge with a fresh TTL', async () => {
    const { urls } = scriptFetch([
      { ok: true, result: JSON.stringify(challenge('n-1')) },
      { ok: true, result: 'OK' },
    ])
    await newStore().patch('n-1', { paid: true, settledTransactionId: 'tx-1' }, 120)
    expect(urls[1]).toContain('/set/c402%3Achallenge%3An-1/')
    expect(urls[1]).toContain('EX=120')
    const written = JSON.parse(decodeURIComponent(urls[1]!.split('/').pop()!.split('?')[0]!)) as Challenge
    expect(written.paid).toBe(true)
    expect(written.settledTransactionId).toBe('tx-1')
  })

  it('incr increments and resets the TTL', async () => {
    const { urls } = scriptFetch([
      { ok: true, result: 50 },
      { ok: true, result: 1 },
    ])
    expect(await newStore().incr('c402:credits:key-1', 50, 90)).toBe(50)
    expect(urls[0]).toContain('/incrby/c402%3Acredits%3Akey-1/50')
    expect(urls[1]).toContain('/expire/c402%3Acredits%3Akey-1/90')
  })

  it('incr returns null when the store is unavailable', async () => {
    scriptFetch([{ ok: false }])
    expect(await newStore().incr('k', 1, 90)).toBeNull()
  })

  it('setJson / getJson round-trip through the REST API', async () => {
    const { urls } = scriptFetch([
      { ok: true, result: 'OK' },
      { ok: true, result: JSON.stringify({ a: 1 }) },
      { ok: true, result: 'not json' },
    ])
    const store = newStore()
    await store.setJson('c402:outstanding:key-1', { n1: 1 }, 60)
    expect(urls[0]).toContain('/set/c402%3Aoutstanding%3Akey-1/')
    expect(await store.getJson<{ a: number }>('c402:outstanding:key-1')).toEqual({ a: 1 })
    expect(await store.getJson('c402:outstanding:key-1')).toBeNull()
  })

  it('getNumber parses a numeric reply and returns null for a miss', async () => {
    scriptFetch([
      { ok: true, result: 42 },
      { ok: true, result: null },
    ])
    const store = newStore()
    expect(await store.getNumber('k')).toBe(42)
    expect(await store.getNumber('k')).toBeNull()
  })
})

describe('outage during the settlement claim', () => {
  it('regression: a store outage on claimOnce is store_unavailable, not claim_lost', async () => {
    // get() succeeds, then the store dies before SET NX. Answering claim_lost
    // would tell the provider the delivery was handled and drop the payment.
    const store = new UpstashRestStore({ url: 'https://example.upstash.io', token: 't' })
    vi.stubGlobal('fetch', async (url: string) => {
      if (String(url).includes('/get/')) {
        return { ok: true, json: async () => ({ result: JSON.stringify(challenge('nonce-0001')) }) }
      }
      throw new Error('ECONNREFUSED')
    })

    const result = await settleAndGrant({
      store,
      ledger: new StoreCreditLedger(store),
      event: eventFor('nonce-0001'),
    })

    expect(result.ok).toBe(false)
    if (!result.ok) expect(result.reason).toBe('store_unavailable')
  })

  it('regression: a store that returns false while unavailable is store_unavailable', async () => {
    // Any store can report `false` without throwing; a store that says it is
    // unavailable must not be read as a lost race.
    const base = new UpstashRestStore({ url: 'https://example.upstash.io', token: 't' })
    const store = {
      available: false,
      put: base.put.bind(base),
      get: async () => challenge('nonce-0001'),
      patch: base.patch.bind(base),
      claimOnce: async () => false,
      releaseClaim: base.releaseClaim.bind(base),
      incr: base.incr.bind(base),
      getNumber: base.getNumber.bind(base),
      setJson: base.setJson.bind(base),
      getJson: base.getJson.bind(base),
    }

    const result = await settleAndGrant({ store, ledger: memoryLedger(), event: eventFor('nonce-0001') })
    expect(result.ok).toBe(false)
    if (!result.ok) expect(result.reason).toBe('store_unavailable')
  })

  it('a genuine lost race still reports claim_lost on a healthy store', async () => {
    const base = new UpstashRestStore({ url: 'https://example.upstash.io', token: 't' })
    const store = {
      available: true,
      put: base.put.bind(base),
      get: async () => challenge('nonce-0001'),
      patch: base.patch.bind(base),
      claimOnce: async () => false,
      releaseClaim: base.releaseClaim.bind(base),
      incr: base.incr.bind(base),
      getNumber: base.getNumber.bind(base),
      setJson: base.setJson.bind(base),
      getJson: base.getJson.bind(base),
    }

    const result = await settleAndGrant({ store, ledger: memoryLedger(), event: eventFor('nonce-0001') })
    expect(result.ok).toBe(false)
    if (!result.ok) expect(result.reason).toBe('claim_lost')
  })
})
