<template>
  <div class="edit-page">
    <h3 class="page-title">{{ t('stores.edit_title', { id }) }}</h3>

    <div v-if="loading" class="loading">{{ t('form.loading') }}</div>
    <div v-else-if="loadError" class="error">{{ loadError }}</div>

    <template v-else>
      <InventoryStartButton v-if="storeEntity?.is_owner === true" class="inventory-page-action" kind="store" :root="id" />
      <TabBar :tabs="tabs" class="edit-tabs" />

      <form @submit.prevent="save" class="edit-form" :inert="saving">
        <section v-if="activeTab === 'main'" class="tab-section">
          <label class="field">
            <span class="field-label">{{ t('form.title') }}</span>
            <input
              v-model="form.title"
              type="text"
              class="field-input"
              maxlength="500"
              required
              :readonly="!canEdit"
            />
          </label>

          <label class="field">
            <span class="field-label">{{ t('form.title_print') }}</span>
            <input
              v-model="form.title_print"
              type="text"
              class="field-input"
              maxlength="500"
              :readonly="!canEdit"
            />
          </label>

          <label class="field">
            <span class="field-label">{{ t('form.warehouse') }}</span>
            <select v-model.number="form.warehouse_id" class="field-select" :disabled="!canMove">
              <option :value="null">{{ t('placeholders.none') }}</option>
              <option v-if="deletedWarehouse" :value="deletedWarehouse.id" disabled>
                {{ deletedWarehouse.label }}
              </option>
              <option v-for="opt in warehouseOptions" :key="opt.id" :value="opt.id">
                {{ opt.title }}
              </option>
            </select>
          </label>

          <label class="field">
            <span class="field-label">{{ t('form.parent') }}</span>
            <select v-model.number="form.parent_id" class="field-select" :disabled="!canMove">
              <option :value="null">{{ t('placeholders.none') }}</option>
              <option v-for="opt in parentOptions" :key="opt.id" :value="opt.id"
                >{{ '\u2014'.repeat(opt.depth) }}{{ opt.depth > 0 ? ' ' : ''
                }}{{ opt.title }}</option
              >
            </select>
          </label>

          <label class="field">
            <span class="field-label">{{ t('form.code') }}</span>
            <input
              v-model="form.code"
              type="text"
              class="field-input"
              maxlength="256"
              :readonly="!canEdit"
              @keydown="onKeydown"
            />
            <small v-if="canEdit && !storeEntity?.code && !form.code.trim()">{{ t('stores.auto_code_hint') }}</small>
          </label>
        </section>

        <section v-if="activeTab === 'contents'" class="tab-section">
          <ContentsTree kind="store" :entity-id="Number(id)" />
        </section>

        <section v-if="activeTab === 'images'" class="tab-section">
          <ImagesTable
            v-model="images"
            entity="store"
            :entity-id="Number(id)"
            :readonly="!canEdit"
          />
        </section>

        <section v-if="activeTab === 'labels'" class="tab-section">
          <LabelMembership kind="store" :target="Number(id)" :readonly="storeEntity?.is_owner === false" :disabled="saving" />
        </section>

        <section v-if="activeTab === 'stats'" class="tab-section">
          <EntityAuditStats entity-type="store" :entity-id="Number(id)" />
        </section>

        <div class="form-actions">
          <button v-if="activeTab !== 'labels'" type="submit" class="btn-save" :disabled="saving || (!canEdit && !canMove)">{{
            t('form.save')
          }}</button>
          <NuxtLink
            v-if="canEdit"
            :to="{
              path: '/stores/create',
              query: {
                copy_from: Number(id),
                copy_title: form.title,
                copy_title_print: form.title_print,
                copy_parent_id: form.parent_id,
                copy_warehouse_id: form.warehouse_id,
              },
            }"
            class="btn-copy"
            >{{ t('form.clone') }}</NuxtLink
          >
          <NuxtLink to="/stores" class="btn-cancel">{{ t('form.cancel') }}</NuxtLink>
        </div>
      </form>
    </template>
  </div>
</template>

<script setup lang="ts">
import { ref, reactive, computed, onMounted } from 'vue'
import type { ImageResponse } from '~/repository/modules/image'
import type { StoreResponse } from '~/repository/modules/store'
import type { WarehouseResponse } from '~/repository/modules/warehouse'
import { useScanIntoField } from '~/composables/useScanIntoField'

const { $api, $notify } = useNuxtApp()
const { t } = useI18n()
const route = useRoute()

const { onKeydown } = useScanIntoField()

const id = route.params.id as string

const loading = ref(true)
const loadError = ref<string | null>(null)
const saving = ref(false)
const images = ref<ImageResponse[]>([])
const storeEntity = ref<StoreResponse | null>(null)

const canEdit = computed(() => storeEntity.value?.rights?.includes('modify') ?? false)
const canMove = computed(() => storeEntity.value?.rights?.includes('move') ?? false)

/**
 * Позиция «текущее значение удалено» в селекте склада.
 *
 * Склад удаляется мягко, а warehouse_id у хранилища остаётся — значит, без
 * этой позиции форма врала бы, что склад не назначен.
 */
const deletedWarehouse = computed(() =>
  deletedOption(warehouseOptions.value, form.warehouse_id, storeEntity.value?.warehouse),
)

const tabs = computed(() => [
  { key: 'main', label: t('stores.main_tab') },
  { key: 'contents', label: t('stores.contents_tab') },
  { key: 'images', label: t('stores.images_tab') },
  { key: 'labels', label: t('label_lists.membership_tab') },
  { key: 'stats', label: t('stores.stats_tab') },
])

const activeTab = computed(() => {
  const q = route.query.tab
  if (typeof q === 'string' && tabs.value.some((t) => t.key === q)) {
    return q
  }
  return 'main'
})

const form = reactive({
  title: '',
  title_print: '',
  warehouse_id: null as number | null,
  parent_id: null as number | null,
  code: '',
})

const warehouseOptions = ref<WarehouseResponse[]>([])

interface ParentOption {
  id: number
  title: string
  depth: number
}

const parentOptions = ref<ParentOption[]>([])

interface TreeNode {
  store: StoreResponse
  children: TreeNode[]
}

function buildTree(stores: StoreResponse[]): TreeNode[] {
  const map = new Map<number, TreeNode>()
  const roots: TreeNode[] = []

  for (const store of stores) {
    map.set(store.id, { store, children: [] })
  }

  for (const store of stores) {
    const node = map.get(store.id)!
    if (store.parent_id && map.has(store.parent_id)) {
      map.get(store.parent_id)!.children.push(node)
    } else {
      roots.push(node)
    }
  }

  return roots
}

function flattenTree(nodes: TreeNode[], depth: number = 0): ParentOption[] {
  const result: ParentOption[] = []
  for (const node of nodes) {
    result.push({ id: node.store.id, title: node.store.title, depth })
    result.push(...flattenTree(node.children, depth + 1))
  }
  return result
}

async function load() {
  loading.value = true
  loadError.value = null
  try {
    const [store, stores, warehouses] = await Promise.all([
      $api.store.get(Number(id)),
      $api.store.list(),
      $api.warehouse.all(),
    ])

    storeEntity.value = store
    form.title = store.title
    form.title_print = store.title_print ?? ''
    form.warehouse_id = store.warehouse_id ?? null
    form.parent_id = store.parent_id
    form.code = store.code ?? ''
    images.value = store.images ?? []
    warehouseOptions.value = store.is_owner !== false ? warehouses : warehouses.filter(w => w.user_id === store.user_id && (w.rights.includes('move') || w.id === store.warehouse_id))

    // Строим дерево для селекта, исключая текущее хранилище
    const excluded = new Set<number>([store.id])
    let previous = -1
    while (previous !== excluded.size) {
      previous = excluded.size
      for (const s of stores) if (s.parent_id != null && excluded.has(s.parent_id)) excluded.add(s.id)
    }
    const filtered = stores.filter(s => !excluded.has(s.id) && (store.is_owner !== false || (s.user_id === store.user_id && (s.can_move || s.id === store.parent_id))))
    const tree = buildTree(filtered)
    parentOptions.value = flattenTree(tree)
  } catch (err: any) {
    loadError.value = err?.data?.error || err?.message || String(err)
  } finally {
    loading.value = false
  }
}

function generatedCode(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(16))
  bytes[6] = (bytes[6]! & 15) | 64
  bytes[8] = (bytes[8]! & 63) | 128
  const hex = Array.from(bytes, b => b.toString(16).padStart(2, '0')).join('')
  return [hex.slice(0,8), hex.slice(8,12), hex.slice(12,16), hex.slice(16,20), hex.slice(20)].join('-')
}
async function save() {
  if (saving.value || (!canEdit.value && !canMove.value)) return
  const original=storeEntity.value
  if(!original)return
  const moved=form.warehouse_id!==(original.warehouse_id??null)||form.parent_id!==original.parent_id
  if(moved&&!canMove.value){
    $notify.add(t('access_rights.operation_denied'),{type:'warning',timer:10})
    return
  }
  if(!canEdit.value&&!moved)return
  saving.value = true
  try {
    // Repair older code-less locations on an ordinary save. A deliberately
    // cleared existing code remains an explicit removal.
    const code = form.code.trim() || (!original.code && canEdit.value ? generatedCode() : null)
    const data={
      ...(canEdit.value ? {
        ...(form.title !== original.title ? {title:form.title} : {}),
        ...((form.title_print||null) !== (original.title_print??null) ? {title_print:form.title_print||null} : {}),
        ...(code !== (original.code??null) ? {code} : {}),
      } : {}),
      ...(moved ? {warehouse_id:form.warehouse_id,parent_id:form.parent_id} : {}),
    }
    const saved=await $api.store.update(Number(id),data)
    storeEntity.value=saved
    form.code=saved.code??''
    $notify.add(t('form.saved', { title: t('stores.one') }), { type: 'success' })
  } catch (err: any) {
    $notify.add(formatApiError(err, t('form.save_failed')), { type: 'error', timer: 10 })
  } finally {
    saving.value = false
    void refreshAccess()
  }
}

const refreshAccess = useAccessRefresh(storeEntity, loading, saving,
  () => $api.store.get(Number(id)),
  () => { images.value = []; warehouseOptions.value = []; parentOptions.value = []; loadError.value = t('access_rights.access_lost') },
  (next) => {
    $notify.add(t('access_rights.access_changed'), {type:'warning', timer:10})
  })
onMounted(load)
</script>

<style scoped>
.edit-page {
  display: flex;
  flex-direction: column;
}

.page-title {
  margin: 24px 0 8px;
  font-size: 20px;
  color: var(--text-secondary);
}

.inventory-page-action {
  align-self: flex-start;
  margin: 4px 0 0;
}

.edit-tabs {
  margin: 14px 0 20px;
}

.tab-section {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.loading,
.error {
  color: var(--text-muted);
  padding: 12px 0;
}

.error {
  color: var(--danger);
}

.edit-form {
  max-width: none;
  width: 100%;
}

.field {
  display: block;
  margin-bottom: 14px;
}

.tab-section .field {
  margin-bottom: 0;
}

.field-label {
  display: block;
  font-size: 13px;
  color: var(--text-muted);
  margin-bottom: 4px;
}

.field-input,
.field-select {
  width: 100%;
  padding: 8px 10px;
  font-size: 15px;
  font-family: inherit;
  background: var(--bg-elevated);
  color: var(--text);
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  outline: none;
  box-sizing: border-box;
}

.field-input:focus,
.field-select:focus {
  border-color: var(--border-strong);
}

.form-actions {
  display: flex;
  gap: 10px;
  margin-top: 24px;
}

.btn-save {
  padding: 8px 24px;
  font-size: 14px;
  font-family: inherit;
  background: var(--accent-bg);
  color: var(--accent-ink);
  border: 1px solid var(--accent);
  border-radius: 4px;
  cursor: pointer;
}

.btn-save:hover:not(:disabled) {
  background: var(--accent);
}

.btn-save:disabled {
  opacity: 0.5;
  cursor: default;
}

.btn-cancel,
.btn-copy {
  padding: 8px 16px;
  font-size: 14px;
  color: var(--text-muted);
  text-decoration: none;
  border: 1px dashed var(--border-strong);
  border-radius: 4px;
  display: inline-flex;
  align-items: center;
}

.btn-cancel:hover,
.btn-copy:hover {
  color: var(--text);
  background: var(--bg-hover);
  border-style: solid;
}

@media (max-width: 768px) {
  .form-actions {
    flex-wrap: wrap;
  }
}
</style>
