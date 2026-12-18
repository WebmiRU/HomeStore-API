<template>
  <div class="lists-page">
    <div class="page-header">
      <h3 class="page-title">{{ t('label_lists.list') }}</h3>
      <div class="page-actions">
        <BlankLabelButton @done="loadLists(meta.current_page)" />
        <NuxtLink to="/label-lists/create" class="btn-add">{{ t('common.add') }}</NuxtLink>
      </div>
    </div>

    <IndexTable size-selectable
      :rows="lists"
      :columns="columns"
      :loading="loading"
      :error="error"
      :empty-text="t('label_lists.no_lists')"
      :page="meta.current_page || 1"
      :last-page="meta.last_page"
      :open-to="(list) => `/label-lists/${list.id}`"
      @page="goToPage"
    >
      <template #cell-title="{ row: list }">
        {{ list.title }}
        <span
          v-if="list.codes_count"
          class="blank-badge"
          :title="t('label_lists.codes_generated', { count: list.codes_count })"
        >
          {{ t('label_lists.preset_without_text') }}
        </span>
      </template>
      <template #cell-label_preset="{ row: list }">
        <!-- Шаблон удаляется мягко, а список его переживает: название остаётся
             видимым с пометкой, назначить можно другой. -->
        <span v-if="list.label_preset"
          >{{ list.label_preset.title
          }}<template v-if="list.label_preset.deleted">{{
            t('placeholders.deleted')
          }}</template></span
        >
        <span v-else class="muted">{{ t('label_lists.no_template') }}</span>
      </template>
      <template #cell-user="{ row: list }">
        <NuxtLink v-if="list.user" :to="`/users/${list.user.id}`" class="row-link">{{
          list.user.name
        }}</NuxtLink>
        <span v-else class="muted">—</span>
      </template>
      <template #cell-full_sheets="{ row: list }">
        <span v-if="list.sheet_stats" class="sheet-ratio" :class="{ 'sheet-complete': list.sheet_stats.total_sheets > 0 && list.sheet_stats.full_sheets === list.sheet_stats.total_sheets }" :title="t('label_lists.sheet_total_labels', { count: list.sheet_stats.labels_count })">
          {{ list.sheet_stats.full_sheets }} / {{ list.sheet_stats.total_sheets }}
        </span>
        <span v-else class="muted">—</span>
      </template>
      <template #cell-last_sheet="{ row: list }">
        <div v-if="list.sheet_stats" class="sheet-fill" :class="{ 'sheet-complete': list.sheet_stats.free_slots === 0 }">
          <strong class="sheet-ratio">{{ list.sheet_stats.last_sheet_labels }} / {{ list.sheet_stats.labels_per_sheet }}</strong>
          <progress :value="list.sheet_stats.last_sheet_labels" :max="list.sheet_stats.labels_per_sheet" :aria-label="t('label_lists.last_sheet')" />
          <small v-if="list.sheet_stats.labels_count === 0" class="muted">{{ t('label_lists.sheet_empty') }}</small>
          <small v-else-if="list.sheet_stats.free_slots === 0">{{ t('label_lists.sheet_filled') }}</small>
          <small v-else class="muted">{{ t('label_lists.sheet_free', { count: list.sheet_stats.free_slots }) }}</small>
        </div>
        <span v-else class="muted">—</span>
      </template>
      <template #cell-has_collisions="{ row: list }">
        <NuxtLink v-if="list.has_collisions" to="/code-conflicts" :title="t('codes.print_collision_warning')" class="collision-link"><CollisionBadge :value="true" /></NuxtLink>
        <CollisionBadge v-else :value="list.has_collisions" />
      </template>
      <template #cell-created_at="{ row: list }">{{ formatDate(list.created_at) }}</template>
      <template #cell-updated_at="{ row: list }">{{ formatDate(list.updated_at) }}</template>
      <template #actions="{ row: list }">
        <NuxtLink
          :to="`/label-lists/${list.id}`"
          class="action-link action-edit"
          :title="t('common.edit')"
          :aria-label="t('common.edit')"
        >
          <img src="/img/icon/edit.svg" class="action-icon" alt="" />
        </NuxtLink>
        <a
          href="#"
          class="action-link action-del"
          :title="t('common.delete')"
          :aria-label="t('common.delete')"
          @click.prevent="deleteList(list)"
        >
          <img src="/img/icon/delete.svg" class="action-icon" alt="" />
        </a>
        <button
          type="button"
          class="action-link action-print"
          :title="t('label_lists.direct_print')"
          :aria-label="t('label_lists.direct_print')"
          :disabled="downloading !== null"
          @click.stop="downloadPdf(list.id, false, true)"
        >
          <img src="/img/icon/print.svg" class="action-icon" alt="" />
        </button>
        <a
          href="#"
          class="action-link action-download"
          :title="t('label_lists.shared_print')"
          :aria-label="t('label_lists.shared_print')"
          :class="{ disabled: downloading === list.id }"
          @click.prevent="downloadPdf(list.id)"
        >
          <img
            v-if="downloading !== list.id"
            src="/img/icon/download.svg"
            class="action-icon"
            alt=""
          />
          <span v-else class="download-spinner">...</span>
        </a>
      </template>
    </IndexTable>
    <section v-if="sharedLists.length || sharedError" class="shared-lists">
      <h4>{{t('label_lists.shared')}}</h4>
      <p>{{t('label_lists.shared_hint')}}</p>
      <p v-if="sharedError">{{sharedError}}</p>
      <div v-for="list in sharedLists" :key="list.id" class="shared-row">
        <span>{{list.title}} — {{list.owner_name}} ({{list.preset_title}})</span>
        <div class="shared-actions">
          <button
            type="button"
            class="action-link action-print"
            :title="t('label_lists.direct_print')"
            :aria-label="t('label_lists.direct_print')"
            :disabled="downloading !== null"
            @click="downloadPdf(list.id, true, true)"
          >
            <img src="/img/icon/print.svg" class="action-icon" alt="" />
          </button>
          <button
            type="button"
            class="action-link action-download shared-download"
            :title="t('label_lists.shared_print')"
            :aria-label="t('label_lists.shared_print')"
            :disabled="downloading !== null"
            @click="downloadPdf(list.id, true)"
          >
            <img src="/img/icon/download.svg" class="action-icon" alt="" />
          </button>
        </div>
      </div>
      <TablePagination selectable-size :page="sharedPage" :last-page="sharedLast" :size="sharedSize" @go="loadShared" @size="changeSharedSize" />
    </section>
  </div>
</template>

<script setup lang="ts">
import { ref, computed, onMounted, onBeforeUnmount, watch } from 'vue'
import type { LabelListResponse, SharedLabelSet } from '~/repository/modules/labelList'
import { formatApiError, readBlobApiError } from '~/composables/formatApiError'
import { useCurrentUser } from '~/composables/useCurrentUser'

import { printLabels } from '~/utils/printLabels'

const { $api, $notify } = useNuxtApp()
const { t } = useI18n()
const { isOwner } = useCurrentUser()
const route = useRoute()
const router = useRouter()
const { perPage } = usePageSize()

const lists = ref<LabelListResponse[]>([])
const sharedLists=ref<SharedLabelSet[]>([])
const sharedPage=ref(1)
const sharedSize=ref(10)
function changeSharedSize(size:number){sharedSize.value=size;void loadShared(1)}
const sharedLast=ref(1)
const sharedError=ref('')
let sharedTimer:ReturnType<typeof setInterval>|undefined
let sharedSeq=0
async function loadShared(page=sharedPage.value){
  const seq=++sharedSeq
  try{
    const result=await $api.labelList.shared(page,sharedSize.value)
    if(seq!==sharedSeq)return
    sharedLists.value=result.data;sharedPage.value=result.meta.current_page;sharedLast.value=result.meta.last_page;sharedError.value=''
  }catch(e:any){
    if(seq!==sharedSeq)return
    sharedLists.value=[];sharedError.value=formatApiError(e,t('label_lists.download_failed'))
  }
}
function refreshShared(){void loadShared()}
const loading = ref(true)
const error = ref<string | null>(null)
const meta = ref<{ current_page: number; last_page: number }>({ current_page: 0, last_page: 0 })

const showOwnerColumn = computed(() => lists.value.some((l) => l.user && l.user.id))

const columns = computed(() => [
  { key: 'id', label: 'ID' },
  { key: 'title', label: t('common.title') },
  { key: 'label_preset', label: t('label_lists.template') },
  { key: 'full_sheets', label: t('label_lists.full_sheets') },
  { key: 'last_sheet', label: t('label_lists.last_sheet') },
  { key: 'has_collisions', label: t('codes.collisions_column') },
  { key: 'created_at', label: t('common.created') },
  { key: 'updated_at', label: t('common.updated') },
  ...(showOwnerColumn.value ? [{ key: 'user', label: t('common.owner') }] : []),
])
const downloading = ref<number | null>(null)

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

async function loadLists(page?: number) {
  loading.value = true
  error.value = null
  try {
    const result = await $api.labelList.list(page, perPage.value)
    lists.value = result.data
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

async function downloadPdf(id: number, shared=false, direct=false) {
  if (downloading.value !== null) return
  downloading.value = id
  try {
    const row = shared ? undefined : lists.value.find(l=>l.id===id)
    let hasCollisions = row?.has_collisions
    try {
      const current = await (shared ? $api.labelList.sharedCollisions(id) : $api.labelList.get(id))
      hasCollisions = current.has_collisions
      if (row) row.has_collisions = hasCollisions
    } catch { /* Keep the last known status; do not prevent downloading. */ }
    if (hasCollisions) window.alert(t('codes.download_collision_notice'))
    if (direct) { await printLabels(await $api.labelList.printDocument(id, shared)); return }
    const blob = await (shared?$api.labelList.generateShared(id):$api.labelList.generate(id))
    const url = URL.createObjectURL(blob)
    const a = document.createElement('a')
    a.href = url
    a.download = `labels-${id}.pdf`
    document.body.appendChild(a)
    a.click()
    document.body.removeChild(a)
    URL.revokeObjectURL(url)
    $notify.add(t('label_lists.download_started'), { type: 'success' })
  } catch (err: any) {
    if(shared)void loadShared()
    $notify.add(await readBlobApiError(err, t(direct ? 'label_lists.direct_print_failed' : 'label_lists.download_failed')), {
      type: 'error',
      timer: 10,
    })
  } finally {
    downloading.value = null
  }
}

async function deleteList(list: LabelListResponse) {
  // Набор с кодами удаляется не вместе с кодами: наклейки уже наклеены.
  // Без этой оговорки выглядит так, будто мы только что потеряли кусок
  // этикеток, который печатали специально.
  const question = list.codes_count
    ? t('label_lists.delete_confirm_codes', { title: list.title, count: list.codes_count })
    : t('label_lists.delete_confirm', { title: list.title })

  if (!confirm(question)) return

  try {
    await $api.labelList.delete(list.id)
    $notify.add(t('label_lists.delete_done'), { type: 'success' })
    await loadLists(meta.value.current_page)
  } catch (err: any) {
    $notify.add(formatApiError(err, t('list_common.delete_failed')), { type: 'error', timer: 10 })
  }
}

onMounted(() => {
  const page = Number(route.query.page) || 1
  loadLists(page);void loadShared(1)
  window.addEventListener('focus',refreshShared)
  window.addEventListener('homestore-access-denied',refreshShared)
  sharedTimer=setInterval(()=>{if(document.visibilityState==='visible')refreshShared()},15000)
})
onBeforeUnmount(()=>{
  ++sharedSeq;window.removeEventListener('focus',refreshShared);window.removeEventListener('homestore-access-denied',refreshShared)
  if(sharedTimer!==undefined)clearInterval(sharedTimer)
})

watch(
  () => [route.query.page, route.query.per_page],
  () => {
    const page = Number(route.query.page) || 1
    loadLists(page)
  },
)
</script>

<style scoped>
.shared-lists{margin-top:24px}
.shared-row{display:flex;justify-content:space-between;align-items:center;gap:12px;padding:8px;border-bottom:1px solid var(--border)}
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

.page-actions {
  display: flex;
  align-items: center;
  gap: 8px;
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

.action-print,
.shared-download { background: transparent; border: 0; padding: 0; font: inherit; font-size: 13px; cursor: pointer; }
.action-print:disabled,
.shared-download:disabled { opacity: .5; cursor: default; }
.shared-actions { display: flex; align-items: center; flex-shrink: 0; }

.action-link img.action-icon {
  width: 18px;
  height: 18px;
  display: block;
}

.action-link:hover {
  color: var(--link-hover);
}

.action-download {
  color: var(--success);
}

.action-download:hover {
  color: var(--success-ink);
}

.action-download.disabled {
  opacity: 0.4;
  cursor: wait;
  color: var(--text-faint);
}

.action-del {
  color: var(--danger);
}

.action-del:hover {
  color: var(--danger);
}

.blank-badge {
  display: inline-block;
  margin-left: 8px;
  padding: 1px 7px;
  font-size: 11px;
  color: var(--note-ink);
  background: var(--note-bg);
  border: 1px solid var(--note);
  border-radius: 3px;
  vertical-align: middle;
}

@media (max-width: 768px) {
  .page-header {
    flex-wrap: wrap;
    gap: 8px;
  }
}
.sheet-ratio{font-variant-numeric:tabular-nums;white-space:nowrap}
.sheet-fill{display:grid;gap:3px;min-width:0;max-width:160px}
.sheet-fill progress{width:100%;height:6px;accent-color:var(--accent);border:0}
.sheet-fill small{font-size:.8rem;white-space:normal;overflow-wrap:anywhere}
.sheet-complete{color:var(--success-ink)}
.sheet-complete progress{accent-color:var(--success)}
.collision-link{display:inline-block;text-decoration:none}.collision-link:hover{filter:brightness(1.1)}</style>
