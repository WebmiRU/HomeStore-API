import test from 'node:test'
import assert from 'node:assert/strict'
import { itemPath, safeItemReturn, itemLink } from '../app/utils/itemReturn.ts'

test('list filters, search text, page and hash survive link construction', () => {
  for (const origin of ['/items?category_id=7&store_id=12&page=4', '/search?q=AL6-M&page=3', '/stores/5?tab=items#contents', '/inventory/session?id=12', '/?lookup=123456']) {
    const target = new URL(itemLink(42, origin), 'http://localhost')
    assert.equal(target.pathname, '/items/42')
    assert.equal(target.searchParams.get('returnTo'), origin)
    target.searchParams.set('tab', 'images')
    target.searchParams.set('tab', 'properties')
    assert.equal(safeItemReturn(target.searchParams.get('returnTo'), target.pathname), origin)
  }
})
test('direct link and unsafe or recursive return paths fall back', () => {
  for (const origin of [undefined, null, ['/', '/items'], '', 'https://other.invalid', '//other.invalid', '/\\other.invalid', '/%2fother.invalid', '/api/item', '/login?redirect=x', '/setup', '/items/42?tab=images', '/items/42/']) {
    assert.equal(safeItemReturn(origin, '/items/42'), null)
  }
  assert.equal(itemLink(42, '/items/42'), '/items/42')
  assert.equal(itemPath('/items/42/'), '/items/42')
  assert.equal(itemPath('/items/create'), null)
  assert.equal(safeItemReturn('/items/41', '/items/42'), '/items/41')
})
