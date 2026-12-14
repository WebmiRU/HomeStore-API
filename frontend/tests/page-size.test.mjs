import test from 'node:test'
import assert from 'node:assert/strict'
import { PAGE_SIZES, DEFAULT_PAGE_SIZE, parsePageSize } from '../app/utils/pageSize.ts'
test('the same five page sizes and default apply throughout the application',()=>{
  assert.deepEqual(PAGE_SIZES,[5,10,25,50,100])
  assert.equal(DEFAULT_PAGE_SIZE,10)
  for(const size of PAGE_SIZES){
    assert.equal(parsePageSize(size),size)
    assert.equal(parsePageSize(String(size)),size)
  }
  for(const invalid of [undefined,null,'',0,-1,'15','1000','NaN',[],['25'],true]){
    assert.equal(parsePageSize(invalid),10)
  }
})
