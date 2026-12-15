<template>
  <div class="update-backup">
    <h4>{{ t('updates.backup_title') }}</h4>
    <p v-if="!settings && !error">{{ t('system.loading') }}</p>
    <div v-if="schemaTransition" class="schema-info" :class="schemaTransition.changed?'backup-warning':''">
      <strong>{{ t(schemaTransition.changed?'updates.schema_changed':'updates.schema_unchanged') }}</strong>
      <span>{{ schemaTransition.engine }}: {{ schemaTransition.current }} → {{ schemaTransition.target }}</span>
    </div>
    <fieldset v-if="settings" :disabled="busy||active||disabled||ready" class="backup-selection">
      <label class="backup-check"><input v-model="enabled" type="checkbox" /> <strong>{{ t('updates.backup_recommended') }}</strong></label>
      <template v-if="enabled && !ready">
        <p>{{ t('updates.backup_database_always') }}</p>
        <p v-if="requiresImages && !options.include_images" class="backup-warning">{{ t('updates.backup_skip_full') }}</p>
        <BackupOptionsFields :options="options" />
        <StorageLocationFields :location="location" :profiles="settings.config.s3" />
        <button type="button" class="btn-confirm" @click="create">{{ t('system.create') }}</button>
      </template>
      <p v-else-if="!enabled" class="backup-warning">{{ t('updates.backup_skip_hint') }}</p>
    </fieldset>
    <div v-if="job && enabled" role="status" aria-live="polite">
      <div v-if="!ready" class="backup-progress">
        <strong>{{ t(('system.backup_job_'+job.status) as TranslationKey) }}</strong>
        <progress :value="completeSteps" :max="stages.length" />
        <div v-for="stage in stages" :key="stage" :class="{completed:done(stage),current:stage===job.stage}" class="backup-stage">
          <span>{{ done(stage) ? (job.progress[stage]?.total===0?'–':'✓') : stage===job.stage?'●':'○' }}</span>
          <span>{{ t(('system.backup_stage_'+stage) as TranslationKey) }}</span>
          <small v-if="job.progress[stage] && job.progress[stage]!.total>1">{{ job.progress[stage]!.done }} / {{ job.progress[stage]!.total }}</small>
        </div>
        <button v-if="job.can_cancel" type="button" class="btn-plain" :disabled="busy" @click="cancel">{{ t('system.backup_cancel') }}</button>
        <p v-if="job.error" class="backup-warning">{{ job.error }}</p>
      </div>
      <BackupArchiveReceipt v-else :job="job" />
      <p v-if="ready" class="backup-warning">{{ t('updates.write_pause') }}</p>
      <button v-if="ready" type="button" class="btn-plain" :disabled="disabled||busy" @click="reset">{{ t('updates.cancel_preparation') }}</button>
    </div>
    <p v-if="error" class="backup-warning" role="alert">{{ error }}</p>
    <button v-if="!settings&&error" type="button" class="btn-plain" @click="load">{{ t('system.refresh') }}</button>
  </div>
</template>
<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue'
import type { TranslationKey } from '~/i18n/ru'
import { systemJSON,jsonBody,type BackupJob,type BackupOptions,type SettingsResponse,type StorageLocation } from '~/utils/systemApi'
const props=defineProps<{version:string;disabled?:boolean;requiresImages?:boolean;metadata?:{target_schema_sqlite:number;target_schema_postgres:number;sensitive_changes?:{since:string|null;config:boolean|null;storage:boolean|null;user_data:boolean|null}|null}|null;currentSqlite?:number;currentPostgres?:number;currentVersion?:string}>()
const emit=defineEmits<{(event:'ready',value:boolean,id:string|null):void}>()
const {t}=useI18n()
const settings=ref<SettingsResponse|null>(null),job=ref<BackupJob|null>(null)
const enabled=ref(true),busy=ref(false),error=ref('')
const options=reactive<BackupOptions>({include_images:true,include_config:true,include_db_credentials:false,include_s3_credentials:false})
const location=reactive<StorageLocation>({type:'local',path:'',s3_id:''})
const schemaTransition=computed(()=>{
  if(!settings.value||!props.metadata)return null
  const pg=settings.value.active_driver==='postgres'
  const current=pg?props.currentPostgres:props.currentSqlite
  const target=pg?props.metadata.target_schema_postgres:props.metadata.target_schema_sqlite
  if(typeof current!=='number')return null
  return {engine:pg?'PostgreSQL':'SQLite',current,target,changed:current!==target}
})
const recommended=computed(()=>{
  const p=props.metadata?.sensitive_changes
  return !schemaTransition.value||schemaTransition.value.changed||!props.currentVersion||!p||p.since!==props.currentVersion||p.config!==false||p.storage!==false||p.user_data!==false
})
const stages=['prepare','database','images','config','archive','publish'] as const
const active=computed(()=>!!job.value&&['queued','running','cancelling'].includes(job.value.status))
const lease=ref<{id:string;version:string;ready:boolean;installing:boolean}|null>(null)
const ready=computed(()=>job.value?.status==='completed'&&!!job.value.receipt&&job.value.update?.version===props.version&&lease.value?.id===job.value.id&&lease.value?.ready===true)
const completeSteps=computed(()=>stages.filter(done).length)
function done(stage:string){const p=job.value?.progress[stage];return !!p&&p.done>=p.total}
watch([enabled,ready,active,settings,busy],()=>emit('ready',!!settings.value&&!busy.value&&!active.value&&(!enabled.value||ready.value),ready.value&&enabled.value?job.value?.id??null:null),{immediate:true})
let timer:ReturnType<typeof setTimeout>|undefined
let disposed=false
async function load(){
  if(busy.value)return
  busy.value=true;error.value=''
  try{
    settings.value=await systemJSON<SettingsResponse>('settings')
    const b=settings.value.config.backup
    Object.assign(options,{include_images:b.include_images,include_config:b.include_config,include_db_credentials:b.include_db_credentials,include_s3_credentials:b.include_s3_credentials})
    Object.assign(location,{type:b.type,path:b.path,s3_id:b.s3_id})
    const all=await systemJSON<BackupJob[]>('backups/jobs')
    lease.value=await systemJSON<typeof lease.value>('update/prepare')
    job.value=all.find(j=>j.id===lease.value?.id&&j.update?.version===props.version)??null
    enabled.value=!!job.value||recommended.value
    if(job.value)schedule()
  }catch(e){settings.value=null;error.value=e instanceof Error?e.message:t('system.error')}
  finally{busy.value=false}
}
function schedule(){if(timer)clearTimeout(timer);if(!disposed&&job.value&&(active.value||job.value.status==='completed'))timer=setTimeout(()=>void poll(),active.value?800:3000)}
async function poll(){
  try{
    const id=job.value?.id
    const [all,current]=await Promise.all([systemJSON<BackupJob[]>('backups/jobs'),systemJSON<typeof lease.value>('update/prepare')])
    if(id&&job.value?.id===id){
      job.value=all.find(j=>j.id===id)??null;lease.value=current;error.value=''
      if(job.value?.status==='completed'&&!current){error.value=t('updates.preparation_expired')}
    }
  }
  catch(e){error.value=e instanceof Error?e.message:t('system.error')}
  finally{schedule()}
}
async function create(){
  if(!settings.value||busy.value||active.value)return
  busy.value=true;error.value=''
  try{job.value=await systemJSON<BackupJob>('backups/jobs',jsonBody('POST',{...options,update:{version:props.version,location:{...location}}}));lease.value=await systemJSON<typeof lease.value>('update/prepare')}
  catch(e){error.value=e instanceof Error?e.message:t('system.error')}
  finally{busy.value=false;schedule()}
}
async function cancel(){
  if(!job.value||busy.value)return
  busy.value=true
  try{job.value=await systemJSON<BackupJob>('backups/jobs/'+encodeURIComponent(job.value.id)+'/cancel',{method:'POST'})}
  catch(e){error.value=e instanceof Error?e.message:t('system.error')}
  finally{busy.value=false;schedule()}
}
async function reset(){
  if(!job.value||busy.value)return
  busy.value=true
  try{
    await systemJSON('update/prepare',jsonBody('DELETE',{id:job.value.id}))
    job.value=null;lease.value=null;error.value=''
  }catch(e){error.value=e instanceof Error?e.message:t('system.error')}
  finally{busy.value=false;schedule()}
}
onMounted(load)
onBeforeUnmount(()=>{disposed=true;if(timer)clearTimeout(timer)})
</script>
<style scoped>
.update-backup{display:grid;gap:12px;padding:14px;border:1px solid var(--border);border-radius:8px;background:var(--bg-elevated)}
.update-backup h4,.update-backup p{margin:0}
.update-backup h4{font-size:15px;color:var(--text)}
.backup-selection{display:grid;gap:12px;margin:0;padding:0;border:0;min-width:0}
.backup-selection button,.backup-progress button,.update-backup>div>button{justify-self:start;margin-top:8px}
.backup-check{display:flex;align-items:center;gap:8px;color:var(--text)}
.backup-progress{display:grid;gap:8px}
.backup-progress progress{width:100%;accent-color:var(--accent)}
.backup-stage{display:flex;gap:8px;align-items:center;color:var(--text-secondary)}
.backup-stage.completed,.backup-stage.current{color:var(--link)}
.backup-stage.current{font-weight:bold}
.backup-stage small{margin-left:auto}
.schema-info{display:flex;flex-wrap:wrap;gap:8px;color:var(--link)}
.backup-warning{color:#d79542}
</style>
