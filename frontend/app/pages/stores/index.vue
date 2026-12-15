<template>
  <div class="stores-page">
    <div class="page-header">
      <h3 class="page-title">{{ t('stores.list') }}</h3>
      <div class="page-header-actions">
        <MassLabelListButton :item-ids="[]" :store-ids="selectedIds" @done="clearSelection" />
        <NuxtLink to="/stores/create" class="btn-add">{{ t('stores.add') }}</NuxtLink>
        <NuxtLink :to="{ path: '/stores/create', query: { series: '1' } }" class="btn-add">{{ t('stores.series_create') }}</NuxtLink>
      </div>
    </div>

    <IndexTable size-selectable
      :rows="pageList"
      :columns="columns"
      :loading="loading"
      :error="error"
      :empty-text="t('stores.no_stores')"
      :page="page"
      :last-page="lastPage"
      :open-to="(node) => `/stores/${node.store.id}`"
      :row-key="(node) => node.store.id"
      @page="goToPage"
    >
      <template #select-all>
        <input
          type="checkbox"
          :checked="allSelected"
          :indeterminate.prop="someSelected && !allSelected"
          @change="toggleAll"
        />
      </template>
      <template #cell-select="{ row: node }">
        <input
          type="checkbox"
          :checked="selected.has(node.store.id)" :disabled="loading || node.store.is_owner === false"
          @change="toggleOne(node.store.id)"
        />
      </template>
      <template #cell-id="{ row: node }">{{ node.store.id }}</template>
      <template #cell-photo="{ row: node }">
        <ItemPhoto :images="node.store.images" :alt="node.store.title" :size="48" lightbox />
      </template>
      <template #cell-title="{ row: node }">
        <span class="tree-prefix">{{ '—'.repeat(node.depth) }}</span>
        <span v-if="node.depth > 0" class="tree-space"> </span>
        {{ node.store.title }}
      </template>
      <template #cell-created_at="{ row: node }">{{ formatDate(node.store.created_at) }}</template>
      <template #cell-updated_at="{ row: node }">{{ formatDate(node.store.updated_at) }}</template>
      <template #cell-user="{ row: node }">
        <span
          v-if="node.store.user"
          class="owner-name"
          :class="isOwner(node.store.user) ? 'owner--me' : 'owner--other'"
          >{{ node.store.user.name }}</span
        >
        <span v-else>—</span>
      </template>
      <template #actions="{ row: node }">
        <LabelListToggler
          :store-id="node.store.id"
          :in-any-list="storesInLists.has(node.store.id)"
          @changed="onTogglerChanged"
        />
        <NuxtLink
          v-if="canEdit(node.store)"
          :to="`/stores/${node.store.id}`"
          class="action-link action-edit"
          :title="t('common.edit')"
          :aria-label="t('common.edit')"
        >
          <img src="/img/icon/edit.svg" class="action-icon" alt="" />
        </NuxtLink>
        <NuxtLink
          v-else
          :to="`/stores/${node.store.id}`"
          class="action-link action-view"
          :title="t('common.open')"
          :aria-label="t('common.open')"
        >
          <img src="/img/icon/view.svg" class="action-icon" alt="" />
        </NuxtLink>
        <a
          href="#"
          class="action-link action-del"
          :class="{ 'action-del--forbidden': !canDelete(node.store) }"
          :title="canDelete(node.store) ? t('common.delete') : t('list_common.delete_blocked')"
          :aria-label="canDelete(node.store) ? t('common.delete') : t('list_common.delete_blocked')"
          @click.prevent="deleteStore(node.store.id)"
        >
          <img src="/img/icon/delete.svg" class="action-icon" alt="" />
        </a>
      </template>
    </IndexTable>
  </div>
</template>

<script setup lang="ts">
import { ref, computed, onMounted, watch } from 'vue'
import type { StoreResponse } from '~/repository/modules/store'
import type { AccessRight } from '~/repository/modules/access'
import { useCurrentUser } from '~/composables/useCurrentUser'

const { $api, $notify } = useNuxtApp()
const { t } = useI18n()
const singleUserMode = useState<boolean>('single-user-mode', () => false)
const { isOwner } = useCurrentUser()
const route = useRoute()
const router = useRouter()

const loading = ref(true)
let loadGeneration = 0
let labelsGeneration = 0
const deleting = ref(new Set<number>())
const error = ref<string | null>(null)
const flatList = ref<{ store: StoreResponse; depth: number }[]>([])
const selected = ref<Set<number>>(new Set())
const storesInLists = ref<Set<number>>(new Set())
const page = ref(1)

// Хранилища приходят одним списком и тут же складываются в дерево, поэтому
// постраничный вывод считается на развёрнутом дереве, а не на ответе сервера.
// Иначе страница могла бы начаться с вложенного хранилища, родителя которого
// осталось на предыдущей странице, — отступ-«ёлочка» смотрел бы в пустоту.
// Отступ поэтому и показан: по нему видно, что запись вложена.
const { perPage } = usePageSize()
const lastPage = computed(() => Math.max(1, Math.ceil(flatList.value.length / perPage.value)))
const pageList = computed(() =>
  flatList.value.slice((page.value - 1) * perPage.value, page.value * perPage.value),
)

function goToPage(to: number) {
  const target = Math.min(Math.max(1, to), lastPage.value)
  router.push({ query: { ...route.query, page: target } })
}

// Номер страницы живёт в адресной строке, а не в памяти: перезагрузка и кнопка
// «назад» должны возвращать ту же страницу, а не первую.
//
// Считывать его надо и при загрузке списка, а не только по смене адреса:
// при прямом заходе на ?page=2 адрес с момента появления страницы не менялся,
// и подписка молчала — список открывался на первой странице, а в адресной
// строке стояло 2. Расхождение выглядело как сбой пагинации.
function syncPage() {
  page.value = Math.min(Math.max(1, Number(route.query.page) || 1), lastPage.value)
}

const selectable = computed(() => pageList.value.filter(n => n.store.is_owner !== false).map(n => n.store.id))
const selectedIds = computed(() => loading.value ? [] : [...selected.value].filter(id => selectable.value.includes(id)))
const someSelected = computed(() => selected.value.size > 0)
// «Выделить все» отмечает то, что видно на странице, а не всё дерево разом.
const allSelected = computed(
  () => selectable.value.length > 0 && selectable.value.every(id => selected.value.has(id)),
)
const showOwnerColumn = computed(() => !singleUserMode.value && flatList.value.some((n) => n.store.user && n.store.user.id))

const columns = computed(() => [
  { key: 'id', label: 'ID' },
  { key: 'photo', label: t('list_common.photo'), class: 'img-col' },
  { key: 'title', label: t('stores.title') },
  { key: 'created_at', label: t('common.created') },
  { key: 'updated_at', label: t('common.updated') },
  ...(showOwnerColumn.value ? [{ key: 'user', label: t('common.owner') }] : []),
])

const rightsOf = (store: StoreResponse): AccessRight[] => store.rights ?? []
const canEdit = (store: StoreResponse): boolean => (rightsOf(store).includes('modify') || rightsOf(store).includes('move'))
const canDelete = (store: StoreResponse): boolean => rightsOf(store).includes('delete')

function toggleAll() {
  if (loading.value) return
  if (allSelected.value) {
    selected.value = new Set()
  } else {
    selected.value = new Set(selectable.value)
  }
}

function toggleOne(id: number) {
  if (loading.value || !selectable.value.includes(id)) return
  const next = new Set(selected.value)
  if (next.has(id)) {
    next.delete(id)
  } else {
    next.add(id)
  }
  selected.value = next
}

function clearSelection() {
  selected.value = new Set()
  loadLabelListInfo()
}

function onTogglerChanged(e: { itemId?: number; storeId?: number; added: boolean }) {
  if (e.storeId) {
    const next = new Set(storesInLists.value)
    if (e.added) next.add(e.storeId)
    else next.delete(e.storeId)
    storesInLists.value = next
  }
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

function flattenTree(
  nodes: TreeNode[],
  depth: number = 0,
): { store: StoreResponse; depth: number }[] {
  const result: { store: StoreResponse; depth: number }[] = []
  for (const node of nodes) {
    result.push({ store: node.store, depth })
    result.push(...flattenTree(node.children, depth + 1))
  }
  return result
}

async function load() {
  const generation = ++loadGeneration
  loading.value = true
  error.value = null
  selected.value = new Set()
  try {
    const stores = await $api.store.list()
    if (generation !== loadGeneration) return
    const tree = buildTree(stores)
    flatList.value = flattenTree(tree)
    selected.value = new Set()
    // Читаем страницу из адреса после того, как известно общее число записей:
    // хранилище могли удалить, и страниц могло остаться больше, чем есть.
    syncPage()
    void loadLabelListInfo()
  } catch (err: any) {
    if (generation === loadGeneration) { flatList.value = []; error.value = formatApiError(err, t('form.load_failed')) }
  } finally {
    if (generation === loadGeneration) loading.value = false
  }
}

async function loadLabelListInfo() {
  const generation = ++labelsGeneration
  try {
    const lists = await $api.labelList.all()
    const ids = new Set<number>()
    for (const list of lists) {
      for (const store of list.stores ?? []) {
        ids.add(store.id)
      }
    }
    if (generation === labelsGeneration) storesInLists.value = ids
  } catch {
    // silently ignore
  }
}

async function deleteStore(id: number) {
  const store = flatList.value.find((n) => n.store.id === id)?.store
  if (loading.value || !store || !canDelete(store) || deleting.value.has(id)) return
  if (!confirm(t('stores.delete_confirm'))) return
  deleting.value.add(id)
  try {
    await $api.store.delete(id)
    $notify.add(t('stores.delete_done'), { type: 'success' })
    await load()
  } catch (err: any) {
    $notify.add(formatApiError(err, t('list_common.delete_failed')), { type: 'error', timer: 10 })
  } finally { deleting.value.delete(id) }
}

onMounted(load)

watch(() => [route.query.page, route.query.per_page], () => { selected.value = new Set(); syncPage() }, {flush:'sync'})
</script>

<style scoped>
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

.page-header-actions {
  display: flex;
  align-items: center;
  gap: 8px;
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
  color: var(--accent-contrast);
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

.tree-prefix {
  color: var(--text-dim);
}

.tree-space {
  display: inline;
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

.action-view {
  color: var(--link);
}

.action-del--forbidden {
  color: var(--text-faint);
  cursor: not-allowed;
}

.action-del--forbidden:hover {
  color: var(--text-faint);
}

.action-del--forbidden .action-icon {
  filter: grayscale(1);
  opacity: 0.55;
}

@media (max-width: 768px) {
  .page-header {
    flex-wrap: wrap;
    gap: 8px;
  }
}
</style>
