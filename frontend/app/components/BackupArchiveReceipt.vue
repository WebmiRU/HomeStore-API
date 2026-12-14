<template>
  <div v-if="job.receipt" class="receipt">
    <strong class="receipt-title">✓ {{ t('updates.backup_ready') }}</strong>
    <div>{{ job.name }} · {{ size(job.receipt.size) }}</div>
    <div v-if="job.update">{{ t('updates.before_update') }}: {{ job.source_version }} → {{ job.update.version }}</div>
    <label class="receipt-path">
      {{ t('updates.archive_location') }}
      <input ref="pathInput" readonly :value="location" @focus="pathInput?.select()" />
    </label>
    <div v-if="job.receipt.recovery" class="receipt-content">{{ t('updates.recovery_file') }}: {{ job.receipt.recovery }}</div>
    <div v-if="job.options" class="receipt-content">
      {{ t('system.database') }}
      <span v-if="job.options.include_images"> · {{ t('system.include_images') }}</span>
      <span v-if="job.options.include_config"> · {{ t('system.include_config') }}</span>
    </div>
    <div class="receipt-actions">
      <button v-if="localBrowser && job.receipt.type==='local'" type="button" class="btn-plain" :disabled="busy" @click="reveal">{{ t('updates.reveal_archive') }}</button>
      <button type="button" class="btn-plain" @click="copyPath">{{ t('updates.copy_path') }}</button>
      <button type="button" class="btn-plain" :disabled="busy" @click="download">{{ t('system.download') }} ZIP</button>
    </div>
    <p v-if="error" role="alert" class="receipt-error">{{ error }}</p>
  </div>
</template>
<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { systemJSON, systemRequest, type BackupJob } from '~/utils/systemApi'
const props=defineProps<{job:BackupJob}>()
const {t}=useI18n()
const {$notify}=useNuxtApp()
const busy=ref(false),error=ref(''),localBrowser=ref(false)
const pathInput=ref<HTMLInputElement|null>(null)
onMounted(()=>{localBrowser.value=['localhost','127.0.0.1'].includes(window.location.hostname)})
const location=computed(()=>{
  const r=props.job.receipt
  return r?.type==='local' ? r.path??'' : r ? [r.endpoint,r.bucket,r.key].filter(Boolean).join('/') : ''
})
function size(n:number){return n<1048576?(n/1024).toFixed(1)+' KB':(n/1048576).toFixed(1)+' MB'}
async function copyPath(){
  try{
    if(navigator.clipboard&&window.isSecureContext)await navigator.clipboard.writeText(location.value)
    else {pathInput.value?.focus();pathInput.value?.select();if(!document.execCommand('copy'))throw new Error()}
    $notify.add(t('updates.path_copied'),{timer:4})
  }catch{pathInput.value?.focus();pathInput.value?.select();error.value=t('updates.copy_manually')}
}
async function reveal(){
  busy.value=true;error.value=''
  try{await systemJSON('backups/jobs/'+encodeURIComponent(props.job.id)+'/reveal',{method:'POST'})}
  catch(e){error.value=e instanceof Error?e.message:t('system.error')}
  finally{busy.value=false}
}
async function download(){
  busy.value=true;error.value=''
  try{
    const url='backups/jobs/'+encodeURIComponent(props.job.id)+'/archive'
    if(!localStorage.getItem('home-store-token')){
      const a=document.createElement('a');a.href='/api/system/'+url;a.download=props.job.name??'backup.zip';a.click();return
    }
    const response=await systemRequest(url)
    const blob=await response.blob()
    const objectUrl=URL.createObjectURL(blob)
    const a=document.createElement('a');a.href=objectUrl;a.download=props.job.name??'backup.zip';a.click()
    setTimeout(()=>URL.revokeObjectURL(objectUrl),30000)
  }catch(e){error.value=e instanceof Error?e.message:t('system.error')}
  finally{busy.value=false}
}
</script>
<style scoped>
.receipt{display:grid;gap:10px;padding:14px;border:1px solid var(--accent);border-radius:8px;background:var(--accent-bg);min-width:0;overflow-wrap:anywhere}
.receipt-title{font-size:16px;color:var(--link)}
.receipt-path{display:grid;gap:5px}
.receipt-path input{width:100%;box-sizing:border-box;font:inherit;color:var(--text);background:var(--bg-elevated);border:1px solid var(--border);border-radius:4px;padding:8px}
.receipt-content{font-size:13px;color:var(--text-secondary)}
.receipt-actions{display:flex;flex-wrap:wrap;gap:10px}
.receipt-error{color:#e06c75;margin:0}
</style>
