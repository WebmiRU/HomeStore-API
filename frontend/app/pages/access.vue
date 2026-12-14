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
      <article v-for="grant in incomingVisible" :key="grant.id" class="incoming-card">
        <NuxtLink :to="`/warehouses/${grant.warehouse.id}`">{{grant.warehouse.title}}</NuxtLink>
        <div>{{t('access_rights.owner')}}: {{grant.owner.name}}</div>
        <div class="rights">{{grant.rights.map(rightLabel).join(' · ')}}</div>
        <button v-if="grant.rights.includes('manage_access') && !grant.parent_grant_id" type="button" @click="openDelegate(grant)">{{t('access_rights.delegate')}}</button>
        <small>{{t('common.created')}}: {{formatDate(grant.created_at)}} · {{t('access_rights.changed_at')}}: {{formatDate(grant.updated_at)}}</small>
      </article>
      <TablePagination v-if="!error&&!loading" selectable-size :page="incomingPage" :last-page="incomingLast" :size="incomingSize" @go="goIncoming" @size="resizeIncoming" />
    </section>
    <section v-if="delegated.length" class="incoming">
      <h4>{{t('access_rights.delegated_by_me')}}</h4>
      <article v-for="grant in delegatedVisible" :key="grant.id" class="incoming-card">
        <div>{{grant.warehouse?.title}} — {{grant.user?.name}}</div>
        <div>{{grant.rights.map(rightLabel).join(' · ')}}</div>
        <button type="button" :disabled="busy" @click="revoke(grant.id)">{{t('access_rights.revoke_delegated')}}</button>
      </article>
      <TablePagination selectable-size :page="delegatedPage" :last-page="delegatedLast" :size="delegatedSize" @go="goDelegated" @size="resizeDelegated" />
    </section>
    <dialog ref="delegateDialog" @close="clearDelegate">
      <form @submit.prevent="applyDelegate">
        <h4>{{t('access_rights.delegate')}}</h4>
        <p>{{t('access_rights.delegate_hint')}}</p>
        <p>{{selected?.warehouse.title}}</p>
        <label>{{t('access_rights.user')}}
          <select v-model.number="recipient" required :disabled="busy">
            <option :value="0" disabled>—</option>
            <option v-for="u in recipients" :key="u.id" :value="u.id">{{u.name}} ({{u.email}})</option>
          </select>
        </label>
        <label v-for="right in selected?.rights.filter(r=>r!=='view'&&r!=='manage_access')" :key="right">
          <input v-model="chosen" type="checkbox" :value="right" :disabled="busy" />{{rightLabel(right)}}
        </label>
        <div class="dialog-actions">
          <button type="submit" :disabled="busy||!recipient">{{t('access_rights.grant_submit')}}</button>
          <button type="button" :disabled="busy" @click="delegateDialog?.close()">{{t('form.cancel')}}</button>
        </div>
      </form>
    </dialog>
    <h4>{{ t('access_rights.outgoing') }}</h4>
    <AccessGrants />
    <section class="incoming">
      <div class="page-header">
        <h4>{{t('access_rights.history')}}</h4>
        <button type="button" :disabled="historyBusy" @click="loadHistory(1)">{{t('access_rights.refresh')}}</button>
      </div>
      <p v-if="historyError">{{historyError}}</p>
      <p v-else-if="historyBusy">{{t('form.loading')}}</p>
      <p v-else-if="!historyRows.length">{{t('access_rights.history_empty')}}</p>
      <article v-for="row in historyRows" :key="row.id" class="incoming-card">
        <strong>{{historyAction(row.action)}} — {{row.warehouse||('#'+row.grant_id)}}</strong>
        <div>{{t('access_rights.owner')}}: {{row.owner||'—'}} · {{t('access_rights.history_actor')}}: {{row.actor||'—'}}</div>
        <div>{{t('access_rights.user')}}: {{row.recipient||'—'}}</div>
        <div v-if="row.rights">{{row.rights.map(rightLabel).join(' · ')}}</div>
        <div v-if="row.reason==='parent_revoked'">{{t('access_rights.history_parent_revoked')}}</div>
        <small>{{formatDate(row.created_at)}}</small>
      </article>
      <TablePagination v-if="!historyError" selectable-size :page="historyPage" :last-page="historyLast" :size="historySize" :disabled="historyBusy" @go="loadHistory" @size="changeHistorySize" />
    </section>
  </div>
</template>

<script setup lang="ts">
import { formatApiError } from '~/composables/formatApiError'
import type { UserProfileResponse } from '~/repository/modules/userProfile'
import type { AccessRight, IncomingGrant, AccessGrantResponse, AccessHistoryRow } from '~/repository/modules/access'
const { t } = useI18n()
const {$api,$notify}=useNuxtApp()
const {currentUserId}=useCurrentUser()
const delegated=ref<AccessGrantResponse[]>([])
const {size:delegatedSize,last:delegatedLast,page:delegatedPage,visible:delegatedVisible,go:goDelegated,resize:resizeDelegated}=useLocalPagination(delegated)
const historyRows=ref<AccessHistoryRow[]>([])
const historyPage=ref(1)
const historySize=ref(10)
function changeHistorySize(size:number){historySize.value=size;void loadHistory(1)}
const historyLast=ref(1)
const historyBusy=ref(false)
const historyError=ref('')
function historyAction(action:string){
  return action==='access_grant.created'?t('access_rights.history_created'):action==='access_grant.updated'?t('access_rights.history_updated'):t('access_rights.history_revoked')
}
async function loadHistory(page:number){
  if(historyBusy.value)return
  historyBusy.value=true;historyError.value=''
  try{
    const result=await $api.access.history(page,historySize.value)
    historyRows.value=result.data;historyPage.value=result.meta.current_page;historyLast.value=result.meta.last_page
  }catch(e:any){historyRows.value=[];historyError.value=e?.data?.error||e?.message||String(e)}
  finally{historyBusy.value=false}
}
const delegateDialog=ref<HTMLDialogElement|null>(null)
const selected=ref<IncomingGrant|null>(null)
const recipients=ref<UserProfileResponse[]>([])
const recipient=ref(0)
const chosen=ref<AccessRight[]>([])
const busy=ref(false)
function clearDelegate(){selected.value=null;recipient.value=0;chosen.value=[];recipients.value=[]}
async function openDelegate(grant:IncomingGrant){
  try{
    clearDelegate()
    recipients.value=(await $api.userProfile.all()).filter(u=>u.id!==currentUserId.value&&u.id!==grant.owner.id&&!u.blocked_at)
    selected.value=grant;delegateDialog.value?.showModal()
  }catch(e:any){$notify.add(formatApiError(e,t('access_rights.grant_failed')),{type:'error',timer:10})}
}
async function applyDelegate(){
  if(!selected.value||!recipient.value||busy.value)return
  if(!confirm(t('access_rights.sensitive_confirm')))return
  busy.value=true
  try{
    await $api.access.delegate(selected.value.id,recipient.value,['view',...chosen.value])
    delegateDialog.value?.close();await loadIncoming();await loadHistory(1)
  }catch(e:any){$notify.add(formatApiError(e,t('access_rights.grant_failed')),{type:'error',timer:10})}
  finally{busy.value=false}
}
async function revoke(id:number){
  if(busy.value||!confirm(t('access_rights.sensitive_confirm')))return
  busy.value=true
  try{await $api.access.revokeDelegated(id);await loadIncoming();await loadHistory(1)}
  catch(e:any){$notify.add(formatApiError(e,t('access_rights.revoke_failed')),{type:'error',timer:10})}
  finally{busy.value=false}
}
const incoming=ref<IncomingGrant[]>([])
const {size:incomingSize,last:incomingLast,page:incomingPage,visible:incomingVisible,go:goIncoming,resize:resizeIncoming}=useLocalPagination(incoming)
const loading=ref(false)
const error=ref('')
let timer:ReturnType<typeof setInterval>|undefined
function rightLabel(r:AccessRight){
  const labels:Record<AccessRight,ReturnType<typeof t>>={
    view:t('access_rights.view'), create:t('access_rights.create'), modify:t('access_rights.edit'),
    move:t('access_rights.move'), catalog:t('access_rights.catalog'), replenish:t('access_rights.replenish'),
    writeoff:t('access_rights.writeoff'),correct:t('access_rights.correct'),return:t('access_rights.return'),delete:t('access_rights.delete'),restore:t('access_rights.restore'),labels:t('access_rights.labels'),manage_access:t('access_rights.manage_access')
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
  try{
    const [grants,children]=await Promise.all([$api.access.incoming(),$api.access.delegated()])
    incoming.value=grants;delegated.value=children
    if(selected.value&&!grants.some(g=>g.id===selected.value?.id&&g.rights.includes('manage_access')))delegateDialog.value?.close()
  }
  catch(e:any){incoming.value=[];delegated.value=[];delegateDialog.value?.close();error.value=e?.data?.error||e?.message||String(e)}
  finally{loading.value=false}
}
onMounted(()=>{
  void loadIncoming();void loadHistory(1)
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
dialog{background:var(--bg-elevated);color:var(--text);border:1px solid var(--border);border-radius:8px;max-width:90vw}
dialog form{display:grid;gap:12px}
.dialog-actions{display:flex;gap:8px}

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
