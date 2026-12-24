import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { storagePaths, storageEmptyOption, searchStorageOptions, initialStorageOption, stepStorageOption } from '../app/utils/storageSearchOptions.ts'

const shelf = (id, title, parent_id, warehouse) => ({ id, title, parent_id, warehouse })
test('paths include inherited warehouse, nested parents and visible ancestors without selecting them', () => {
  const root = shelf(1, 'Шкаф', null, {title:'Гараж'})
  const parent = shelf(2, 'Полка 2', 1)
  const child = shelf(3, 'Ящик 10', 2)
  const paths = storagePaths([child, root, parent])
  assert.equal(paths.get(3), 'Гараж / Шкаф / Полка 2 / Ящик 10')
  const partial = storagePaths([{...child, parents:[root,parent]}])
  assert.deepEqual([...partial], [[3, 'Гараж / Шкаф / Полка 2 / Ящик 10']])
  assert.equal(storagePaths([shelf(8,'A',9),shelf(9,'B',8)]).get(8),'B / A')
})

const options = [
  { id: 10, title: 'Ящик 10', path: 'Гараж / Полка / Ящик 10' },
  { id: 2, title: 'Ящик 2', path: 'Гараж / Полка / Ящик 2' },
  { id: 3, title: 'Ящик 3', path: 'Гараж / Полка / Ящик 3', disabled:true },
  storageEmptyOption('Нет'),
]
test('search combines terms across a full path and sorts numbers naturally', () => {
  assert.deepEqual(searchStorageOptions(options,'ЯЩИК гараж').map(o=>o.id), [2,3,10])
  assert.deepEqual(searchStorageOptions(options,'').map(o=>o.id),[null,2,3,10])
  assert.deepEqual(searchStorageOptions(options,'не существует'),[])
})
test('keyboard can select null and skips disabled options, even after filtering', () => {
  const sorted = searchStorageOptions(options,'')
  assert.equal(initialStorageOption(sorted,null),null)
  assert.equal(initialStorageOption(sorted,10),10)
  assert.equal(initialStorageOption(sorted,3),null)
  assert.equal(stepStorageOption(sorted,null,1),2)
  assert.equal(stepStorageOption(sorted,2,1),10)
  assert.equal(stepStorageOption(sorted,10,-1),2)
  assert.equal(stepStorageOption(sorted,2,-1),null)
  const disabledOnly = searchStorageOptions(options,'ящик 3')
  assert.equal(initialStorageOption(disabledOnly),undefined)
  assert.equal(stepStorageOption(disabledOnly,undefined,1),undefined)
})
test('all storage-choice forms use the shared component', () => {
  for (const path of ['pages/items/create.vue','pages/items/[id]/index.vue','pages/items/index.vue',
    'pages/stores/create.vue','pages/stores/[id]/index.vue','components/MassPlacementDialog.vue']) {
    const source = readFileSync(new URL('../app/'+path, import.meta.url),'utf8')
    assert.match(source, /<StorageSearchSelect\b/, path)
    assert.doesNotMatch(source, /<select[^>]*(?:form\.(?:store_id|parent_id)|storeFilter)/, path)
  }
})
