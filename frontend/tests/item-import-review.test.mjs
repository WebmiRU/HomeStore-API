import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { parse, compileTemplate } from '@vue/compiler-sfc'

const source = readFileSync(new URL('../app/components/ItemPackExchange.vue', import.meta.url), 'utf8')
const { descriptor, errors } = parse(source)

test('import review distinguishes total, new cards and merges', () => {
  assert.deepEqual(errors, [])
  const template = descriptor.template.content
  const review = template.match(/<div class="review-stats">([\s\S]*?)<div class="review-row">/)[1]
  assert.match(review, /\{\{selectedCount\}\}.*item_packs\.review_items/)
  assert.match(review, /\{\{selectedCount-mergeCount\}\}.*item_packs\.review_created/)
  assert.match(review, /\{\{mergeCount\}\}.*item_packs\.review_merged/)
  assert.match(template, /duplicate_plan.*created:selectedCount-mergeCount,merged:mergeCount/)
  assert.match(descriptor.scriptSetup.content, /message\.value=t\('item_packs\.duplicate_summary',\{created:result\.created,merged:result\.merged/)
  assert.deepEqual(compileTemplate({source:template,filename:'ItemPackExchange.vue',id:'review'}).errors, [])
})

test('both locales distinguish planned and completed actions', () => {
  for (const lang of ['ru', 'en']) {
    const locale = JSON.parse(readFileSync(new URL('../public/locales/'+lang+'.json', import.meta.url), 'utf8'))
    assert.notEqual(locale['item_packs.duplicate_plan'], locale['item_packs.duplicate_summary'])
    assert.notEqual(locale['item_packs.review_items'], locale['item_packs.review_created'])
    assert.notEqual(locale['item_packs.review_created'], locale['item_packs.review_merged'])
    assert.doesNotMatch(locale['item_packs.confirm'], /без изменения существующих|do not change existing/i)
  }
})
