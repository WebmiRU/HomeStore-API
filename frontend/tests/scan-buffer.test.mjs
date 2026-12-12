import assert from 'node:assert/strict'
import test from 'node:test'
import { ScanBuffer, enqueueScan, completeScan } from '../app/utils/scanBuffer.ts'

test('two consecutive identical Enter-delimited codes remain two scans', () => {
  const b = new ScanBuffer()
  for (let i = 0; i < 2; i++) {
    for (const char of '4607131330097') b.append(char)
    assert.equal(b.pending, true)
    assert.deepEqual(b.finish(), { code: '4607131330097', overflow: false })
  }
  assert.equal(b.pending, false)
  assert.deepEqual(b.finish(), { code: null, overflow: false })
})

test('short and oversized frames cannot become valid truncated codes', () => {
  const b = new ScanBuffer()
  b.append('1234567')
  assert.deepEqual(b.finish(), { code: null, overflow: false })
  b.append('x'.repeat(256))
  assert.equal(b.finish().code.length, 256)
  b.append('x'.repeat(256))
  b.append('y')
  b.append('z'.repeat(10))
  assert.equal(b.pending, true)
  assert.deepEqual(b.finish(), { code: null, overflow: true })
  b.append('12345678')
  assert.equal(b.finish().code, '12345678')
})

test('FIFO retains repeated values and does not acknowledge the wrong scan', () => {
  const queue = []
  const a = { code: '12345678', actor: '1' }
  const b = { ...a }
  const c = { code: '87654321', actor: '1', mode: 'writeoff' }
  assert.ok(enqueueScan(queue, a))
  assert.ok(enqueueScan(queue, b))
  assert.ok(enqueueScan(queue, c))
  assert.equal(completeScan(queue, b), false)
  assert.deepEqual(queue, [a, b, c])
  assert.equal(completeScan(queue, a), true)
  assert.equal(completeScan(queue, a), false)
  assert.equal(completeScan(queue, b), true)
  assert.equal(queue[0], c)
  assert.equal(completeScan(queue, c), true)
  assert.equal(queue.length, 0)
})

test('full queue rejects the new event without overwriting an earlier scan', () => {
  const queue = []
  for (let i = 0; i < 1000; i++) {
    assert.ok(enqueueScan(queue, { code: String(i).padStart(8, '0'), actor: '1' }))
  }
  const original = [...queue]
  assert.equal(enqueueScan(queue, { code: '99999999', actor: '1' }), false)
  assert.deepEqual(queue, original)
  assert.ok(completeScan(queue, queue[0]))
  assert.ok(enqueueScan(queue, { code: '99999999', actor: '1' }))
})
