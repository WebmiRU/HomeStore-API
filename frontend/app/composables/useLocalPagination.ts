import type { Ref } from 'vue'
import { parsePageSize } from '~/utils/pageSize'
export function useLocalPagination<T>(rows: Ref<T[]>) {
  const size=ref(10)
  const requested=ref(1)
  const last=computed(()=>Math.max(1,Math.ceil(rows.value.length/size.value)))
  const page=computed(()=>Math.max(1,Math.min(last.value,requested.value)))
  const visible=computed(()=>rows.value.slice((page.value-1)*size.value,page.value*size.value))
  function go(n:number){requested.value=Math.max(1,Math.min(last.value,n))}
  function resize(n:number){size.value=parsePageSize(n);requested.value=1}
  watch(last,n=>{if(requested.value>n)requested.value=n})
  return {size,last,page,visible,go,resize}
}
