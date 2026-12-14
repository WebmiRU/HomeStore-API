<template>
  <div class="users-page">
    <div class="page-header">
      <h3 class="page-title">{{ t('team.users_title') }}</h3>
      <NuxtLink v-if="allowed" to="/users/create" class="btn-add">{{ t('common.add') }}</NuxtLink>
    </div>

    <IndexTable size-selectable
      :rows="users"
      :columns="columns"
      :loading="loading"
      :error="error"
      :empty-text="t('team.no_users')"
      :page="meta.current_page || 1"
      :last-page="meta.last_page"
      :open-to="(u) => `/users/${u.id}`"
      @page="goToPage"
    >
      <template #cell-avatar="{ row: u }">
        <UserAvatar :user="u" :size="48" lightbox />
      </template>
      <template #cell-name="{ row: u }">{{ u.name }}</template>
      <template #cell-status="{ row: u }">{{ u.id === currentUserId && allowed ? 'root' : u.blocked_at ? t('team.blocked') : t('team.active') }}</template>
      <template #cell-created_at="{ row: u }">{{ formatDate(u.created_at) }}</template>
      <template #actions="{ row: u }">
        <button v-if="allowed" type="button" :disabled="busy" @click="openScoped(u.id)">{{ t('team.object_transfer') }}</button>
        <button v-if="allowed && u.id !== currentUserId" type="button" :disabled="busy" @click="toggleBlocked(u)">
          {{ u.blocked_at ? t('team.unblock') : t('team.block') }}
        </button>
        <NuxtLink
          :to="`/users/${u.id}`"
          :class="allowed || u.id === currentUserId ? 'action-link action-edit' : 'action-link action-view'"
          :title="t('common.edit')"
          :aria-label="t('common.edit')"
        >
          <img :src="allowed || u.id === currentUserId ? '/img/icon/edit.svg' : '/img/icon/view.svg'" class="action-icon" alt="" />
        </NuxtLink>
        <a
          v-if="allowed && u.id !== currentUserId"
          href="#"
          class="action-link action-del"
          :title="t('common.delete')"
          :aria-label="t('common.delete')"
          @click.prevent="deleteUser(u.id)"
        >
          <img src="/img/icon/delete.svg" class="action-icon" alt="" />
        </a>
      </template>
    </IndexTable>
    <section v-if="allowed" class="recovery-panel">
      <h3>{{ t('team.recovery') }}</h3>
      <p>{{ t('team.recovery_hint') }}</p>
      <button type="button" :disabled="busy" @click="loadRecovery">{{ t('team.load_recovery') }}</button>
      <p v-if="recoveryLoaded && !deleted.length">{{ t('team.no_deleted') }}</p>
      <p v-if="truncated">{{ t('team.recovery_truncated') }}</p>
      <div v-for="u in deleted" :key="u.id" class="recovery-row">
        <strong>{{ u.name }} ({{ u.email }})</strong>
        <span>{{ t('team.owned_counts', {warehouses:u.warehouses,stores:u.stores,items:u.items}) }}</span>
        <button type="button" :disabled="busy" @click="showOwnership(u.id)">{{ t('team.ownership_preview') }}</button>
        <button type="button" :disabled="busy" @click="openScoped(u.id)">{{ t('team.object_transfer') }}</button>
        <button type="button" :disabled="busy" @click="openTransfer(u.id)">{{ t('team.transfer') }}</button>
        <button type="button" :disabled="busy" @click="restoreUser(u.id)">{{ t('team.restore_blocked') }}</button>
      </div>
    </section>
    <dialog ref="scopedDialog" @close="clearScoped">
      <form @submit.prevent="applyScoped">
        <h3>{{t('team.object_transfer')}}</h3>
        <p>{{t('team.object_transfer_hint')}}</p>
        <label>{{t('team.transfer_type')}}
          <select v-model="scopedKind" :disabled="busy" @change="changeScopedKind">
            <option value="warehouse">{{t('team.transfer_kind_warehouse')}}</option>
            <option value="item">{{t('team.transfer_kind_item')}}</option>
          </select>
        </label>
        <label>{{t('team.object_search')}}
          <input v-model="scopedSearch" :disabled="busy" maxlength="255" @keydown.enter.prevent="loadScopedObjects(1)" />
        </label>
        <button type="button" :disabled="busy" @click="loadScopedObjects(1)">{{t('team.object_search')}}</button>
        <label>{{t('team.object_select')}}
          <select v-model.number="scopedEntity" :disabled="busy" @change="resetScopedPlan">
            <option :value="0">—</option>
            <option v-for="o in scopedObjects" :key="o.id" :value="o.id">{{o.title}} (#{{o.id}})</option>
          </select>
        </label>
        <div v-if="scopedLastPage>1" class="recovery-row">
          <button type="button" :disabled="busy||scopedPage<=1" @click="loadScopedObjects(scopedPage-1)">{{t('common.back')}}</button>
          <span>{{scopedPage}} / {{scopedLastPage}}</span>
          <button type="button" :disabled="busy||scopedPage>=scopedLastPage" @click="loadScopedObjects(scopedPage+1)">{{t('common.forward')}}</button>
        </div>
        <label>{{t('team.transfer_target')}}
          <select v-model.number="scopedTarget" :disabled="busy" @change="resetScopedPlan">
            <option :value="0">—</option>
            <option v-for="u in scopedRecipients" :key="u.id" :value="u.id">{{u.name}} ({{u.email}})</option>
          </select>
        </label>
        <button type="button" :disabled="busy||!scopedEntity||!scopedTarget" @click="loadScopedPlan">{{t('team.ownership_preview')}}</button>
        <template v-if="scopedPlan">
          <table class="transfer-counts">
            <thead><tr><th>{{t('team.transfer_type')}}</th><th>{{t('team.transfer_source_count')}}</th></tr></thead>
            <tbody><tr v-for="(n,k) in scopedPlan.counts" :key="k"><td>{{transferKind(String(k))}}</td><td>{{n}}</td></tr></tbody>
          </table>
          <p v-for="b in scopedPlan.blockers" :key="b">{{t(('team.object_error_'+b) as TranslationKey)}}</p>
          <template v-if="scopedPlan.allowed">
            <label>{{t('team.current_password')}} <input v-model="scopedPassword" type="password" autocomplete="current-password" maxlength="72" required /></label>
            <label>{{t('team.transfer_reason')}} <input v-model="scopedReason" maxlength="255" required /></label>
            <label><input v-model="scopedConfirmed" type="checkbox" required />{{t('team.object_confirm')}}</label>
          </template>
        </template>
        <div class="recovery-row">
          <button type="submit" :disabled="busy||!scopedPlan?.allowed||!scopedConfirmed">{{t('team.object_transfer')}}</button>
          <button type="button" :disabled="busy" @click="scopedDialog?.close()">{{t('form.cancel')}}</button>
        </div>
      </form>
    </dialog>
    <dialog ref="transferDialog" @close="clearTransfer">
      <form @submit.prevent="applyTransfer">
        <h3>{{ t('team.transfer') }}</h3>
        <p>{{ t('team.transfer_hint') }}</p>
        <label>{{ t('team.transfer_target') }}
          <select v-model.number="transferTarget" @change="transferPlan=null;transferConfirmed=false" :disabled="busy">
            <option :value="0">—</option>
            <option v-for="u in recipients" :key="u.id" :value="u.id">{{u.name}} ({{u.email}})</option>
          </select>
        </label>
        <button type="button" :disabled="busy || !transferTarget" @click="loadTransfer">{{t('team.ownership_preview')}}</button>
        <template v-if="transferPlan">
          <table class="transfer-counts">
            <thead><tr><th>{{t('team.transfer_type')}}</th><th>{{t('team.transfer_source_count')}}</th><th>{{t('team.transfer_target_count')}}</th></tr></thead>
            <tbody><tr v-for="(n,k) in transferPlan.counts" :key="k"><td>{{transferKind(String(k))}}</td><td>{{n}}</td><td>{{transferPlan.target_counts[k] ?? 0}}</td></tr></tbody>
          </table>
          <p v-for="b in transferPlan.blockers" :key="b">{{transferBlocker(b)}}</p>
          <template v-if="transferPlan.allowed">
            <label>{{t('team.current_password')}} <input v-model="transferPassword" type="password" autocomplete="current-password" maxlength="72" required /></label>
            <label>{{t('team.transfer_reason')}} <input v-model="transferReason" maxlength="255" required /></label>
            <label><input v-model="transferConfirmed" type="checkbox" required /> {{t('team.transfer_confirm')}}</label>
          </template>
        </template>
        <div class="recovery-row">
          <button type="submit" :disabled="busy || !transferPlan?.allowed || !transferConfirmed">{{t('team.transfer')}}</button>
          <button type="button" :disabled="busy" @click="transferDialog?.close()">{{t('form.cancel')}}</button>
        </div>
      </form>
    </dialog>
    <dialog ref="recoveryDialog" @close="clearRecovery">
      <form @submit.prevent="applyRecovery">
        <h3>{{ t('team.restore_blocked') }}</h3>
        <p>{{ t('team.restore_confirm') }}</p>
        <label>{{ t('team.current_password') }} <input v-model="recoveryPassword" type="password" autocomplete="current-password" required maxlength="72" /></label>
        <label>{{ t('team.recovery_reason') }} <input v-model="recoveryReason" type="text" required maxlength="255" /></label>
        <div class="recovery-row">
          <button type="submit" :disabled="busy">{{ t('team.restore_blocked') }}</button>
          <button type="button" :disabled="busy" @click="recoveryDialog?.close()">{{ t('form.cancel') }}</button>
        </div>
      </form>
    </dialog>
  </div>
</template>

<script setup lang="ts">
import { ref, computed, onMounted, watch } from 'vue'
import { formatApiError } from '~/composables/formatApiError'
import type { TranslationKey } from '~/i18n/ru'
import type { UserProfileResponse, DeletedUser, TransferPlan, ObjectKind, TransferObject, ObjectTransferPlan } from '~/repository/modules/userProfile'

const { $api, $notify } = useNuxtApp()
const { t } = useI18n()
const { allowed } = useSystemAccess()
const { currentUserId } = useCurrentUser()
const route = useRoute()
const router = useRouter()
const { perPage } = usePageSize()

const users = ref<UserProfileResponse[]>([])
const busy = ref(false)
const scopedDialog=ref<HTMLDialogElement|null>(null)
const scopedSource=ref<number|null>(null)
const scopedKind=ref<ObjectKind>('warehouse')
const scopedSearch=ref('')
const scopedObjects=ref<TransferObject[]>([])
const scopedPage=ref(1)
const scopedLastPage=ref(1)
const scopedEntity=ref(0)
const scopedTarget=ref(0)
const scopedRecipients=ref<UserProfileResponse[]>([])
const scopedPlan=ref<ObjectTransferPlan|null>(null)
const scopedPassword=ref('')
const scopedReason=ref('')
const scopedConfirmed=ref(false)
function resetScopedPlan(){
  scopedPlan.value=null;scopedPassword.value='';scopedReason.value='';scopedConfirmed.value=false
}
function clearScoped(){
  scopedSource.value=null;scopedKind.value='warehouse';scopedSearch.value='';scopedObjects.value=[]
  scopedEntity.value=0;scopedTarget.value=0;scopedPage.value=1;scopedLastPage.value=1
  resetScopedPlan()
}
async function fetchScopedObjects(page:number){
  const id=scopedSource.value
  if(id===null)return
  scopedEntity.value=0;resetScopedPlan();scopedObjects.value=[]
  const result=await $api.userProfile.transferObjects(id,scopedKind.value,page,scopedSearch.value)
  scopedObjects.value=result.data;scopedPage.value=result.meta.current_page;scopedLastPage.value=result.meta.last_page
}
async function openScoped(id:number){
  await adminAction(async()=>{
    clearScoped();scopedSource.value=id
    scopedRecipients.value=(await $api.userProfile.all()).filter(u=>u.id!==id&&!u.blocked_at)
    await fetchScopedObjects(1)
    scopedDialog.value?.showModal()
  })
}
async function loadScopedObjects(page:number){await adminAction(()=>fetchScopedObjects(page))}
async function changeScopedKind(){scopedSearch.value='';await loadScopedObjects(1)}
async function loadScopedPlan(){
  const id=scopedSource.value
  if(id===null||!scopedEntity.value||!scopedTarget.value)return
  await adminAction(async()=>{
    resetScopedPlan()
    scopedPlan.value=await $api.userProfile.objectTransferPreview(id,scopedKind.value,scopedEntity.value,scopedTarget.value)
  })
}
async function applyScoped(){
  const id=scopedSource.value,plan=scopedPlan.value
  if(id===null||!plan?.allowed||!scopedConfirmed.value)return
  await adminAction(async()=>{
    const password=scopedPassword.value;scopedPassword.value=''
    await $api.userProfile.objectTransfer(id,plan,password,scopedReason.value)
    scopedDialog.value?.close()
    if(recoveryLoaded.value)await fetchRecovery()
    await loadUsers(meta.value.current_page)
  })
}
const transferDialog=ref<HTMLDialogElement|null>(null)
const transferSource=ref<number|null>(null)
const transferTarget=ref(0)
const recipients=ref<UserProfileResponse[]>([])
const transferPlan=ref<TransferPlan|null>(null)
const transferPassword=ref('')
const transferReason=ref('')
const transferConfirmed=ref(false)
function transferKind(key:string){return t(('team.transfer_kind_'+key) as TranslationKey)}
function transferBlocker(code:string){
  const [kind,detail]=code.split(':',2)
  if(detail)return t(('team.transfer_error_'+kind) as TranslationKey,{type:transferKind(detail)})
  return t(('team.transfer_error_'+kind) as TranslationKey)
}
function clearTransfer(){
  transferSource.value=null;transferTarget.value=0;transferPlan.value=null
  transferPassword.value='';transferReason.value='';transferConfirmed.value=false
}
async function openTransfer(id:number){
  await adminAction(async()=>{
    clearTransfer();transferSource.value=id
    recipients.value=(await $api.userProfile.all()).filter(u=>u.id!==id&&!u.blocked_at)
    transferDialog.value?.showModal()
  })
}
async function loadTransfer(){
  const id=transferSource.value
  if(id===null||!transferTarget.value)return
  await adminAction(async()=>{
    transferPlan.value=null;transferConfirmed.value=false
    transferPlan.value=await $api.userProfile.transferPreview(id,transferTarget.value)
  })
}
async function applyTransfer(){
  const id=transferSource.value,plan=transferPlan.value
  if(id===null||!plan?.allowed||!transferConfirmed.value)return
  await adminAction(async()=>{
    const password=transferPassword.value;transferPassword.value=''
    await $api.userProfile.transfer(id,transferTarget.value,plan,password,transferReason.value,transferConfirmed.value)
    transferDialog.value?.close()
    await fetchRecovery();await loadUsers(meta.value.current_page)
  })
}
const recoveryDialog = ref<HTMLDialogElement|null>(null)
const recoveryId = ref<number|null>(null)
const recoveryPassword = ref('')
const recoveryReason = ref('')
function clearRecovery(){ recoveryId.value=null; recoveryPassword.value=''; recoveryReason.value='' }
const deleted = ref<DeletedUser[]>([])
const recoveryLoaded = ref(false)
const truncated = ref(false)
const columns = computed(() => [
  { key: 'id', label: 'ID' },
  { key: 'avatar', label: t('team.avatar'), class: 'img-col' },
  { key: 'name', label: t('common.name') },
  { key: 'email', label: 'E-mail' },
  { key: 'status', label: t('team.status') },
  { key: 'created_at', label: t('common.created') },
])
const loading = ref(true)
const error = ref<string | null>(null)
const meta = ref<{ current_page: number; last_page: number }>({ current_page: 0, last_page: 0 })

async function loadUsers(page?: number) {
  loading.value = true
  error.value = null
  try {
    const result = await $api.userProfile.list(page, perPage.value)
    users.value = result.data
    meta.value = {
      current_page: result.meta.current_page,
      last_page: result.meta.last_page,
    }
  } catch (err: any) {
    error.value = err?.data?.error || err?.message || String(err)
  } finally {
    loading.value = false
  }
}

function goToPage(page: number) {
  router.push({ query: { ...route.query, page } })
}

function formatDate(iso: string): string {
  if (!iso) return ''
  const d = new Date(iso)
  return d.toLocaleString('ru-RU', {
    day: '2-digit',
    month: '2-digit',
    year: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  })
}

async function adminAction(action:()=>Promise<void>) {
  if (!allowed.value || busy.value) return
  busy.value=true
  try { await action() }
  catch(err:any) { $notify.add(formatApiError(err,t('form.save_failed')), {type:'error',timer:10}) }
  finally { busy.value=false }
}
async function toggleBlocked(u:UserProfileResponse) {
  if (!confirm(t(u.blocked_at ? 'team.unblock_confirm' : 'team.block_confirm'))) return
  await adminAction(async()=>{
    await $api.userProfile.setBlocked(u.id,!u.blocked_at)
    await loadUsers(meta.value.current_page)
  })
}
async function fetchRecovery() {
  const result=await $api.userProfile.recovery()
  deleted.value=result.data;truncated.value=result.truncated;recoveryLoaded.value=true
}
async function loadRecovery() { await adminAction(fetchRecovery) }
function restoreUser(id:number) {
  if(!allowed.value||busy.value)return
  clearRecovery();recoveryId.value=id;recoveryDialog.value?.showModal()
}
async function applyRecovery(){
  const id=recoveryId.value
  if(id===null)return
  await adminAction(async()=>{
    const password=recoveryPassword.value
    recoveryPassword.value=''
    await $api.userProfile.recover(id,password,recoveryReason.value)
    recoveryDialog.value?.close()
    await fetchRecovery()
    await loadUsers(meta.value.current_page)
  })
}
async function ownershipSummary(id:number) {
  return t('team.ownership_summary',await $api.userProfile.ownershipPreview(id))
}
async function showOwnership(id:number) {
  await adminAction(async()=>{ alert(await ownershipSummary(id)) })
}
async function deleteUser(id: number) {
  if (!allowed.value || id === currentUserId.value) return
  await adminAction(async()=>{
    const summary=await ownershipSummary(id)
    if (!confirm(summary+'\n\n'+t('team.delete_confirm'))) return
    await $api.userProfile.delete(id)
    $notify.add(t('team.delete_done'), { type: 'success' })
    await loadUsers(meta.value.current_page)
    if (recoveryLoaded.value) await fetchRecovery()
  })
}

onMounted(() => {
  const page = Number(route.query.page) || 1
  loadUsers(page)
})

watch(
  () => [route.query.page, route.query.per_page],
  () => {
    const page = Number(route.query.page) || 1
    loadUsers(page)
  },
)
</script>

<style scoped>
dialog{background:var(--bg-elevated);color:var(--text);border:1px solid var(--border);border-radius:8px;max-width:90vw}
dialog label{display:flex;flex-direction:column;gap:4px;margin:12px 0}
dialog input{padding:8px}
.transfer-counts{width:100%;border-collapse:collapse}
.transfer-counts th,.transfer-counts td{padding:4px 8px;border-bottom:1px solid var(--border);text-align:left}
.recovery-panel{margin-top:24px;padding:12px;border-top:1px solid var(--border)}
.recovery-row{display:flex;flex-wrap:wrap;gap:12px;align-items:center;margin-top:12px}
.recovery-row span{flex:1}
.page-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 16px;
}

.page-title {
  margin: 0;
  font-size: 18px;
  color: var(--text-secondary);
}

.btn-add {
  padding: 6px 16px;
  font-size: 14px;
  background: var(--accent-bg);
  color: var(--accent-ink);
  border: 1px solid var(--accent);
  border-radius: 4px;
  text-decoration: none;
  cursor: pointer;
}

.btn-add:hover {
  background: var(--accent);
}

.loading,
.error,
.empty {
  padding: 20px;
  color: var(--text-muted);
}

.error {
  color: var(--danger);
  background: var(--danger-bg);
  border-radius: 4px;
}

.actions {
  white-space: nowrap;
}

.action-link {
  color: var(--link);
  text-decoration: none;
  margin-right: 8px;
  font-size: 13px;
  display: inline-flex;
  align-items: center;
  vertical-align: middle;
}

.action-link img.action-icon {
  width: 18px;
  height: 18px;
  display: block;
}

.action-link:hover {
  color: var(--link-hover);
}

.action-del {
  color: var(--danger);
}

.action-del:hover {
  color: var(--danger);
}

@media (max-width: 768px) {
  .page-header {
    flex-wrap: wrap;
    gap: 8px;
  }
}
</style>
