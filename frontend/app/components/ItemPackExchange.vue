<template>
  <main class="item-packs-page">
    <h3>{{t(mode==='import'?'item_packs.import':'item_packs.export')}}</h3>
    <p>{{t('item_packs.scope')}}</p>
    <div v-if="busy || progress?.stage==='done'" class="progress-box" role="status" aria-live="polite">
      <div class="pack-controls"><strong>{{stageLabel}}</strong><span v-if="busy">{{t('item_packs.elapsed',{seconds:elapsed})}}</span></div>
      <template v-if="operation==='import'||operation==='retry'">
        <progress :value="completedStages" :max="stageGroups.length" :aria-label="t('item_packs.overall_progress')"></progress>
        <small>{{t('item_packs.stages_completed',{current:completedStages,total:stageGroups.length})}}</small>
        <div class="stage-list">
          <div v-for="(step,i) in stageGroups" :key="step" :class="{active:i===completedStages&&busy,finished:i<completedStages}">
            <span aria-hidden="true">{{i<completedStages?'✓':i===completedStages&&busy?'●':'○'}}</span> {{stageText(step)}}
          </div>
        </div>
      </template>
      <template v-if="busy">
        <span v-if="progress?.name" class="remote-source">{{progress.name}}</span>
        <span v-if="progress?.detail_name" class="remote-source">{{detailText}}: {{progress.detail_name}}</span>
        <span v-if="progress?.phase" class="remote-source">{{phaseText}} <span v-if="progress.host">— {{progress.host}}</span></span>
        <template v-if="progress?.stage==='downloading'&&progress.phase==='receiving'">
          <progress v-if="progress.total_bytes" :value="progress.received_bytes||0" :max="progress.total_bytes"></progress>
          <progress v-else></progress>
          <small>{{formatBytes(progress.received_bytes||0)}}<span v-if="progress.total_bytes"> / {{formatBytes(progress.total_bytes)}}</span></small>
        </template>
        <progress v-else-if="progress && progress.total>0" :value="progress.current" :max="progress.total"></progress>
        <progress v-else></progress>
        <small v-if="progress && progress.total>0">{{progress.stage==='uploading'?t('item_packs.upload_bytes',{current:formatBytes(progress.current),total:formatBytes(progress.total)}):t('item_packs.stage_count',{current:progress.current,total:progress.total})}}</small>
        <small v-if="pollProblem" class="pack-warning">{{t('item_packs.progress_unavailable')}}</small>
        <button v-if="mode==='import'&&serverReady" type="button" :disabled="!canCancel" @click="cancelImport">{{t('item_packs.cancel_import')}}</button>
      </template>
    </div>
    <section v-if="mode==='export'">
      <fieldset :disabled="busy || loading">
        <legend>{{t('item_packs.selection')}} ({{picked.size}})</legend>
        <div class="pack-controls">
          <button type="button" @click="selectPage(true)">{{t('item_packs.select_page')}}</button>
          <button type="button" @click="picked=new Map()">{{t('item_packs.clear')}}</button>
          <button type="button" :disabled="page<=1" @click="loadPage(page-1)">←</button>
          <span>{{page}} / {{lastPage}}</span>
          <button type="button" :disabled="page>=lastPage" @click="loadPage(page+1)">→</button>
        </div>
        <div class="export-items">
          <label v-for="item in pageItems" :key="item.payload.id">
            <input type="checkbox" :checked="picked.has(item.payload.id)" @change="toggle(item.payload.id,item.payload.title,$event)" />
            {{item.payload.title}}
          </label>
        </div>
        <details v-if="picked.size"><summary>{{t('item_packs.selection')}} ({{picked.size}})</summary>
          <div v-for="[id,title] in picked" :key="id" class="pack-controls">
            <span>{{title}}</span><button type="button" @click="unpick(id)">{{t('common.delete')}}</button>
          </div>
        </details>
        <div class="pack-options">
          <label v-for="opt in optionKeys" :key="opt"><input v-model="exportOptions[opt]" type="checkbox" /> {{optionLabel(opt)}}</label>
        </div>
        <button type="button" :disabled="!picked.size" @click="exportPack">{{t('packs.download')}}</button>
      </fieldset>
    </section>
    <section v-else>
      <fieldset :disabled="busy">
        <legend>{{t('item_packs.archive')}}</legend>
        <input type="file" accept=".zip,application/zip" @change="choose" />
        <button type="button" :disabled="!file" @click="inspect">{{t('packs.preview')}}</button>
      </fieldset>
      <fieldset v-if="preview" :disabled="busy">
        <legend>{{t('item_packs.selection')}} ({{selectedCount}} / {{rows.length}})</legend>
        <div class="pack-options">
          <label v-for="opt in importOptionKeys" :key="opt"><input v-model="importOptions[opt]" type="checkbox" /> {{optionLabel(opt)}}</label>
          <label><input v-model="createCategories" type="checkbox" /> {{t('item_packs.create_categories')}}</label>
        </div>
        <p>{{t('item_packs.category_hint')}}</p>
        <fieldset v-if="remoteAssets.length">
          <legend>{{t('item_packs.remote_title')}} ({{remoteAssets.length}})</legend>
          <label><input v-model="downloadRemote" type="checkbox" @change="confirmed=false" /> {{t('item_packs.remote_download')}}</label>
          <label><input v-model="skipUnavailable" type="checkbox" :disabled="!downloadRemote" @change="confirmed=false" /> {{t('item_packs.remote_skip')}}</label>
          <p>{{t('item_packs.remote_hint')}}</p>
          <details>
            <summary>{{t('item_packs.remote_sources')}}</summary>
            <div v-for="asset in remoteAssets" :key="asset.url" class="remote-source">{{asset.name}} — {{asset.url}}</div>
          </details>
        </fieldset>
        <details v-if="catalogRows.length">
          <summary>{{t('item_packs.match_catalog')}}</summary>
          <p>{{t('item_packs.match_catalog_hint')}}</p>
          <label><input v-model="rememberMatches" type="checkbox" @change="confirmed=false" /> {{t('item_packs.remember_matches')}}</label>
          <div v-for="def in catalogRows" :key="catalogKey(def)" class="mapping-label">
            <label>{{def.kind==='vendor'?t('item_packs.vendor'):t('item_packs.properties')}}: {{def.name}}<span v-if="def.unit"> ({{def.unit}})</span></label>
            <select v-model="catalogMatches[catalogKey(def)]" @change="confirmed=false">
              <option :value="undefined">{{t('item_packs.match_automatic')}} — {{automaticTarget(def)}}</option>
              <option v-for="target in compatibleTargets(def)" :key="target.name" :value="target.name">{{target.name}}<span v-if="target.unit"> ({{target.unit}})</span></option>
            </select>
          </div>
        </details>
        <details v-if="preview.catalog.renamed" class="pack-warning">
          <summary>{{t('item_packs.catalog_renamed',{count:preview.catalog.renamed})}}</summary>
          <div v-for="entry in preview.catalog.entries.filter(e=>e.action==='rename')" :key="JSON.stringify(entry.path)">{{entry.path.join(' / ')}} → {{entry.destination}}</div>
        </details>
        <details v-if="preview.catalog.conflict" class="pack-warning">
          <summary>{{t('item_packs.catalog_conflicts',{count:preview.catalog.conflict})}}</summary>
          <div v-for="entry in preview.catalog.entries.filter(e=>e.action==='conflict')" :key="JSON.stringify(entry.path)">{{entry.path.join(' / ')}}</div>
        </details>
        <div class="pack-controls">
          <button type="button" @click="rows.forEach(r=>r.selected=true)">{{t('item_packs.select_all')}}</button>
          <button type="button" @click="rows.forEach(r=>r.selected=false)">{{t('item_packs.clear')}}</button>
        </div>
        <div class="category-tree">
          <div v-for="group in groups" :key="group.key" class="category-group" :style="{marginInlineStart:Math.max(0,Math.min(group.path.length-1,8))*14+'px'}">
            <div class="group-heading">
              <strong>{{group.path.join(' / ') || t('item_packs.no_category')}}</strong>
              <span>({{group.indices.length}})</span>
              <button type="button" @click="setGroupSelected(group.indices,true)">{{t('item_packs.select_all')}}</button>
              <button type="button" @click="setGroupSelected(group.indices,false)">{{t('item_packs.clear')}}</button>
            </div>
            <label class="mapping-label">{{t('item_packs.group_destination')}}
              <select :value="groupDestination[group.key] ?? ''" @change="mapGroup(group,($event.target as HTMLSelectElement).value)">
                <option value="">{{t('item_packs.choose_destination')}}</option>
                <option value="source">{{t('item_packs.original_category')}}</option>
                <option value="none">{{t('item_packs.no_category')}}</option>
                <option v-for="p in preview.categories" :key="JSON.stringify(p)" :value="JSON.stringify(p)">{{'— '.repeat(Math.max(0,p.length-1))}}{{p.join(' / ')}}</option>
                <option value="custom">{{t('item_packs.new_path')}}</option>
              </select>
            </label>
            <div v-for="index in group.direct" :key="index" class="import-row">
              <label><input v-model="rows[index]!.selected" type="checkbox" /> <strong>{{rows[index]!.item.title}}</strong></label>
              <small>{{t('item_packs.media_count',{images:rows[index]!.item.images.length,files:rows[index]!.item.files.length,properties:rows[index]!.item.properties.length})}}</small>
              <details class="item-preview">
                <summary>{{t('item_packs.details')}}</summary>
                <p v-if="rows[index]!.item.vendor">{{t('item_packs.vendor')}}: {{rows[index]!.item.vendor}}</p>
                <p v-if="rows[index]!.item.vendor_logo">{{t('item_packs.vendor_logo')}}: {{rows[index]!.item.vendor_logo!.name}}</p>
                <div v-for="prop in rows[index]!.item.properties" :key="prop.name"><strong>{{prop.name}}:</strong> {{prop.values.join('; ')}}</div>
                <div v-for="(asset,i) in rows[index]!.item.images" :key="'img'+i">{{t('item_packs.images')}}: {{asset.name}}<span v-if="asset.description"> — {{asset.description}}</span></div>
                <div v-for="(asset,i) in rows[index]!.item.files" :key="'file'+i">{{t('item_packs.files')}}: {{asset.name}}<span v-if="asset.description"> — {{asset.description}}</span></div>
              </details>
              <label class="mapping-label">{{t('item_packs.destination')}}
                <select :value="destinationValue(rows[index]!)" @change="mapItem(index,($event.target as HTMLSelectElement).value)">
                  <option :value="JSON.stringify(rows[index]!.destination)">{{rows[index]!.destination.join(' / ') || t('item_packs.no_category')}}</option>
                  <option value="source">{{t('item_packs.original_category')}}</option>
                  <option value="none">{{t('item_packs.no_category')}}</option>
                  <option v-for="p in preview.categories.filter(p=>JSON.stringify(p)!==JSON.stringify(rows[index]!.destination))" :key="JSON.stringify(p)" :value="JSON.stringify(p)">{{'— '.repeat(Math.max(0,p.length-1))}}{{p.join(' / ')}}</option>
                  <option value="custom">{{t('item_packs.new_path')}}</option>
                </select>
              </label>
              <small v-if="rows[index]!.destination.length && !existing.has(JSON.stringify(rows[index]!.destination))" class="pack-warning">{{t('item_packs.new_category')}}</small>
            </div>
          </div>
        </div>
        <label><input v-model="confirmed" type="checkbox" /> {{t('item_packs.confirm')}}</label>
        <button type="button" :disabled="!confirmed || !selectedCount || missingDestination" @click="apply">{{t('packs.apply')}}</button>
      </fieldset>
    </section>
<section v-if="mode==='import'">
      <fieldset :disabled="busy || pendingLoading">
        <legend>{{t('item_packs.pending_title')}} ({{pendingAssets.length}})</legend>
        <p>{{t('item_packs.pending_hint')}}</p>
        <div class="pack-controls">
          <button type="button" @click="loadPending">{{t('item_packs.pending_refresh')}}</button>
          <button v-if="pendingAssets.length" type="button" @click="pendingSelected=pendingAssets.map(a=>a.id)">{{t('item_packs.select_all')}}</button>
          <button v-if="pendingAssets.length" type="button" @click="pendingSelected=[]">{{t('item_packs.clear')}}</button>
        </div>
        <p v-if="pendingLoading">{{t('form.loading')}}</p>
        <p v-else-if="!pendingAssets.length">{{t('item_packs.pending_empty')}}</p>
        <div v-for="asset in pendingAssets" :key="asset.id" class="pending-row">
          <label><input v-model="pendingSelected" type="checkbox" :value="asset.id" /> <strong>{{asset.name}}</strong></label>
          <small>{{asset.title}} · {{pendingKind(asset.kind)}} · {{warningLabel(asset.reason)}}</small>
          <div class="pack-controls">
            <NuxtLink v-if="asset.item_id" :to="'/items/'+asset.item_id">{{t('item_packs.pending_open_item')}}</NuxtLink>
            <button type="button" @click="dismissPending(asset.id)">{{t('item_packs.pending_dismiss')}}</button>
          </div>
        </div>
        <button type="button" :disabled="!pendingSelected.length" @click="retryPending">{{t('item_packs.pending_retry')}} ({{pendingSelected.length}})</button>
        <small v-if="pendingAssets.length===128">{{t('item_packs.pending_limit')}}</small>
      </fieldset>
    </section>
    <details v-if="warnings.length" class="pack-warning" open>
      <summary>{{t('item_packs.remote_warnings',{count:warnings.length})}}</summary>
      <div v-for="(w,i) in warnings" :key="i">{{w.name}} — {{warningLabel(w.reason)}}</div>
    </details>
    <p v-if="error" role="alert" class="pack-error">{{error}}</p>
    <p v-if="message" role="status">{{message}}</p>
    <NuxtLink to="/items">{{t('items.list')}}</NuxtLink>
  </main>
</template>
<script setup lang="ts">
import type { ItemResponse } from '~/repository/modules/item'
import type { TranslationKey } from '~/i18n/ru'
type Options = { categories:boolean;properties:boolean;vendor:boolean;images:boolean;files:boolean }
type PackAsset = {name:string;description?:string|null;url?:string|null}
type PackItem = {title:string;title_print?:string|null;vendor?:string|null;vendor_logo?:PackAsset|null;category_path:string[];images:PackAsset[];files:PackAsset[];properties:{name:string;values:string[]}[]}
type Progress = {stage:string;current:number;total:number;name?:string|null;phase?:string;host?:string;received_bytes?:number;total_bytes?:number|null;detail_kind?:string;detail_name?:string}
type Warning = {name:string;reason:string}
type PendingAsset = {id:number;item_id:number|null;vendor_id:number|null;kind:string;title:string;name:string;reason:string}
type CatalogDefinition = {kind:'vendor'|'property';name:string;detail?:string|null;unit?:string|null;dictionary?:string|null;group?:string|null}
type Preview = {items:PackItem[];categories:string[][];catalog:{conflict:number;renamed?:number;entries:{path:string[];action:string;destination?:string}[]};catalog_sources?:CatalogDefinition[];catalog_targets?:CatalogDefinition[];saved_matches?:{kind:string;source:string;target:string}[]}
type Row = {item:PackItem;selected:boolean;destination:string[]}
type Group = {key:string;path:string[];indices:number[];direct:number[]}
const props=defineProps<{mode:'import'|'export'}>()
const {t}=useI18n()
const {$api}=useNuxtApp()
const route=useRoute()
const defaults=():Options=>({categories:true,properties:true,vendor:true,images:true,files:true})
const optionKeys=['categories','properties','vendor','images','files'] as const
const importOptionKeys=['properties','vendor','images','files'] as const
const optionLabel=(k:keyof Options)=>t(('item_packs.'+k) as TranslationKey)
const exportOptions=reactive(defaults()),importOptions=reactive(defaults())
const picked=ref(new Map<number,string>()),page=ref(1),lastPage=ref(1),pageItems=ref<ItemResponse[]>([])
const loading=ref(false),busy=ref(false),error=ref(''),message=ref('')
const file=shallowRef<File|null>(null),preview=shallowRef<Preview|null>(null),rows=ref<Row[]>([])
const createCategories=ref(true),confirmed=ref(false),groupDestination=reactive<Record<string,string>>({})
const downloadRemote=ref(true),skipUnavailable=ref(false),warnings=ref<Warning[]>([])
const catalogMatches=reactive<Record<string,string>>({})
const rememberMatches=ref(true)
const pendingAssets=ref<PendingAsset[]>([]),pendingSelected=ref<number[]>([]),pendingLoading=ref(false)
const pendingKind=(kind:string)=>t(({
  image:'item_packs.images',file:'item_packs.files',vendor_logo:'item_packs.vendor_logo'
} as Record<string,TranslationKey>)[kind]||'item_packs.files')
async function loadPending(){
  if(props.mode!=='import'||pendingLoading.value)return
  pendingLoading.value=true
  try{
    const response=await fetch('/api/item-packs/pending',{headers:authHeaders(),cache:'no-store'})
    if(!response.ok)throw responseError(response.status,await response.json().catch(()=>({})))
    const rows:PendingAsset[]=await response.json()
    pendingAssets.value=rows
    pendingSelected.value=rows.map(r=>r.id)
  }catch(e){error.value=err(e)}finally{pendingLoading.value=false}
}
async function dismissPending(id:number){
  if(busy.value||pendingLoading.value||!window.confirm(t('item_packs.pending_dismiss_confirm')))return
  pendingLoading.value=true;error.value=''
  try{
    const response=await fetch('/api/item-packs/pending/'+id,{method:'DELETE',headers:authHeaders(),cache:'no-store'})
    if(!response.ok)throw responseError(response.status,await response.json().catch(()=>({})))
    pendingAssets.value=pendingAssets.value.filter(a=>a.id!==id)
    pendingSelected.value=pendingSelected.value.filter(n=>n!==id)
  }catch(e){error.value=err(e)}finally{pendingLoading.value=false}
}
async function retryPending(){
  if(busy.value||pendingLoading.value||!pendingSelected.value.length)return
  busy.value=true;error.value='';message.value='';warnings.value=[]
  beginOperation('retry')
  let success=false
  const id=jobId();startPolling(id)
  try{
    const headers=authHeaders();headers.set('Content-Type','application/json');headers.set('x-homestore-pack-job',id)
    const response=await fetch('/api/item-packs/retry',{method:'POST',headers,body:JSON.stringify({ids:pendingSelected.value}),cache:'no-store'})
    const result=await response.json().catch(()=>({}))
    if(!response.ok)throw responseError(response.status,result)
    success=true
    message.value=t('item_packs.pending_done',{completed:result.completed,remaining:result.remaining,skipped:result.skipped})
  }catch(e){
    if(e instanceof Error&&e.message===t('item_packs.import_cancelled'))message.value=e.message
    else error.value=err(e)
  }finally{stopPolling();endOperation(success);busy.value=false;await loadPending()}
}
const catalogKey=(row:CatalogDefinition)=>JSON.stringify([row.kind,row.name])
const catalogRows=computed(()=>{
  const selected=new Set<string>()
  for(const row of rows.value){
    if(!row.selected)continue
    if(importOptions.vendor&&row.item.vendor)selected.add(JSON.stringify(['vendor',row.item.vendor]))
    if(importOptions.properties)for(const p of row.item.properties)selected.add(JSON.stringify(['property',p.name]))
  }
  return (preview.value?.catalog_sources||[]).filter(r=>selected.has(catalogKey(r)))
})
const compatibleTargets=(row:CatalogDefinition)=>(preview.value?.catalog_targets||[]).filter(r=>r.kind===row.kind&&(row.kind==='vendor'||((r.detail??null)===(row.detail??null)&&(r.unit??null)===(row.unit??null)&&(r.dictionary??null)===(row.dictionary??null))))
function automaticTarget(row:CatalogDefinition){
  const entry=preview.value?.catalog.entries.find(e=>JSON.stringify(e.path)===catalogKey(row))
  return entry?.destination||row.name
}
function canonicalPath(path:string[],categories:string[][]){
  const normalized=(s:string)=>s.trim().replace(/\s+/gu,' ').toLowerCase()
  let out:string[]=[]
  for(const part of path){
    const p=[...out,part]
    const exact=categories.find(c=>JSON.stringify(c)===JSON.stringify(p))
    if(exact){out=[...exact];continue}
    const matches=categories.filter(c=>c.length===p.length&&JSON.stringify(c.slice(0,-1))===JSON.stringify(out)&&normalized(c[c.length-1]!)===normalized(part))
    out=matches.length===1?[...matches[0]!]:p
  }
  return out
}
const progress=ref<Progress|null>(null)
const operation=ref<'preview'|'import'|'retry'|'export'>('preview')
const stageGroups=computed(()=>operation.value==='retry'?['downloading','validating','saving','committing']:['uploading','reading','downloading','validating','catalog','saving','committing'])
const completedStages=ref(0),elapsed=ref(0),pollProblem=ref(false)
let startedAt=0
let elapsedTimer:ReturnType<typeof setInterval>|null=null
function beginOperation(kind:typeof operation.value){
  operation.value=kind;completedStages.value=0;elapsed.value=0;pollProblem.value=false
  startedAt=Date.now();if(elapsedTimer!==null)clearInterval(elapsedTimer)
  elapsedTimer=setInterval(()=>{elapsed.value=Math.floor((Date.now()-startedAt)/1000)},500)
  progress.value={stage:kind==='export'?'exporting':kind==='retry'?'reading':'uploading',current:0,total:0}
}
function endOperation(success:boolean){
  if(elapsedTimer!==null){clearInterval(elapsedTimer);elapsedTimer=null}
  if(success){completedStages.value=stageGroups.value.length;progress.value={stage:'done',current:1,total:1}}
  else progress.value=null
}
function formatBytes(n:number){return n>=1048576?(n/1048576).toFixed(2)+' MiB':(n/1024).toFixed(1)+' KiB'}
function stageText(stage:string){return t(({
  uploading:'item_packs.stage_uploading',reading:'item_packs.stage_reading',waiting:'item_packs.stage_waiting',
  downloading:'item_packs.stage_downloading',validating:'item_packs.stage_validating',
  categories:'item_packs.stage_categories',catalog:'item_packs.stage_catalog',saving:'item_packs.stage_saving',
  committing:'item_packs.stage_committing',cancelling:'item_packs.stage_cancelling',exporting:'item_packs.stage_exporting',done:'item_packs.stage_done'
} as Record<string,TranslationKey>)[stage]||'form.loading')}
function updateProgress(value:Progress){
  if(progress.value?.stage==='cancelling')return
  progress.value=value
  const group=value.stage==='categories'?'catalog':value.stage==='waiting'?'reading':value.stage
  const index=stageGroups.value.indexOf(group)
  if(index>=0)completedStages.value=Math.max(completedStages.value,index)
}
const phaseText=computed(()=>t(({resolving:'item_packs.phase_resolving',connecting:'item_packs.phase_connecting',receiving:'item_packs.phase_receiving'} as Record<string,TranslationKey>)[progress.value?.phase||'']||'item_packs.stage_downloading'))
const detailText=computed(()=>t(({image:'item_packs.save_image',file:'item_packs.save_file',logo:'item_packs.save_logo'} as Record<string,TranslationKey>)[progress.value?.detail_kind||'']||'item_packs.stage_saving'))
let pollTimer:ReturnType<typeof setTimeout>|null=null
let currentJob=''
const serverReady=ref(false),cancelPending=ref(false)
const canCancel=computed(()=>busy.value&&serverReady.value&&!cancelPending.value&&progress.value?.stage!=='uploading'&&progress.value?.stage!=='committing'&&progress.value?.stage!=='cancelling')
async function cancelImport(){
  if(!canCancel.value||!currentJob)return
  const id=currentJob
  cancelPending.value=true
  try{
    const response=await fetch('/api/item-packs/cancel/'+id,{method:'POST',headers:authHeaders(),cache:'no-store'})
    if(currentJob!==id)return
    if(!response.ok){cancelPending.value=false;return}
    const result=await response.json()
    if(currentJob!==id)return
    if(result.accepted){progress.value={stage:'cancelling',current:0,total:0}}
    else{progress.value={stage:'committing',current:0,total:0};cancelPending.value=false}
  }catch{if(currentJob===id){cancelPending.value=false;error.value=t('item_packs.network_error')}}
}
const remoteAssets=computed(()=>{
  const map=new Map<string,string>()
  for(const row of rows.value){
    if(!row.selected)continue
    const assets:PackAsset[]=[]
    if(importOptions.images){assets.push(...row.item.images);if(importOptions.vendor&&row.item.vendor_logo)assets.push(row.item.vendor_logo)}
    if(importOptions.files)assets.push(...row.item.files)
    for(const a of assets){if(a.url)map.set(a.url,a.name)}
  }
  return [...map].map(([url,name])=>({url,name}))
})
const stageLabel=computed(()=>stageText(progress.value?.stage||'waiting'))
const warningLabel=(reason:string)=>t(({
  disabled:'item_packs.remote_disabled',unsafe:'item_packs.remote_unsafe',too_large:'item_packs.error_too_large',
  checksum:'item_packs.remote_checksum',invalid_image:'item_packs.remote_invalid',invalid_file:'item_packs.remote_invalid',download:'item_packs.remote_failed'
} as Record<string,TranslationKey>)[reason]||'item_packs.remote_failed')
function authHeaders(){
  const headers=new Headers()
  const token=localStorage.getItem('home-store-token')
  if(token)headers.set('Authorization','Bearer '+token)
  return headers
}
function stopPolling(){currentJob='';serverReady.value=false;cancelPending.value=false;if(pollTimer!==null){clearTimeout(pollTimer);pollTimer=null}}
function startPolling(id:string){
  stopPolling();currentJob=id
  const poll=async()=>{
    if(currentJob!==id)return
    try{
      const response=await fetch('/api/item-packs/progress/'+id,{headers:authHeaders(),cache:'no-store'})
      if(response.ok){
        const value:Progress|null=await response.json()
        if(currentJob===id&&value&&typeof value.stage==='string'){
          serverReady.value=true;pollProblem.value=false
          if(progress.value?.stage!=='uploading')updateProgress(value)
        }else if(currentJob===id&&progress.value?.stage!=='uploading'&&!serverReady.value){pollProblem.value=true}
      }else if(currentJob===id)pollProblem.value=true
    }catch{if(currentJob===id)pollProblem.value=true}
    if(currentJob===id)pollTimer=setTimeout(poll,700)
  }
  void poll()
}
onBeforeUnmount(()=>{stopPolling();if(elapsedTimer!==null)clearInterval(elapsedTimer)})
function jobId(){return Array.from(crypto.getRandomValues(new Uint8Array(24)),b=>b.toString(16).padStart(2,'0')).join('')}
const selectedCount=computed(()=>rows.value.filter(r=>r.selected).length)
const existing=computed(()=>new Set((preview.value?.categories||[]).map(p=>JSON.stringify(p))))
const missingDestination=computed(()=>!createCategories.value&&rows.value.some(r=>r.selected&&r.destination.length&&!existing.value.has(JSON.stringify(r.destination))))
const groups=computed(()=>{
  const map=new Map<string,Group>()
  rows.value.forEach((r,index)=>{
    const source=r.item.category_path
    const paths=source.length?source.map((_,i)=>source.slice(0,i+1)):[[]]
    paths.forEach((path,i)=>{
      const key=JSON.stringify(path)
      const group=map.get(key)||{key,path,indices:[],direct:[]}
      group.indices.push(index)
      if(i===paths.length-1)group.direct.push(index)
      map.set(key,group)
    })
  })
  return [...map.values()].sort((a,b)=>{
    for(let i=0;i<Math.min(a.path.length,b.path.length);i++){
      const av=a.path[i]!,bv=b.path[i]!
      if(av!==bv){const n=av.localeCompare(bv);return n || (av<bv?-1:1)}
    }
    return a.path.length-b.path.length
  })
})
const errors:Record<string,TranslationKey>={"Select 1–1000 distinct items":"item_packs.error_selection_invalid","Pack must contain 1–1000 items":"item_packs.error_selection_invalid","Select items to import":"item_packs.error_selection_invalid","Invalid or duplicate item selection":"item_packs.error_selection_invalid","Invalid destination category":"item_packs.error_category_invalid","Destination category does not exist":"item_packs.error_category_missing","Invalid ZIP":"item_packs.error_zip_invalid","Invalid item pack manifest":"item_packs.error_zip_invalid","Unsupported item pack":"item_packs.error_zip_invalid","Invalid item JSON":"item_packs.error_zip_invalid","Invalid item JSON path":"item_packs.error_zip_invalid","Unexpected ZIP entries":"item_packs.error_zip_invalid","Invalid or duplicate ZIP entry":"item_packs.error_zip_invalid","ZIP exceeds 64 MiB":"item_packs.error_too_large","Uncompressed ZIP exceeds 64 MiB":"item_packs.error_too_large","Pack exceeds 64 MiB":"item_packs.error_too_large","ZIP entry too large":"item_packs.error_too_large","JSON entry too large":"item_packs.error_too_large","Asset checksum or size mismatch":"item_packs.error_asset_invalid","Invalid media references":"item_packs.error_asset_invalid","File storage unavailable":"item_packs.error_storage_unavailable","Missing catalog definition":"item_packs.error_catalog_invalid","Missing property definition":"item_packs.error_catalog_invalid","Invalid catalog fields":"item_packs.error_catalog_invalid","Invalid catalog name or kind":"item_packs.error_catalog_invalid","Missing catalog dependency":"item_packs.error_catalog_invalid","Duplicate catalog key":"item_packs.error_catalog_invalid","Invalid property values":"item_packs.error_property_invalid","Invalid typed value":"item_packs.error_property_invalid","Invalid property value":"item_packs.error_property_invalid","Invalid item fields":"item_packs.error_item_invalid","Invalid item properties":"item_packs.error_property_invalid","Cannot assign imported property":"item_packs.error_catalog_invalid","Invalid remote URL":"item_packs.remote_unsafe","Unsafe remote URL":"item_packs.remote_unsafe","Remote download failed":"item_packs.remote_failed","Remote download timeout":"item_packs.remote_failed","Remote file too large":"item_packs.error_too_large","Remote checksum mismatch":"item_packs.remote_checksum","Invalid remote file":"item_packs.remote_invalid","Too many remote files":"item_packs.remote_limit","Another import is running":"item_packs.import_busy","Invalid catalog file":"item_packs.error_catalog_invalid","Ambiguous catalog match":"item_packs.match_ambiguous","Invalid retry selection":"item_packs.pending_invalid","Invalid queued asset":"item_packs.remote_invalid","Import cancelled":"item_packs.import_cancelled","Invalid catalog match":"item_packs.match_invalid","Catalog match target not found":"item_packs.match_invalid","Incompatible catalog match":"item_packs.match_incompatible","Catalog definitions conflict; deselect the conflicting data or resolve the catalog":"item_packs.error_catalog_invalid"} as Record<string,TranslationKey>
function errorKey(message:unknown){return typeof message==='string'?errors[message]:undefined}
function err(e:unknown){
  if(e instanceof Error && !('data' in e) && e.message.startsWith('HTTP '))return t('item_packs.request_failed',{status:e.message.slice(5)})
  if(e instanceof TypeError)return t('item_packs.network_error')
  if(e instanceof Error && !('data' in e))return e.message
  return t('item_packs.network_error')
}
async function loadPage(n:number){
  loading.value=true
  try{
    const r=await $api.item.list(n,null,null,null,50)
    pageItems.value=r.data.filter(i=>i.is_owner!==false)
    page.value=r.meta.current_page;lastPage.value=Math.max(1,r.meta.last_page)
  }catch(e){error.value=err(e)}finally{loading.value=false}
}
function selectPage(on:boolean){
  for(const item of pageItems.value){if(on)picked.value.set(item.payload.id,item.payload.title);else picked.value.delete(item.payload.id)}
}
function unpick(id:number){picked.value.delete(id)}
function toggle(id:number,title:string,e:Event){if((e.target as HTMLInputElement).checked)picked.value.set(id,title);else unpick(id)}
onMounted(async()=>{
  if(props.mode==='import'){await loadPending();return}
  await loadPage(1)
  const ids=String(route.query.ids||'').split(',').map(Number).filter(n=>Number.isSafeInteger(n)&&n>0)
  for(const id of [...new Set(ids)].slice(0,1000)){
    try{const item=await $api.item.get(id);if(item.is_owner!==false)picked.value.set(id,item.payload.title)}catch(e){error.value=err(e)}
  }
})
function responseError(status:number,v:any):Error{
  const key=errorKey(v?.message)
  console.error('Item exchange:',status,v)
  return new Error(key?t(key):t('item_packs.request_failed',{status}))
}
function uploadRequest(path:'preview'|'import',body:File|FormData,id?:string):Promise<any>{
  return new Promise((resolve,reject)=>{
    const xhr=new XMLHttpRequest()
    xhr.open('POST','/api/item-packs/'+path)
    authHeaders().forEach((value,key)=>xhr.setRequestHeader(key,value))
    if(path==='preview')xhr.setRequestHeader('Content-Type','application/zip')
    if(id)xhr.setRequestHeader('x-homestore-pack-job',id)
    xhr.responseType='json'
    progress.value={stage:'uploading',current:0,total:0}
    xhr.upload.onprogress=e=>{if(e.lengthComputable&&progress.value?.stage==='uploading')updateProgress({stage:e.loaded>=e.total?'waiting':'uploading',current:e.loaded>=e.total?0:e.loaded,total:e.loaded>=e.total?0:e.total})}
    xhr.upload.onload=()=>{if(progress.value?.stage==='uploading'||progress.value?.stage==='waiting')updateProgress({stage:'waiting',current:0,total:0})}
    xhr.onload=()=>xhr.status>=200&&xhr.status<300?resolve(xhr.response):reject(responseError(xhr.status,xhr.response))
    xhr.onerror=()=>reject(new Error(t('item_packs.network_error')))
    xhr.onabort=()=>reject(new Error(t('item_packs.network_error')))
    xhr.send(body)
  })
}
async function request(path:string,body:BodyInit,type?:string){
  const headers=new Headers()
  const token=localStorage.getItem('home-store-token')
  if(token)headers.set('Authorization','Bearer '+token)
  if(type)headers.set('Content-Type',type)
  const response=await fetch('/api/item-packs/'+path,{method:'POST',headers,body,cache:'no-store'})
  if(!response.ok){
    const v=await response.json().catch(()=>({}))
    const key=errorKey(v.message)
    const detail=key?t(key):t('item_packs.request_failed',{status:response.status})
    // Keep diagnostics out of localized user-facing errors.
    console.error('Item exchange:',response.status,v)
    throw new Error(detail)
  }
  return response
}
async function exportPack(){
  if(!picked.value.size||busy.value)return
  busy.value=true;error.value='';message.value='';beginOperation('export')
  let success=false
  try{
    const r=await request('export',JSON.stringify({ids:[...picked.value.keys()],options:exportOptions}),'application/json')
    const url=URL.createObjectURL(await r.blob()),a=document.createElement('a')
    a.href=url;a.download='homestore-items.zip';a.click();window.setTimeout(()=>URL.revokeObjectURL(url),30000);success=true
  }catch(e){error.value=err(e)}finally{endOperation(success);busy.value=false}
}
function choose(e:Event){file.value=(e.target as HTMLInputElement).files?.[0]||null;preview.value=null;rows.value=[];confirmed.value=false;error.value='';message.value='';warnings.value=[];progress.value=null}
async function inspect(){
  if(!file.value||busy.value)return
  busy.value=true;error.value='';message.value='';preview.value=null;rows.value=[];confirmed.value=false
  beginOperation('preview')
  try{
    const result:Preview=await uploadRequest('preview',file.value)
    preview.value=result;rows.value=result.items.map(item=>({item,selected:true,destination:canonicalPath(item.category_path,result.categories)}))
    for(const k of Object.keys(catalogMatches))delete catalogMatches[k]
    for(const m of result.saved_matches||[])catalogMatches[JSON.stringify([m.kind,m.source])]=m.target
    rememberMatches.value=true
    for(const k of Object.keys(groupDestination))delete groupDestination[k]
    Object.assign(importOptions,defaults());downloadRemote.value=true;skipUnavailable.value=false;warnings.value=[]
  }catch(e){error.value=err(e)}finally{endOperation(false);busy.value=false}
}
function setGroupSelected(indices:number[],selected:boolean){for(const i of indices)if(rows.value[i])rows.value[i]!.selected=selected;confirmed.value=false}
function pickPath(value:string,current:string[]):string[]|null{
  if(value==='none')return []
  if(value==='custom'){
    const text=window.prompt(t('item_packs.path_prompt'),current.join(' / '))
    if(text===null)return null
    return text.split('/').map(s=>s.trim()).filter(Boolean)
  }
  if(value.startsWith('['))return JSON.parse(value)
  return null
}
function mapGroup(g:Group,value:string){
  if(!value)return
  if(value==='source'){for(const i of g.indices)rows.value[i]!.destination=canonicalPath(rows.value[i]!.item.category_path,preview.value?.categories||[])}
  else{
    const p=pickPath(value,g.path)
    if(p===null){groupDestination[g.key]='';return}
    // Mapping a parent maps its entire subtree, retaining relative descendants.
    // Mapping to no category flattens the group to uncategorized.
    for(const i of g.indices){const r=rows.value[i]!;r.destination=p.length?canonicalPath([...p,...r.item.category_path.slice(g.path.length)],preview.value?.categories||[]):[]}
  }
  groupDestination[g.key]='';confirmed.value=false
}
function destinationValue(row:Row){return JSON.stringify(row.destination)}
function mapItem(index:number,value:string){
  const r=rows.value[index]!
  if(value==='source')r.destination=canonicalPath(r.item.category_path,preview.value?.categories||[])
  else{const p=pickPath(value,r.destination);if(p!==null)r.destination=canonicalPath(p,preview.value?.categories||[])}
  confirmed.value=false
}
async function apply(){
  if(!file.value||!preview.value||!confirmed.value||!selectedCount.value||missingDestination.value||busy.value)return
  busy.value=true;error.value='';message.value=''
  const body=new FormData()
  body.append('archive',file.value)
  body.append('selection',JSON.stringify({options:importOptions,create_categories:createCategories.value,download_remote:downloadRemote.value,skip_unavailable:skipUnavailable.value,remember_matches:rememberMatches.value,catalog_matches:catalogRows.value.flatMap(def=>catalogMatches[catalogKey(def)]?[{kind:def.kind,source:def.name,target:catalogMatches[catalogKey(def)]}]:[]),selected:rows.value.flatMap((r,index)=>r.selected?[{index,category_path:r.destination}]:[])}))
  warnings.value=[]
  beginOperation('import')
  let success=false
  const id=jobId()
  startPolling(id)
  try{
    const result=await uploadRequest('import',body,id)
    success=true
    message.value=t('item_packs.done',{count:result.created})
    warnings.value=result.warnings||[]
    preview.value=null;rows.value=[];confirmed.value=false;file.value=null
  }catch(e){
    if(e instanceof Error&&e.message===t('item_packs.import_cancelled')){message.value=e.message;error.value='';confirmed.value=false}
    else error.value=err(e)
  }finally{stopPolling();endOperation(success);busy.value=false;if(success)await loadPending()}
}
</script>
<style scoped>
.item-packs-page{max-width:1100px;display:grid;gap:12px}
section,fieldset{border:1px solid color-mix(in srgb,currentColor 22%,transparent);border-radius:8px;padding:12px;min-width:0}
fieldset{display:grid;gap:12px;margin:8px 0}
h3,h4,p{margin:0 0 8px}
.pack-controls,.pack-options,.group-heading{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.pack-options label,.export-items label{display:flex;align-items:center;gap:6px}
.export-items{max-height:300px;overflow:auto;display:grid;gap:6px;padding:4px}
button,select{font:inherit;color:inherit;background:var(--bg-secondary,transparent);border:1px solid color-mix(in srgb,currentColor 40%,transparent);border-radius:5px;padding:6px 10px;max-width:100%}
button:disabled{opacity:.5}
button:not(:disabled){cursor:pointer}
button:not(:disabled):hover,button:focus-visible{background:var(--bg-hover);color:var(--text);border-color:var(--accent)}
.category-tree{display:grid;gap:10px}
.category-group{border-left:2px solid color-mix(in srgb,currentColor 35%,transparent);padding:8px 0 8px 12px;min-width:0}
.mapping-label{display:flex;gap:8px;flex-wrap:wrap;align-items:center;margin:8px 0}
.import-row{display:grid;gap:4px;padding:8px 0 8px 16px;border-top:1px solid color-mix(in srgb,currentColor 16%,transparent)}
.pack-error{color:#d33;white-space:pre-wrap}
.pack-warning{color:var(--text-secondary,inherit);font-weight:500}
small{opacity:.8}
.pending-row{display:grid;gap:6px;border-top:1px solid color-mix(in srgb,currentColor 16%,transparent);padding:10px 0;overflow-wrap:anywhere}
.progress-box{position:sticky;top:8px;z-index:10;display:grid;gap:8px;padding:12px;border:1px solid var(--border-strong);border-radius:8px;background:var(--bg-secondary,var(--bg));box-shadow:0 3px 12px #0002}
.stage-list{display:flex;flex-wrap:wrap;gap:6px 16px;font-size:.88rem}
.stage-list>div{opacity:.65}.stage-list .active{opacity:1;font-weight:700}.stage-list .finished{opacity:1;color:var(--accent)}
.progress-box progress{width:100%;height:14px;accent-color:var(--accent)}
.remote-source{overflow-wrap:anywhere;white-space:normal}
</style>
