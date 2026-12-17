import test from 'node:test'
import assert from 'node:assert/strict'
import { queueNotice } from '../app/utils/labelQueue.ts'

test('queue progress and full sheets use actual printable labels', () => {
  for (const [count, full, remainder] of [[22,0,22],[24,1,0],[25,1,1],[50,2,2]]) {
    assert.deepEqual(queueNotice({labels_count:count,labels_per_sheet:24,full_sheets:full}),
      {ready:full>0,count,capacity:24,sheets:full,remainder})
  }
  assert.equal(queueNotice(null), null)
  assert.equal(queueNotice({labels_per_sheet:0}), null)
})
