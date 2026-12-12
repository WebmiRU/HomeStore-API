import type { Ref } from 'vue'
type AccessEntity = { rights?: string[]; is_owner?: boolean; can_create?: boolean; can_edit?: boolean; can_move?: boolean; can_delete?: boolean; can_catalog?: boolean; can_stock?: boolean; can_replenish?:boolean; can_writeoff?:boolean; can_correct?:boolean; can_return?:boolean }
const flags = ['rights','is_owner','can_create','can_edit','can_move','can_delete','can_catalog','can_stock','can_replenish','can_writeoff','can_correct','can_return'] as const
function signature(e:AccessEntity) {
  return JSON.stringify(flags.map(k=>k==='rights' ? [...(e.rights??[])].sort() : e[k]))
}
// Refresh only permission flags, never overwrite a dirty edit form. The API
// still checks every mutation, so this is not an authorization boundary.
export function useAccessRefresh<T extends AccessEntity>(
  entity:Ref<T|null>, loading:Ref<boolean>, saving:Ref<boolean>,
  fetchEntity:()=>Promise<T>, lost:()=>void, changed:(next:T,previous:T)=>void,
) {
  const single = useState<boolean>('single-user-mode',()=>false)
  let timer:ReturnType<typeof setInterval>|undefined
  let active=false
  let busy=false
  async function refresh() {
    if(!active||single.value||loading.value||saving.value||!entity.value||busy||document.visibilityState==='hidden')return
    const previous=entity.value
    busy=true
    try {
      const next=await fetchEntity()
      if(!active||entity.value!==previous||saving.value)return
      if(signature(previous)!==signature(next)){
        // Keep content and form state; only replace the capability projection.
        const patch=Object.fromEntries(flags.map(k=>[k,next[k]]))
        entity.value={...previous,...patch}
        changed(next,previous)
      }
    } catch(e:any) {
      if(!active||entity.value!==previous)return
      const status=e?.response?.status??e?.statusCode??e?.status
      if(status===403||status===404){entity.value=null;lost()}
    } finally {busy=false}
  }
  onMounted(()=>{
    active=true
    window.addEventListener('focus',refresh)
    document.addEventListener('visibilitychange',refresh)
    window.addEventListener('homestore-access-denied',refresh)
    timer=setInterval(refresh,15000)
  })
  onBeforeUnmount(()=>{
    active=false
    window.removeEventListener('focus',refresh)
    document.removeEventListener('visibilitychange',refresh)
    window.removeEventListener('homestore-access-denied',refresh)
    if(timer!==undefined)clearInterval(timer)
  })
  return refresh
}
