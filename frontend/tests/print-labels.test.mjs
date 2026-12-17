import test from 'node:test'
import assert from 'node:assert/strict'
import { printLabels } from '../app/utils/printLabels.ts'

test('printing uses a temporary HTML frame, does not download and rejects PDF', async () => {
  await assert.rejects(() => printLabels(new Blob(['%PDF'], {type:'application/pdf'})))
  let prints = 0, removed = 0, after
  const frame = {
    style:{},
    setAttribute(){},
    contentDocument:{querySelector(){return {}}},
    contentWindow:{
      addEventListener(name, callback){assert.equal(name,'afterprint'); after=callback},
      focus(){},
      print(){prints++; assert.match(frame.srcdoc, /^<!doctype html>/); after()}
    },
    remove(){removed++}
  }
  globalThis.window = { setTimeout, clearTimeout }
  globalThis.document = {
    createElement(tag){assert.equal(tag,'iframe');return frame},
    body:{appendChild(node){assert.equal(node,frame);node.onload()}}
  }
  try {
    await printLabels(new Blob(['<!doctype html><svg></svg>'], {type:'text/html'}))
    assert.equal(prints,1)
    assert.equal(removed,1)
  } finally {delete globalThis.window;delete globalThis.document}
})
