<template>
  <dialog ref="dialog" class="placement-dialog" @cancel.prevent="close">
    <form @submit.prevent="submit">
      <h3>{{ t('placement.open') }}</h3>
      <p v-if="loading">{{ t('common.loading') }}</p>
      <div v-else-if="loadError" role="alert" class="placement-error">{{ loadError }}</div>
      <template v-else>
        <label>{{ t('placement.destination') }}
          <input v-model="filter" :placeholder="t('placement.filter')" :disabled="busy" />
          <select v-model="destination" :disabled="busy">
            <option :value="null" disabled>{{ t('placement.choose') }}</option>
            <option v-for="store in visibleStores" :key="store.id" :value="store.id">{{ path(store) }}</option>
          </select>
        </label>
        <label>{{ t('placement.scan') }}
          <span class="code-field">
            <input ref="codeInput" v-model="code" :disabled="busy || lookingUp" @keydown="codeKey" @keydown.enter.prevent.stop="lookup(code)" @keydown.tab="codeTab" />
            <button type="button" :disabled="busy || lookingUp || !code.trim()" @click="lookup(code)">{{ t('common.search') }}</button>
          </span>
        </label>
        <label class="quantity-toggle"><input v-model="setQuantity" type="checkbox" :disabled="busy" /> {{ t('placement.set_quantity') }}</label>
        <p>{{ t(setQuantity ? 'placement.absolute_hint' : 'placement.keep_hint') }}</p>
        <div class="rows">
          <div class="placement-row" v-for="row in rows" :key="row.item_id">
            <div>
              <strong>{{ row.title }}</strong>
              <small>{{ row.store_id == null ? t('placement.no_store') : (stores.find(s => s.id === row.store_id) ? path(stores.find(s => s.id === row.store_id)!) : String(row.store_id)) }}</small>
              <small v-if="row.special">{{ t('placement.special') }}</small>
              <small v-else-if="!row.canCorrect && setQuantity">{{ t('placement.no_correct') }}</small>
              <small v-if="row.quantity !== null">{{ t('placement.current', { count: row.quantity }) }}</small>
            </div>
            <label v-if="setQuantity && !row.special">
              {{ t('placement.new_quantity') }}
              <input v-model.number="row.count" type="number" min="0" step="1" :disabled="busy || !row.canCorrect" />
            </label>
            <span v-else>{{ row.quantity ?? '—' }}</span>
          </div>
        </div>
        <p v-if="setQuantity && changed" class="warning">{{ t('placement.change_warning', { count: changed }) }}</p>
      </template>
      <p v-if="error" role="alert" class="placement-error">{{ error }}</p>
      <footer>
        <button type="button" :disabled="busy" @click="close">{{ t('common.cancel') }}</button>
        <button type="submit" class="placement-confirm" :disabled="!valid">{{ t(busy ? 'main.submitting' : 'placement.confirm') }}</button>
      </footer>
    </form>
  </dialog>
</template>
<script setup lang="ts">
import type { StoreResponse } from '~/repository/modules/store'
import { keyToLatin } from '~/utils/scanKey'
const props = defineProps<{ items: { item_id: number; count: number }[] }>()
const emit = defineEmits<{ close: []; done: [ids: number[]] }>()
const { t } = useI18n()
const { $api, $notify } = useNuxtApp()
type Row = { item_id: number; title: string; store_id: number | null; quantity: number | null; count: number; special: boolean; canCorrect: boolean; owner: number | null | undefined }
const dialog = ref<HTMLDialogElement>()
const codeInput = ref<HTMLInputElement>()
const rows = ref<Row[]>([])
const stores = ref<StoreResponse[]>([])
const destination = ref<number | null>(null)
const filter = ref('')
const code = ref('')
const setQuantity = ref(true)
const loading = ref(true)
const loadError = ref('')
const error = ref('')
const busy = ref(false)
const lookingUp = ref(false)
let alive = true
function path(store: StoreResponse) {
  const parents = [...(store.parents ?? [])]
  if (parents.length > 1 && parents[0]?.parent_id != null && parents.at(-1)?.parent_id == null) parents.reverse()
  return [store.warehouse?.title, ...parents.map(p => p.title), store.title].filter(Boolean).join(' / ')
}
const destinations = computed(() => stores.value.filter(s => s.can_move !== false && rows.value.every(r => r.owner == null || s.user_id == null || r.owner === s.user_id)))
const visibleStores = computed(() => destinations.value.filter(s => s.id === destination.value || path(s).toLowerCase().includes(filter.value.trim().toLowerCase())).sort((a,b) => path(a).localeCompare(path(b))))
const changed = computed(() => rows.value.filter(r => !r.special && r.count !== r.quantity).length)
const valid = computed(() => !loading.value && !loadError.value && !busy.value && !lookingUp.value && destination.value !== null && destinations.value.some(s => s.id === destination.value) && rows.value.length > 0 && (!setQuantity.value || rows.value.every(r => r.special || (r.canCorrect && Number.isSafeInteger(r.count) && r.count >= 0))))
function close() { if (!busy.value) emit('close') }
async function lookup(value: string) {
  if (busy.value || lookingUp.value || loading.value || !value.trim()) return
  lookingUp.value = true; error.value = ''; destination.value = null
  try {
    const result = await $api.code.search(value.trim())
    const id = 'type' in result && result.type === 'store' ? result.payload?.id : null
    if (!id || !destinations.value.some(s => s.id === id)) { error.value = t('placement.invalid_code'); return }
    destination.value = id; filter.value = ''; code.value = ''
  } catch (e) { error.value = formatApiError(e, t('placement.invalid_code')) }
  finally { lookingUp.value = false }
}
function codeKey(e: KeyboardEvent) {
  if (e.ctrlKey || e.metaKey || e.altKey || e.isComposing) return
  const key = keyToLatin(e)
  if (!key || !codeInput.value) return
  e.preventDefault()
  const input = codeInput.value, start = input.selectionStart ?? code.value.length, end = input.selectionEnd ?? start
  code.value = code.value.slice(0,start) + key + code.value.slice(end)
  nextTick(() => input.setSelectionRange(start + 1,start + 1))
}
function codeTab(e: KeyboardEvent) { if (code.value.trim()) { e.preventDefault(); void lookup(code.value) } }
function onHardware(e: Event) { e.preventDefault(); void lookup((e as CustomEvent<string>).detail) }
onMounted(async () => {
  dialog.value?.showModal()
  window.addEventListener('homestore-placement-scan', onHardware)
  try {
    const planned = new Map<number, number>()
    for (const row of props.items) planned.set(row.item_id, (planned.get(row.item_id) ?? 0) + row.count)
    if (!planned.size || planned.size > 1000) throw new Error(t('placement.limit'))
    stores.value = await $api.store.list()
    const entries = [...planned.entries()]
    for (let i=0; i<entries.length; i+=12) {
      const loaded = await Promise.all(entries.slice(i,i+12).map(async ([id,count]) => {
        const item = await $api.item.get(id), p=item.payload
        if (!item.can_move && !item.rights?.includes('move')) throw new Error(t('placement.no_move'))
        return { item_id:id, title:p.title, store_id:p.store_id, quantity:p.quantity, count, special:p.quantity == null || !!p.release_code_on_writeoff || !!p.partial_writeoff || !!p.partial?.length, canCorrect: !!item.can_correct || !!item.rights?.includes('correct'), owner:p.user_id }
      }))
      if (!alive) return
      rows.value.push(...loaded)
    }
  } catch (e) { loadError.value = formatApiError(e, t('placement.load_failed')) }
  finally { loading.value = false; if (alive) nextTick(() => codeInput.value?.focus()) }
})
onBeforeUnmount(() => { alive = false; window.removeEventListener('homestore-placement-scan', onHardware); dialog.value?.close() })
async function submit() {
  if (!valid.value || destination.value == null) return
  busy.value = true; error.value = ''
  try {
    await $api.item.placeBatch(destination.value, rows.value.map(r => ({
      item_id:r.item_id, expected_store_id:r.store_id, expected_quantity:r.quantity, ...(setQuantity.value && !r.special ? { quantity:r.count } : {}),
    })))
    $notify.add(t('placement.done', { count: rows.value.length }), { type: 'success', timer: 5 })
    emit('done', rows.value.map(r=>r.item_id))
  } catch (e) { error.value = formatApiError(e, t('placement.failed')) }
  finally { busy.value = false }
}
</script>
<style scoped>
.placement-dialog { width: min(660px, calc(100vw - 28px)); max-height: 90dvh; overflow:auto; color:var(--text); background:var(--bg-elevated); border:1px solid var(--border-strong); border-radius:10px; padding: 20px; }
.placement-dialog::backdrop { background:rgba(0,0,0,.65); }
form, label { display:grid; gap:8px; }
form { gap:14px; }
h3,p { margin:0; }
input,select,button { font:inherit; border:1px solid var(--border-strong); border-radius:5px; background:var(--bg-elevated); color:var(--text); padding:8px; min-width:0; }
select { width:100%; }
.code-field { display:flex; gap:8px; }
.code-field input { flex:1; }
.quantity-toggle { display:flex; align-items:center; }
.rows { display:grid; gap:8px; }
.placement-row { display:grid; grid-template-columns: minmax(0,1fr) 120px; align-items:center; gap:12px; border-bottom:1px solid var(--border-strong); padding:8px 0; }
.placement-row small { display:block; color:var(--text-muted); overflow-wrap:anywhere; }
footer { display:flex; justify-content:flex-end; gap:8px; flex-wrap:wrap; }
button { cursor:pointer; }
button:disabled { opacity:.5; cursor:not-allowed; }
.placement-confirm { background:#237a43; color:white; }
.warning { color:var(--text); border-left:3px solid #d59b28; padding-left:8px; }
.placement-error { color:var(--danger, #e24e4e); }
</style>
