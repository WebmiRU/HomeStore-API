<template>
  <div class="access-page">
    <div class="page-header">
      <h3 class="page-title">{{ t('nav.access') }}</h3>
    </div>
    <p class="page-hint">
      {{ t('access_page.hint') }}
    </p>

    <section class="incoming">
      <div class="page-header">
        <h4>{{ t('access_rights.incoming') }}</h4>
        <button type="button" class="refresh" :disabled="loading" @click="loadIncoming">{{ t('access_rights.refresh') }}</button>
      </div>
      <p class="page-hint">{{ t('access_rights.inheritance') }}</p>
      <p v-if="error">{{error}}</p>
      <p v-else-if="loading">{{t('form.loading')}}</p>
      <p v-else-if="!incoming.length">{{t('access_rights.no_incoming')}}</p>
      <article v-for="grant in incoming" :key="grant.id" class="incoming-card">
        <NuxtLink :to="`/warehouses/${grant.warehouse.id}`">{{grant.warehouse.title}}</NuxtLink>
        <div>{{t('access_rights.owner')}}: {{grant.owner.name}}</div>
        <div class="rights">{{grant.rights.map(rightLabel).join(' · ')}}</div>
        <small>{{t('common.created')}}: {{formatDate(grant.created_at)}} · {{t('access_rights.changed_at')}}: {{formatDate(grant.updated_at)}}</small>
      </article>
    </section>
    <h4>{{ t('access_rights.outgoing') }}</h4>
    <AccessGrants />
  </div>
</template>

<script setup lang="ts">
import type { AccessRight, IncomingGrant } from '~/repository/modules/access'
const { t } = useI18n()
const {$api}=useNuxtApp()
const incoming=ref<IncomingGrant[]>([])
const loading=ref(false)
const error=ref('')
let timer:ReturnType<typeof setInterval>|undefined
function rightLabel(r:AccessRight){
  const labels:Record<AccessRight,ReturnType<typeof t>>={
    view:t('access_rights.view'), create:t('access_rights.create'), modify:t('access_rights.edit'),
    move:t('access_rights.move'), catalog:t('access_rights.catalog'), replenish:t('access_rights.replenish'),
    writeoff:t('access_rights.writeoff'),correct:t('access_rights.correct'),return:t('access_rights.return'),delete:t('access_rights.delete')
  }
  return labels[r]
}
function formatDate(value:string){
  const date=new Date(value.replace(' ','T'))
  return Number.isNaN(date.getTime())?value:date.toLocaleString()
}
async function loadIncoming(){
  if(loading.value)return
  loading.value=true
  error.value=''
  try{incoming.value=await $api.access.incoming()}
  catch(e:any){incoming.value=[];error.value=e?.data?.error||e?.message||String(e)}
  finally{loading.value=false}
}
onMounted(()=>{
  void loadIncoming()
  window.addEventListener('focus',loadIncoming)
  window.addEventListener('homestore-access-denied',loadIncoming)
  timer=setInterval(()=>{if(document.visibilityState==='visible')void loadIncoming()},15000)
})
onBeforeUnmount(()=>{
  window.removeEventListener('focus',loadIncoming)
  window.removeEventListener('homestore-access-denied',loadIncoming)
  if(timer!==undefined)clearInterval(timer)
})
</script>

<style scoped>
.incoming{margin-bottom:24px}
.incoming-card{border:1px solid var(--border);border-radius:8px;padding:12px;margin:8px 0;display:grid;gap:6px}
.incoming-card small,.rights{font-size:13px;color:var(--text-secondary)}
.refresh{cursor:pointer}

.page-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 8px;
}

.page-title {
  margin: 0;
  font-size: 18px;
  color: var(--text-secondary);
}

.page-hint {
  margin: 0 0 18px;
  font-size: 13px;
  color: var(--text-dim);
  max-width: 760px;
  line-height: 1.5;
}
</style>
