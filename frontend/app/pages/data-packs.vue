<template>
  <div class="pack-page">
    <h3>{{ t('packs.title') }}</h3>
    <p>{{ t('packs.scope') }}</p>
    <label>{{t('packs.kind')}} <select v-model="kind" :disabled="busy" @change="resetPlan">
      <option value="categories">{{t('packs.categories')}}</option>
      <option value="catalog">{{t('packs.catalog')}}</option>
      <option value="locations">{{t('packs.locations')}}</option>
      <option value="bundle">{{t('packs.bundle')}}</option>
    </select></label>
    <p v-if="kind==='catalog'">{{t('packs.catalog_scope')}}</p>
    <p v-if="kind==='locations'">{{t('packs.locations_scope')}}</p>
    <section>
      <h4>{{ t('packs.export') }}</h4>
      <fieldset v-if="kind==='bundle'">
        <legend>{{t('packs.bundle_select')}}</legend>
        <label v-for="section in sections" :key="section"><input v-model="selectedSections" type="checkbox" :value="section" :disabled="busy" /> {{sectionLabel(section)}}</label>
      </fieldset>
      <button :disabled="busy || (kind==='bundle' && !selectedSections.length)" @click="download">{{ t('packs.download') }}</button>
    </section>
    <section>
      <h4>{{t('packs.demo')}}</h4>
      <p>{{t('packs.demo_hint')}}</p>
      <div class="demo-actions">
        <button v-for="example in demos" :key="example.key" :disabled="busy" @click="loadDemo(example.key)">{{t(example.label)}} ({{example.count}})</button>
      </div>
    </section>
    <section>
      <h4>{{ t('packs.import') }}</h4>
      <input type="file" accept=".zip,application/zip" :disabled="busy" @change="choose" />
      <p v-if="file">{{file.name}}</p>
      <button :disabled="!file || busy" @click="inspect">{{ t('packs.preview') }}</button>
      <div v-if="plan">
        <p>{{ t('packs.summary', { total:plan.total, create:plan.create, match:plan.match }) }}</p>
        <div class="pack-entries">
          <div v-for="entry in plan.entries" :key="JSON.stringify(entry.path)">
            {{ displayPath(entry.path) }} — {{ t(entry.action === 'match' ? 'packs.match' : entry.action==='conflict'?'packs.conflict':'packs.create') }}
          </div>
        </div>
        <p v-if="plan.conflict" role="alert" class="pack-error">{{t('packs.conflicts',{count:plan.conflict})}}</p>
        <p>{{ t('packs.merge') }}</p>
        <label><input v-model="confirmed" type="checkbox" :disabled="busy" /> {{ t('packs.confirm') }}</label>
        <button :disabled="busy || !confirmed || !plan.create || !!plan.conflict" @click="apply">{{ t('packs.apply') }}</button>
      </div>
      <p v-if="message" role="status">{{ message }}</p>
      <p v-if="error" role="alert" class="pack-error">{{ error }}</p>
    </section>
    <NuxtLink to="/categories">{{ t('categories.list') }}</NuxtLink>
  </div>
</template>
<script setup lang="ts">
const { t } = useI18n()
type Plan = { total:number; create:number; match:number; conflict?:number; entries:{path:string[];action:'create'|'match'|'conflict'}[] }
const kind=ref<'categories'|'catalog'|'locations'|'bundle'>('categories')
function resetPlan(){plan.value=null;confirmed.value=false;error.value='';message.value=''}
const demos=[
  {key:'electronics',label:'packs.demo_electronics',count:457},
  {key:'fastener',label:'packs.demo_fastener',count:253},
  {key:'food',label:'packs.demo_food',count:300},
  {key:'workshop',label:'packs.demo_workshop',count:11},
] as const
const sections=['categories','catalog','locations'] as const
const selectedSections=ref<string[]>([...sections])
function sectionLabel(key:string){return key==='categories'?t('packs.categories'):key==='catalog'?t('packs.catalog'):t('packs.locations')}
function displayPath(path:string[],section=kind.value):string{
  if(section==='bundle'){
    const [head,...rest]=path
    if(head==='categories'||head==='catalog'||head==='locations')return sectionLabel(head)+' / '+displayPath(rest,head)
  }
  if(section==='locations')return [t(path[0]==='warehouse'?'packs.warehouse':'packs.free'),...path.slice(1)].join(' / ')
  if(section!=='catalog')return path.join(' / ')
  const names:Record<string,string>={unit:t('packs.unit'),vendor:t('packs.vendor'),property_group:t('packs.property_group'),dictionary:t('packs.dictionary'),dictionary_value:t('packs.dictionary_value'),property:t('packs.property')}
  return [names[path[0]??'']??path[0],...path.slice(1)].join(' / ')
}
function endpoint(action:'preview'|'import'){return kind.value==='categories'?action:kind.value+'/'+action}
const file = ref<File|null>(null)
const plan = ref<Plan|null>(null)
const busy = ref(false)
const confirmed = ref(false)
const error = ref('')
const message = ref('')
function choose(e:Event) {
  file.value = (e.target as HTMLInputElement).files?.[0] ?? null
  plan.value = null; confirmed.value = false; error.value = ''; message.value = ''
}
async function request(path:string, body?:File) {
  const headers = new Headers()
  const token = localStorage.getItem('home-store-token')
  if (token) headers.set('Authorization','Bearer '+token)
  const response = await fetch('/api/data-packs/'+path,{method:body?'POST':'GET',headers,body,cache:'no-store'})
  if (!response.ok) {
    const data = await response.json().catch(()=>({}))
    throw new Error(data.message ?? 'HTTP '+response.status)
  }
  return response
}
async function perform(fn:()=>Promise<void>) {
  busy.value=true;error.value='';message.value=''
  try { await fn() } catch(e) { error.value=e instanceof Error?e.message:String(e) }
  finally { busy.value=false }
}
async function download() {
  await perform(async()=>{
    const query=kind.value==='bundle'?'?'+selectedSections.value.map(s=>s+'=true').join('&'):''
    const blob = await (await request(kind.value+query)).blob()
    const url = URL.createObjectURL(blob)
    const link = document.createElement('a'); link.href=url;link.download='homestore-'+kind.value+'.zip';link.click()
    setTimeout(()=>URL.revokeObjectURL(url),1000)
  })
}
async function loadDemo(key:string){
  kind.value=key==='workshop'?'bundle':'categories';file.value=null;resetPlan()
  await perform(async()=>{
    const blob=await (await request('demo/'+key)).blob()
    file.value=new File([blob],'homestore-'+key+'.zip',{type:'application/zip'})
    plan.value=await (await request(endpoint('preview'),file.value)).json()
  })
}
async function inspect() {
  const selected=file.value
  if(!selected)return
  plan.value=null;confirmed.value=false
  await perform(async()=>{
    if(selected.size>4*1024*1024)throw new Error(t('packs.too_large'))
    plan.value=await (await request(endpoint('preview'),selected)).json()
  })
}
async function apply() {
  const selected=file.value
  if(!selected||!plan.value||!confirmed.value||plan.value.conflict)return
  confirmed.value=false;plan.value=null
  await perform(async()=>{
    const result:Plan=await (await request(endpoint('import'),selected)).json()
    message.value=t('packs.done',{count:result.create})
  })
}
</script>
<style scoped>
.pack-page{max-width:900px;margin:auto;padding:16px}
section{padding:16px 0;border-bottom:1px solid var(--border)}
fieldset{display:grid;gap:6px;border:1px solid var(--border);padding:10px}
button{margin:8px;padding:8px 14px;cursor:pointer}
button:disabled{cursor:default;opacity:.5}
.pack-entries{max-height:300px;overflow:auto;padding:10px;border:1px solid var(--border)}
.pack-entries div{padding:4px;overflow-wrap:anywhere}
.pack-error{color:var(--danger)}
</style>
