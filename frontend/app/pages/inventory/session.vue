<template>
  <main class="inventory-page">
    <NuxtLink to="/inventory">{{t('inventory.back')}}</NuxtLink>
    <h3>{{t('inventory.title')}}<span v-if="data"> — {{data.title}}</span></h3>
    <p v-if="loading">{{t('inventory.loading')}}</p>
    <p v-if="loadError" role="alert">{{loadError}} <button @click="init">{{t('inventory.retry')}}</button></p>
    <template v-if="data">
      <div class="summary"><span>{{t('inventory.rows')}}: {{data.entries.length}}</span><span>{{t('inventory.found')}}: {{found}}</span><span>{{t('inventory.missing')}} / {{t('inventory.shortage')}}: {{missing}}</span><span>{{t('inventory.additional')}}: {{extras}}</span></div>
      <p>{{t('inventory.no_stock_change')}}</p>
      <template v-if="!data.finished_at">
        <fieldset><legend>{{t('inventory.method')}}</legend><label><input v-model="mode" type="radio" value="presence"> {{t('inventory.presence')}}</label><label><input v-model="mode" type="radio" value="quantity"> {{t('inventory.quantity')}}</label></fieldset>
        <p>{{t('inventory.scan_hint')}} {{t('inventory.switch_hint')}}</p>
        <form class="scan" @submit.prevent="submitCode"><input v-model="code" :placeholder="t('inventory.scan')" autocomplete="off" maxlength="256"><button type="submit">{{t('inventory.scan')}}</button></form>
        <div class="controls"><button :disabled="!data.id||busy||queue.length>0" @click="enqueue('undo')">{{t('inventory.undo')}}</button><label><input v-model="display" type="radio" value="strike"> {{t('inventory.strike')}}</label><label><input v-model="display" type="radio" value="hide"> {{t('inventory.hide')}}</label></div>
      </template>
      <div v-else class="controls"><strong>{{t('inventory.finished')}}</strong><button v-for="f in filters" :key="f" @click="select(f)">{{t('inventory.'+f as TranslationKey)}}</button><span>{{t('inventory.selected')}}: {{selected.size}}</span></div>
      <section v-for="g in groups" :key="g.key" class="group" :style="{marginInlineStart:Math.min(g.depth,8)*14+'px'}">
        <h4>{{g.title}}</h4>
        <div v-for="e in g.entries" :key="e.entry_key" class="entry" :class="{struck:!data.finished_at&&display==='strike'&&entryStatus(e)==='found'}">
          <input v-if="data.finished_at" type="checkbox" :disabled="!eligible(e)" :checked="selected.has(e.entry_key)" @change="toggle(e.entry_key)">
          <InventoryStatusIcon :status="entryStatus(e)"/>
          <div class="item"><NuxtLink v-if="e.item_id" :to="'/items/'+e.item_id">{{e.title}}</NuxtLink><span v-else>{{e.title}}</span><small>{{t('inventory.'+entryStatus(e) as TranslationKey)}} · {{t('inventory.'+e.method as TranslationKey)}}<span v-if="data.resolved?.includes(e.entry_key)"> · {{t('inventory.resolved')}}</span></small></div>
          <div class="quantity" :title="t('inventory.actual')+' / '+t('inventory.expected')">{{e.actual}} / {{e.kind==='expected'?(e.expected??'—'):0}}</div>
          <button v-if="!data.finished_at" :disabled="busy||queue.length>0" @click="manual(e)">{{t('inventory.manual')}}</button>
        </div>
      </section>
      <footer>
        <template v-if="data.finished_at"><button :disabled="!selected.size||resolving" @click="resolve('delete')">{{t('inventory.delete_selected')}}</button><button :disabled="!selected.size||resolving" @click="resolve('move')">{{t('inventory.move_selected')}}</button><button :disabled="!selected.size||resolving" @click="resolve('detach')">{{t('inventory.detach_selected')}}</button><button :disabled="!selected.size||resolving" @click="resolve('correct')">{{t('inventory.correct_selected')}}</button><button :disabled="selected.size!==1||resolving" @click="resolve('remove_code')">{{t('inventory.remove_codes')}}</button><p v-if="resolutionError" role="alert">{{resolutionError}}</p></template>
        <p v-if="localError" role="alert">{{t('inventory.local_error')}}</p>
        <p v-if="saveError" role="alert">{{t('inventory.save_error')}} {{saveError}}</p>
        <p v-if="queue.length">{{t('inventory.pending')}}: {{queue.length}}</p>
        <p v-else-if="!data.finished_at&&data.id">{{t('inventory.saved')}}</p>
        <p v-if="busy">{{t('inventory.saving')}}</p>
        <button v-if="saveError&&queue.length" :disabled="busy" @click="drain">{{t('inventory.retry')}}</button>
        <button v-if="rejected&&queue.length" :disabled="busy" @click="discard">{{t('inventory.discard')}}</button>
        <button v-if="!data.finished_at" :disabled="!data.id||busy||queue.length>0" @click="finish">{{t('inventory.finish')}}</button>
        <button v-if="data.id" class="inventory-delete" :disabled="busy||resolving||deleting||queue.length>0" @click="removeCheck"><img src="/img/icon/delete.svg" alt="" /> {{t('inventory.delete_check')}}</button>
      </footer>
    </template>
  </main>
</template>
<script setup lang="ts">
import type { TranslationKey } from '~/i18n/ru'
import { inventoryApi, InventoryError, inventoryKey, entryStatus, type Action, type Entry, type Mode, type Snapshot } from '~/utils/inventory'
import {scanActor} from '~/utils/scanBuffer'
const {t}=useI18n(),route=useRoute(),router=useRouter()
const data=ref<Snapshot|null>(null),loading=ref(true),loadError=ref(''),saveError=ref(''),localError=ref(false),rejected=ref(false),busy=ref(false),code=ref('')
const mode=ref<Mode>('presence'),display=ref<'hide'|'strike'>('strike'),queue=ref<Action[]>([]),selected=ref(new Set<string>())
let key='',actor='',storage='',alive=true
let audio:AudioContext|undefined
function tone(kind:string){try{audio??=new AudioContext();void audio.resume().catch(()=>{});const o=audio.createOscillator(),g=audio.createGain();o.connect(g);g.connect(audio.destination);o.frequency.value=kind==='found'?880:kind==='repeat'?520:kind==='unknown'?220:350;g.gain.setValueAtTime(.055,audio.currentTime);g.gain.exponentialRampToValueAtTime(.001,audio.currentTime+.14);o.start();o.stop(audio.currentTime+.15)}catch{}}
function persist(){try{if(queue.value.length)localStorage.setItem(storage,JSON.stringify(queue.value));else localStorage.removeItem(storage);localError.value=false}catch{localError.value=true}}
async function init(){
  loading.value=true;loadError.value=''
  try{
    actor=scanActor()
    const pref=localStorage.getItem('inventory-display');if(pref==='hide')display.value='hide'
    const m=localStorage.getItem('inventory-mode');if(m==='quantity')mode.value='quantity'
    let initial:Snapshot
    if(route.query.id){initial=await inventoryApi<Snapshot>('/'+Number(route.query.id));key=initial.session_key!}
    else {
      const root=Number(route.query.root),kind=String(route.query.kind)
      if(!Number.isSafeInteger(root)||root<=0||!['store','warehouse'].includes(kind))throw Error(t('inventory.not_ready'))
      key=typeof route.query.session==='string'?route.query.session:inventoryKey()
      if(!route.query.session)await router.replace({query:{...route.query,session:key}})
      try{initial=await inventoryApi<Snapshot>('/session/'+encodeURIComponent(key))}catch(e){if(!(e instanceof InventoryError&&e.status===404))throw e;initial=await inventoryApi<Snapshot>('/preview/'+kind+'/'+root)}
    }
    data.value=initial
    storage='homestore-inventory-queue:'+actor+':'+key
    try{const saved=localStorage.getItem(storage);if(saved){const q=JSON.parse(saved);if(Array.isArray(q))queue.value=q.filter((a:Action)=>a.session_key===key&&a.root_id===initial.root_id&&a.root_kind===initial.root_kind)}}catch{localError.value=true}
    if(queue.value.length)void drain()
  }catch(e){loadError.value=e instanceof Error?e.message:t('inventory.error')}finally{loading.value=false}
}
watch(mode,v=>{try{localStorage.setItem('inventory-mode',v)}catch{}})
watch(display,v=>{try{localStorage.setItem('inventory-display',v)}catch{}})
const filters=['all','found','missing','shortage','extra','misplaced','unknown','none'] as const
const found=computed(()=>data.value?.entries.filter(e=>entryStatus(e)==='found').length??0)
const missing=computed(()=>data.value?.entries.filter(e=>['missing','shortage'].includes(entryStatus(e))).length??0)
const extras=computed(()=>data.value?.entries.filter(e=>['extra','misplaced','unknown'].includes(entryStatus(e))).length??0)
const groups=computed(()=>{
  const d=data.value;if(!d)return []
  const byStore=new Map<number,Entry[]>(),additional:Entry[]=[]
  for(const e of d.entries){if(!d.finished_at&&display.value==='hide'&&entryStatus(e)==='found')continue;if(e.kind!=='expected'||e.store_id===null){additional.push(e);continue}const arr=byStore.get(e.store_id)??[];arr.push(e);byStore.set(e.store_id,arr)}
  const ids=new Set(d.locations.map(l=>l.id)),children=new Map<number|null,typeof d.locations>()
  for(const l of d.locations){const p=l.parent_id!==null&&ids.has(l.parent_id)?l.parent_id:null;const arr=children.get(p)??[];arr.push(l);children.set(p,arr)}
  const out:{key:string;title:string;depth:number;entries:Entry[]}[]=[],visited=new Set<number>()
  function visit(l:typeof d.locations[number],depth:number){if(visited.has(l.id))return;visited.add(l.id);out.push({key:String(l.id),title:l.title,depth,entries:byStore.get(l.id)??[]});for(const child of children.get(l.id)??[])visit(child,depth+1)}
  for(const l of children.get(null)??[])visit(l,0)
  for(const l of d.locations)visit(l,0)
  if(additional.length)out.push({key:'extra',title:t('inventory.additional'),depth:0,entries:additional})
  return out
})
function eligible(e:Entry){return e.kind!=='unknown'&&!data.value?.resolved?.includes(e.entry_key)}
function toggle(k:string){const s=new Set(selected.value);if(s.has(k))s.delete(k);else s.add(k);selected.value=s}
function select(f:string){selected.value=new Set(data.value?.entries.filter(e=>eligible(e)&&(f==='all'||entryStatus(e)===f)).map(e=>e.entry_key)??[])}
const resolving=ref(false),resolutionError=ref(''),deleting=ref(false)
const {$notify}=useNuxtApp()
async function removeCheck(){
  const d=data.value
  if(!d?.id||busy.value||resolving.value||deleting.value||queue.value.length||scanActor()!==actor||!window.confirm(t('inventory.delete_check_confirm')))return
  deleting.value=true
  try{await inventoryApi('/'+d.id,undefined,'DELETE');$notify.add(t('inventory.delete_check_done'),{type:'success'});await router.push('/inventory')}
  catch(e){$notify.add(e instanceof Error?e.message:t('inventory.error'),{type:'error',timer:10})}
  finally{deleting.value=false}
}
async function resolve(action:string){
  const d=data.value;if(!d?.id||!d.finished_at||resolving.value||deleting.value||!selected.value.size||scanActor()!==actor)return
  let destination:number|undefined,code:string|undefined
  if(action==='move'){const raw=window.prompt(t('inventory.target'));if(raw===null)return;destination=Number(raw);if(!Number.isSafeInteger(destination)||destination<=0)return}
  if(action==='remove_code'){const e=d.entries.find(x=>selected.value.has(x.entry_key));if(!e)return;const raw=window.prompt(t('inventory.remove_codes')+': '+e.codes.join(', '));if(raw===null)return;code=raw.trim();if(!e.codes.includes(code))return}
  if(!window.confirm(t(action==='delete'?'inventory.delete_confirm':'inventory.resolution_confirm')))return
  resolving.value=true;resolutionError.value=''
  try{data.value=await inventoryApi<Snapshot>('/'+d.id+'/resolve',{request_key:inventoryKey(),action,entry_keys:[...selected.value],destination,code});selected.value.clear()}catch(e){resolutionError.value=e instanceof Error?e.message:t('inventory.error');try{data.value=await inventoryApi<Snapshot>('/'+d.id)}catch{}}finally{resolving.value=false}
}
function enqueue(action:Action['action'],fields:Partial<Action>={}){
  const d=data.value;if(!d||d.finished_at||loading.value||deleting.value||scanActor()!==actor||queue.value.some(a=>a.action==='finish'))return false
  if(queue.value.length>=1000){saveError.value=t('inventory.pending')+' ≥ 1000';return false}
  queue.value.push({session_key:key,request_key:inventoryKey(),root_kind:d.root_kind,root_id:d.root_id,action,mode:mode.value,...fields})
  persist();if(!saveError.value)void drain();return true
}
function submitCode(){const v=code.value.trim();if(v&&enqueue('scan',{code:v}))code.value=''}
function onScan(e:Event){const v=(e as CustomEvent<string>).detail;if(typeof v==='string'&&enqueue('scan',{code:v}))e.preventDefault()}
async function drain(){
  if(busy.value||!data.value)return
  busy.value=true;saveError.value='';rejected.value=false
  try{
    while(alive&&queue.value.length){
      if(scanActor()!==actor)throw Error(t('inventory.actor_changed'))
      const a=queue.value[0]!,before=data.value
      const next=await inventoryApi<Snapshot>('',a)
      if(!alive)return
      data.value=next;queue.value.shift();persist()
      if(a.action==='scan'){const old=new Map(before.entries.map(e=>[e.entry_key,e]));const changed=next.entries.find(e=>{const x=old.get(e.entry_key);return !x||x.actual!==e.actual||x.method!==e.method});tone(changed?entryStatus(changed):'repeat')}
    }
  }catch(e){saveError.value=e instanceof Error?e.message:t('inventory.error');rejected.value=e instanceof InventoryError&&e.status===422;tone('unknown')}finally{busy.value=false}
}
function manual(e:Entry){const s=window.prompt(t('inventory.manual'),String(e.actual));if(s===null)return;const n=Number(s);if(!s.trim()||!Number.isInteger(n)||n<0||n>1e9){window.alert(t('inventory.count_invalid'));return}enqueue('manual',{entry_key:e.entry_key,quantity:n})}
function finish(){if(window.confirm(t('inventory.finish_confirm')))enqueue('finish')}
function discard(){if(rejected.value&&window.confirm(t('inventory.discard_confirm'))){queue.value.shift();persist();void drain()}}
function beforeUnload(e:BeforeUnloadEvent){if(queue.value.length){e.preventDefault();e.returnValue=''}}
onMounted(()=>{window.addEventListener('homestore-inventory-scan',onScan);window.addEventListener('beforeunload',beforeUnload);void init()})
onBeforeUnmount(()=>{alive=false;window.removeEventListener('homestore-inventory-scan',onScan);window.removeEventListener('beforeunload',beforeUnload);void audio?.close()})
onBeforeRouteLeave(()=>!queue.value.length||window.confirm(t('inventory.leave')))
</script>
<style scoped>
.inventory-page{padding:1rem;max-width:1200px;margin:auto}.summary,.controls,.scan,footer{display:flex;flex-wrap:wrap;gap:.7rem;align-items:center;margin:.75rem 0}.summary span{border:1px solid #8885;border-radius:6px;padding:.5rem}.group{border-inline-start:2px solid #8884;padding-inline-start:.6rem;margin-block:.6rem}.entry{display:flex;gap:.65rem;align-items:center;padding:.5rem;border-bottom:1px solid #8883}.item{flex:1;min-width:0;overflow-wrap:anywhere}.item small{display:block;opacity:.8}.quantity{font-variant-numeric:tabular-nums;white-space:nowrap}.struck .item{text-decoration:line-through;opacity:.6}fieldset{display:flex;gap:1rem;flex-wrap:wrap}button,input:not([type=checkbox]):not([type=radio]){padding:.5rem;border:1px solid #8886;border-radius:5px;background:transparent;color:inherit}button{cursor:pointer}button:disabled{opacity:.5;cursor:default}footer{position:sticky;bottom:0;background:var(--background-color,Canvas);padding:.5rem;border-top:1px solid #8885}footer p{margin:0}p[role=alert]{color:#e25959}@media(max-width:600px){.entry{flex-wrap:wrap}.item{flex-basis:60%}}
footer .inventory-delete{margin-inline-start:auto;display:inline-flex;align-items:center;gap:6px;border-color:var(--danger);color:var(--danger)}.inventory-delete img{width:16px;height:16px}</style>
