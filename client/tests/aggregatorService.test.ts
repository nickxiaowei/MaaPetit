import { describe, expect, it, vi, afterEach } from 'vitest';
import { aggregatorFetch, aggregatorCacheStatus, aggregatorClearCache, aggregatorMutate, aggregatorWindowKey, aggregatorWindowStartMs, nextVegetableResetMs, mergeVegetablePlayers, normalizeAggregatorRequest, normalizeAggregatorMutation, parseCropsData, sanitizeAggregatorData, filterAggregatorWindowItems, normalizeStarCode, isValidStarCode, isValidGameUid, isValidCropPrice, CROP_PRICE_RANGES, getAggregatorClientToken, getAggregatorIdentity, setAggregatorIdentity, getAggregatorOwnerTokens, setAggregatorOwnerToken, clearAggregatorOwnerTokens, getHiddenConsignmentIds, setConsignmentHidden, splitShopItemNames } from '../src/services/aggregatorService';
import type { AggregatorEndpoint, AggregatorMutateRequest } from '../src/types/aggregator';

const bridge = vi.hoisted(() => ({ invoke: vi.fn(), apiGet: vi.fn(), apiPost: vi.fn(), isTauri: vi.fn(() => false) }));
vi.mock('@tauri-apps/api/core', () => ({ invoke: bridge.invoke }));
vi.mock('@/utils/backendApi', () => ({ apiGet: bridge.apiGet, apiPost: bridge.apiPost }));
vi.mock('@/utils/paths', () => ({ isTauri: bridge.isTauri }));
afterEach(() => { vi.unstubAllGlobals(); bridge.invoke.mockClear(); vi.restoreAllMocks(); bridge.isTauri.mockReturnValue(false); });
const body = { data: { items: [{ id: 1, owner_token: 'secret', nested: [{ access_token: 'secret', name: 'safe' }] }], pagination: { total: '1' } } };
const identity = { starCode: 'ab12cd34', authorName: 'fixture', authorUid: '123456789', authorClientToken: 'fixture-client' };
const mutationCases: { request: AggregatorMutateRequest; method: string; path: string }[] = [
  { request: { action: 'create_shop_items_batch', data: { ...identity, itemNames: ['one', 'two', 'one'], ignored: 'remove' } }, method: 'POST', path: '/shop/shop/items/batch' },
  { request: { action: 'close_shop_item', id: 'item_1', data: { ownerToken: 'fixture-owner' } }, method: 'POST', path: '/shop/shop/items/item_1/close' },
  { request: { action: 'create_vegetable_price', data: { ...identity, gameUid: '123456789', type: 'vegetable_price', title: 'fixture', content: '', additionalData: { cropName: '小麦', price: 24, unit: '碎钱' } } }, method: 'POST', path: '/tickets' },
  { request: { action: 'delete_vegetable_price', id: 'item_1', data: { ownerToken: 'fixture-owner' } }, method: 'DELETE', path: '/tickets/item_1' },
  { request: { action: 'create_featured_flowers', data: { items: [{ flower: 'rose', starCode: 'ab12cd34' }] } }, method: 'POST', path: '/featured-flowers' },
  { request: { action: 'create_consignment_items_batch', data: { items: [{ ...identity, itemName: 'one', itemCount: 2 }], authorClientToken: 'fixture-client' } }, method: 'POST', path: '/shop/consignment/items/batch' },
  { request: { action: 'delete_consignment_item', id: 'item_1', data: { ownerToken: 'fixture-owner' } }, method: 'POST', path: '/shop/consignment/items/item_1/delete' },
  { request: { action: 'mark_consignment_sold_out', id: 'item_1', data: { clientToken: 'fixture-client' } }, method: 'POST', path: '/shop/consignment/items/item_1/sold-out' },
  { request: { action: 'create_wanted_item', data: { ...identity, itemName: 'one', itemCount: 2, clientToken: 'fixture-client' } }, method: 'POST', path: '/shop/wanted/items' },
  { request: { action: 'close_wanted_item', id: 'item_1', data: { ownerToken: 'fixture-owner' } }, method: 'POST', path: '/shop/wanted/items/item_1/close' },
  { request: { action: 'offer_wanted_help', id: 'item_1', data: { starCode: 'ab12cd34', uid: '123456789', name: 'fixture', note: '', clientToken: 'fixture-client' } }, method: 'POST', path: '/shop/wanted/items/item_1/offer' },
  { request: { action: 'withdraw_wanted_offer', id: 'item_1', data: { clientToken: 'fixture-client' } }, method: 'POST', path: '/shop/wanted/items/item_1/offer/withdraw' },
  { request: { action: 'claim_wanted_offer', id: 'item_1', data: { ownerToken: 'fixture-owner', offerId: 'offer-1' } }, method: 'POST', path: '/shop/wanted/items/item_1/claim' },
  { request: { action: 'like_item', id: 'item_1', data: { targetType: 'shop', likerToken: 'fixture-like' } }, method: 'POST', path: '/shop/items/shop/item_1/like' },
  { request: { action: 'track_shop_hot_keyword', data: { keyword: 'fixture', type: 'search' } }, method: 'POST', path: '/shop/shop/items/hot/track' },
];

describe('v2 reset and read safety', () => {
  it('filters old timestamps, preserves exact boundary and keeps rolling channels', () => {
    const now = Date.parse('2026-12-08T12:00:00+08:00');
    const data = { items: [{ id: 1, published_at: '2026-12-08T11:59:59+08:00' }, { id: 2, published_at: '2026-12-08T12:00:00+08:00' }, { id: 3, created_at: '2026-12-08 11:59:59' }, { id: 4, created_at: '2026-12-08 12:00:00' }, { id: 5, published_at: 'bad', created_at: '2026-12-08T04:00:00Z' }, { id: 6, created_at: 'bad' }], pagination: { total: 6, limit: 30 } };
    expect(filterAggregatorWindowItems('vegetable_prices', data, now)).toMatchObject({ items: [{ id: 2 }, { id: 4 }, { id: 5 }, { id: 6 }], pagination: { total: 4 } });
    expect(filterAggregatorWindowItems('wanted_items', data, now)).toBe(data);
    for (const endpoint of ['wanted_items', 'featured_flowers', 'consignment_items'] as const) expect(aggregatorWindowKey(endpoint, now)).toBe('');
    expect(aggregatorWindowStartMs('vegetable_prices', now)).toBe(now);
    expect(nextVegetableResetMs(now)).toBe(Date.parse('2026-12-08T20:00:00+08:00'));
    expect(nextVegetableResetMs(Date.parse('2026-12-08T20:00:00+08:00'))).toBe(Date.parse('2026-12-09T12:00:00+08:00'));
  });
  it('validates request fields and every like target', () => {
    for (const target of ['shop', 'consignment', 'wanted', 'vegetable_price']) {
      const path = normalizeAggregatorMutation({ action: 'like_item', id: 'id', data: { targetType: target, likerToken: 'fixture' } }).path;
      expect(path).toBe(target === 'vegetable_price' ? '/tickets/id/like' : `/shop/items/${target}/id/like`);
    }
    expect(() => normalizeAggregatorMutation({ action: 'create_shop_items_batch', data: { ...identity, itemNames: [] } })).toThrow();
    expect(() => normalizeAggregatorMutation({ action: 'create_shop_items_batch', data: { ...identity, authorUid: '123', itemNames: ['one'] } })).toThrow();
    expect(() => normalizeAggregatorMutation({ action: 'create_vegetable_price', data: { ...mutationCases[2].request.data, additionalData: { cropName: '小麦', price: 25, unit: '碎钱' } } })).toThrow();
    expect(() => normalizeAggregatorMutation({ action: 'evil' as 'like_item', data: {} })).toThrow('Unknown');
  });
});

describe('local identity and ownership helpers', () => {
  it('normalizes star code, UID, names and crop range boundaries', () => {
    expect(normalizeStarCode(' ab12-cd34 xx ')).toBe('AB12CD34'); expect(isValidStarCode('12345678')).toBe(false); expect(isValidStarCode('AB12CD34')).toBe(true);
    expect(isValidGameUid('123456789')).toBe(true); expect(isValidGameUid('')).toBe(true); expect(isValidGameUid('123')).toBe(false);
    for (const [crop, [min, max]] of Object.entries(CROP_PRICE_RANGES)) { expect(isValidCropPrice(crop, min)).toBe(true); expect(isValidCropPrice(crop, max)).toBe(true); expect(isValidCropPrice(crop, min - 1)).toBe(false); expect(isValidCropPrice(crop, max + 1)).toBe(false); }
    expect(isValidCropPrice('unknown', 0)).toBe(true); expect(isValidCropPrice('unknown', 49)).toBe(false); expect(isValidCropPrice('__proto__', 12)).toBe(true);
    expect(splitShopItemNames('one,two\none，three')).toEqual(['one', 'two', 'three']);
  });
  it('remembers identity/clientToken, scopes owners by window and remembers hidden consignments', () => {
    const storage = new Map<string, string>(); vi.stubGlobal('localStorage', { getItem: (key: string) => storage.get(key) ?? null, setItem: (key: string, value: string) => storage.set(key, value) });
    vi.stubGlobal('crypto', { getRandomValues: (bytes: Uint8Array) => { bytes.fill(42); return bytes; } });
    try {
      expect(getAggregatorClientToken()).toBe(getAggregatorClientToken());
      expect(setAggregatorIdentity({ starCode: 'ab12cd34', authorName: ' fixture ', authorUid: '123456789' })).toEqual({ starCode: 'AB12CD34', authorName: 'fixture', authorUid: '123456789' });
      expect(getAggregatorIdentity().starCode).toBe('AB12CD34'); expect(() => setAggregatorIdentity({ starCode: '12345678', authorName: '', authorUid: '' })).toThrow();
      const now = Date.parse('2026-12-08T11:59:59+08:00');
      setAggregatorOwnerToken('vegetable_prices', 'id', 'fixture-owner', now); expect(getAggregatorOwnerTokens('vegetable_prices', now)).toEqual({ id: 'fixture-owner' }); expect(getAggregatorOwnerTokens('vegetable_prices', now + 1000)).toEqual({});
      setAggregatorOwnerToken('wanted_items', 'id', 'fixture-owner', now); expect(getAggregatorOwnerTokens('wanted_items', now + 86_400_000)).toEqual({ id: 'fixture-owner' }); clearAggregatorOwnerTokens('wanted_items', now); expect(getAggregatorOwnerTokens('wanted_items', now)).toEqual({});
      setConsignmentHidden('id', true); setConsignmentHidden('id', true); expect(getHiddenConsignmentIds()).toEqual(['id']); setConsignmentHidden('id', false); expect(getHiddenConsignmentIds()).toEqual([]);
    } finally { vi.unstubAllGlobals(); }
  });
});

describe('aggregator normalization', () => {
  it('limits paths to seven endpoints and trims only their allowed parameters', () => {
    expect(() => normalizeAggregatorRequest({ endpoint: 'https://evil.test' as AggregatorEndpoint })).toThrow();
    expect(() => normalizeAggregatorRequest({ endpoint: '__proto__' as AggregatorEndpoint })).toThrow();
    const n = normalizeAggregatorRequest({ endpoint: 'shop_items', page: 9999, limit: 9999, search: '字'.repeat(80), crop: 'ignored' });
    expect(n.query).toEqual({ limit: '50', page: '1000', search: '字'.repeat(64) });
    expect(normalizeAggregatorRequest({ endpoint: 'shop_items' }).key).toBe(normalizeAggregatorRequest({ endpoint: 'shop_items', page: 1, limit: 24, crop: 'ignored', forceRefresh: true }).key);
    expect(() => normalizeAggregatorRequest({ endpoint: 'vegetable_prices', sort: 'evil' as 'price' })).toThrow();
  });
  it('recursively strips token fields and normalizes totals without mutating input', () => {
    const result = sanitizeAggregatorData(body) as typeof body;
    expect(result.data.items[0]).toEqual({ id: 1, nested: [{ name: 'safe' }] });
    expect(result.data.pagination.total).toBe(1);
    expect(body.data.items[0].owner_token).toBe('secret');
  });
  it('matches all UTC+8 boundaries including the previous evening', () => {
    const e = 'vegetable_prices';
    expect(aggregatorWindowKey(e, Date.parse('2026-12-08T05:59:59+08:00'))).toBe('2026-12-07#20');
    expect(aggregatorWindowKey(e, Date.parse('2026-12-08T06:00:00+08:00'))).toBe('2026-12-07#20');
    expect(aggregatorWindowKey(e, Date.parse('2026-12-08T12:00:00+08:00'))).toBe('2026-12-08#12');
    expect(aggregatorWindowKey(e, Date.parse('2026-12-08T20:00:00+08:00'))).toBe('2026-12-08#20');
    expect(aggregatorWindowKey('shop_items', Date.parse('2026-12-08T05:59:59+08:00'))).toBe('2026-12-07');
  });
});

describe('crop data helpers and production transport', () => {
  it('parses crops_data formats and merges by stable player identity', () => {
    expect(parseCropsData('辣椒:19, 小麦：12')).toEqual([{ crop: '辣椒', price: 19 }, { crop: '小麦', price: 12 }]);
    expect(parseCropsData('{"辣椒":19}')).toEqual([{ crop: '辣椒', price: 19 }]);
    const result = mergeVegetablePlayers([{ id: 1, author_uid: '1', crops_data: '辣椒:19' }, { id: 2, author_uid: '1', crops_data: '小麦:12' }, { id: 3, author_name: 'same' }, { id: 4, author_name: 'same' }]);
    expect(result).toHaveLength(3); expect(result[0].crops).toHaveLength(2);
  });
  it('uses only desktop IPC for public queries by default and blocks private data', async () => {
    vi.stubGlobal('localStorage', { getItem: () => null });
    bridge.isTauri.mockReturnValue(true);
    const request = { endpoint: 'shop_items' as const, search: 'tea' };
    await aggregatorFetch(request);
    expect(bridge.invoke).toHaveBeenCalledWith('aggregator_fetch', { request });
    await expect(aggregatorFetch({ ...request, ownerToken: 'private' })).rejects.toThrow('Public');
    await expect(aggregatorFetch({ endpoint: 'my_posts' })).rejects.toThrow('Public');
    for (const { request: write } of mutationCases) await expect(aggregatorMutate(write)).rejects.toThrow('Offline');
    expect(bridge.invoke).toHaveBeenCalledTimes(1);
  });
  it.each([true, false])('never contacts the aggregator when disabled on desktop=%s', async desktop => {
    vi.stubGlobal('localStorage', { getItem: () => 'off' });
    bridge.isTauri.mockReturnValue(desktop);
    const fetcher = vi.spyOn(globalThis, 'fetch');
    await expect(aggregatorFetch({ endpoint: 'shop_items' })).rejects.toThrow('Offline');
    for (const { request } of mutationCases) await expect(aggregatorMutate(request)).rejects.toThrow('Offline');
    await expect(aggregatorCacheStatus()).rejects.toThrow('Offline');
    await expect(aggregatorClearCache()).rejects.toThrow('Offline');
    for (const transport of [fetcher, bridge.invoke, bridge.apiGet, bridge.apiPost]) {
      expect(transport).not.toHaveBeenCalled();
    }
  });
});
