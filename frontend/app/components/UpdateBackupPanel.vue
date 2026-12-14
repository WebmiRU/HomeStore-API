<template>
  <div class="update-backup">
    <h4>{{ t('updates.backup_title') }}</h4>
    <p v-if="!settings && !error">{{ t('system.loading') }}</p>
    <fieldset v-if="settings" :disabled="busy||active||disabled" class="backup-selection">
      <label class="backup-check"><input v-model="enabled" type="checkbox" /> <strong>{{ t('updates.backup_recommended') }}</strong></label>
      <template v-if="enabled && !ready">
        <p>{{ t('updates.backup_database_always') }}</p>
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
      <button v-if="ready" type="button" class="btn-plain" :disabled="disabled" @click="reset">{{ t('updates.backup_new') }}</button>
    </div>
    <p v-if="error" class="backup-warning" role="alert">{{ error }}</p>
    <button v-if="!settings&&error" type="button" class="btn-plain" @click="load">{{ t('system.refresh') }}</button>
  </div>
</template>
<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue'
import type { TranslationKey } from '~/i18n/ru'
import { systemJSON,jsonBody,type BackupJob,type BackupOptions,type SettingsResponse,type StorageLocation } from '~/utils/systemApi'
const props=defineProps<{version:string;disabled?:boolean}>()
const emit=defineEmits<{(event:'ready',value:boolean):void}>()
const {t}=useI18n()
const settings=ref<SettingsResponse|null>(null),job=ref<BackupJob|null>(null)
const enabled=ref(true),busy=ref(false),error=ref('')
const options=reactive<BackupOptions>({include_images:true,include_config:true,include_db_credentials:false,include_s3_credentials:false})
const location=reactive<StorageLocation>({type:'local',path:'',s3_id:''})
const stages=['prepare','database','images','config','archive','publish'] as const
const active=computed(()=>!!job.value&&['queued','running','cancelling'].includes(job.value.status))
const ready=computed(()=>job.value?.status==='completed'&&!!job.value.receipt&&job.value.update?.version===props.version)
const completeSteps=computed(()=>stages.filter(done).length)
function done(stage:string){const p=job.value?.progress[stage];return !!p&&p.done>=p.total}
watch([enabled,ready,active,settings],()=>emit('ready',!!settings.value&&!active.value&&(!enabled.value||ready.value)),{immediate:true})
let timer:ReturnType<typeof setTimeout>|undefined
let disposed=false
async function load(){
  error.value=''
  try{
    settings.value=await systemJSON<SettingsResponse>('settings')
    const b=settings.value.config.backup
    Object.assign(options,{include_images:b.include_images,include_config:b.include_config,include_db_credentials:b.include_db_credentials,include_s3_credentials:b.include_s3_credentials})
    Object.assign(location,{type:b.type,path:b.path,s3_id:b.s3_id})
    // Reconnect only to an active task. A previous completed backup must not
    // silently approve a new update attempt.
    const all=await systemJSON<BackupJob[]>('backups/jobs')
    job.value=all.find(j=>j.update?.version===props.version&&['queued','running','cancelling'].includes(j.status))??null
    if(active.value)schedule()
  }catch(e){settings.value=null;error.value=e instanceof Error?e.message:t('system.error')}
}
function schedule(){if(timer)clearTimeout(timer);if(!disposed&&active.value)timer=setTimeout(()=>void poll(),800)}
async function poll(){
  try{const id=job.value?.id;const all=await systemJSON<BackupJob[]>('backups/jobs');if(id&&job.value?.id===id){job.value=all.find(j=>j.id===id)??null;error.value=''}}
  catch(e){error.value=e instanceof Error?e.message:t('system.error')}
  finally{schedule()}
}
async function create(){
  if(!settings.value||busy.value||active.value)return
  busy.value=true;error.value=''
  try{job.value=await systemJSON<BackupJob>('backups/jobs',jsonBody('POST',{...options,update:{version:props.version,location:{...location}}}))}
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
function reset(){job.value=null;error.value=''}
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
.backup-warning{color:#d79542}
</style>
