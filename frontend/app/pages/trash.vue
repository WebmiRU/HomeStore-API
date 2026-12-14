<template>
  <div class="trash-page">
    <div class="page-header">
      <h3 class="page-title">{{ t('trash.title') }}</h3>
      <p class="page-hint">{{ t('trash.hint') }}</p>
    </div>

    <!-- Перенос, а не прокрутка: вкладок тринадцать, и в прокрутке половина
         последней уезжает за край, а полосы прокрутки не видно. -->
    <TabBar :tabs="tabs" wrap class="trash-tabs" />

    <div class="trash-toolbar">
      <label class="trash-all">
        <input
          type="checkbox"
          :checked="allSelected"
          :indeterminate.prop="someSelected && !allSelected"
          :disabled="loading || busy"
          @change="toggleAll"
        />
        {{ t('trash.select_all') }}
      </label>

      <span class="trash-count">{{ t('trash.selected') }}: {{ selected.size }}</span>

      <div class="trash-actions">
        <NuxtLink v-if="activeSection === 'user'" to="/users">{{ t('team.recovery') }}</NuxtLink>
        <button
          type="button"
          v-if="activeSection !== 'user'"
          class="btn-restore"
          :disabled="!selected.size || busy || loading"
          @click="restoreSelected"
        >
          {{ t('trash.restore') }}
        </button>
        <button
          v-if="canPurge && !activeSection.startsWith('shared-')"
          type="button"
          class="btn-purge"
          :disabled="!selected.size || busy || loading"
          @click="purgeSelected"
        >
          {{ t('trash.purge') }}
        </button>
      </div>
    </div>

    <div v-if="loading" class="loading">{{ t('form.loading') }}</div>
    <div v-else-if="error" class="error">{{ error }}</div>

    <template v-else>
      <table v-if="entries.length" class="trash-table">
        <thead>
          <tr>
            <th class="cb-col"></th>
            <th>{{ t('common.title') }}</th>
            <th>{{ t('list_common.deleted') }}</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="e in entries" :key="e.id">
            <td class="cb-col">
              <input type="checkbox"  :disabled="loading || busy" :checked="selected.has(e.id)" @change="toggleOne(e.id)" />
            </td>
            <td :data-label="t('common.title')">{{ e.title }} <small v-if="e.owner_name">({{e.owner_name}})</small></td>
            <td :data-label="t('list_common.deleted')">{{ e.deleted_date ?? '—' }}</td>
          </tr>
        </tbody>
      </table>

      <div v-else class="empty">{{ t('trash.empty') }}</div>

      <div v-if="meta.last_page > 1" class="pagination">
        <button
          :disabled="!meta.current_page || meta.current_page <= 1"
          class="page-btn"
          @click="goToPage((meta.current_page || 1) - 1)"
        >
          ← {{ t('common.back') }}
        </button>
        <span class="page-info">{{
          t('trash.page_info', {
            current: meta.current_page,
            last: meta.last_page,
            total: meta.total,
          })
        }}</span>
        <button
          :disabled="!meta.current_page || meta.current_page >= meta.last_page"
          class="page-btn"
          @click="goToPage((meta.current_page || 1) + 1)"
        >
          {{ t('common.forward') }} →
        </button>
      </div>
    </template>
  </div>
</template>

<script setup lang="ts">
import { ref, computed, onMounted, watch } from 'vue'
import { formatApiError } from '~/composables/formatApiError'
import type { TrashEntry } from '~/repository/modules/trash'

const { $api, $notify } = useNuxtApp()
const { t } = useI18n()
const route = useRoute()
const router = useRouter()

/**
 * Разделы корзины. Ключ — часть адреса, он же приходит на сервер в
 * /trash/{section}, поэтому переименование здесь ломает ссылки вида
 * «восстановить по прямой адрес».
 */
const sections = [
  { key: 'warehouse', label: t('access_sections.warehouses') },
  { key: 'store', label: t('access_sections.stores') },
  { key: 'item', label: t('access_sections.items') },
  { key: 'inventory', label: t('nav.inventory') },
  { key: 'shared-store', label: t('trash.shared_store') },
  { key: 'shared-item', label: t('trash.shared_item') },
  { key: 'category', label: t('nav.categories') },
  { key: 'vendor', label: t('nav.vendors') },
  { key: 'unit', label: t('properties.unit_short') },
  { key: 'property', label: t('nav.property_list') },
  { key: 'property-group', label: t('nav.property_groups') },
  { key: 'dictionary', label: t('nav.dictionaries') },
  { key: 'dictionary-value', label: t('properties.dictionary_values') },
  { key: 'label-preset', label: t('access_sections.label_presets') },
  { key: 'label-list', label: t('access_sections.label_lists') },
  { key: 'user', label: t('access_sections.users') },
]

const counts = ref<Record<string, number>>({})

/**
 * Подписи вкладок со счётчиками: «Предметы (3)», но и «Склады (0)».
 *
 * Ноль тоже показываем: по нему видно, что раздел проверен и там пусто, а
 * не «здесь ничего не лежит, может, сломано». Числа появляются после
 * загрузки счётчиков — до этого подписи без них, чтобы не мигали сплошными
 * нулями и тут же менялись на настоящие значения.
 */
const tabs = computed(() =>
  sections.filter(s=>!s.key.startsWith('shared-') || Number(counts.value[s.key])>0 || route.query.tab===s.key).map((section) => {
    const count = counts.value[section.key]

    return {
      key: section.key,
      label: count === undefined ? section.label : `${section.label} (${count})`,
    }
  }),
)

const activeSection = computed(() => {
  const q = route.query.tab
  return typeof q === 'string' && sections.some((s) => s.key === q) ? q : 'warehouse'
})

const entries = ref<TrashEntry[]>([])
const selected = ref<Set<number>>(new Set())
const loading = ref(true)
const error = ref<string | null>(null)
const busy = ref(false)
const canPurge = ref(false)
let loadGeneration = 0
const loadedSection = ref<string | null>(null)
const meta = ref<{ current_page: number; last_page: number; total: number }>({
  current_page: 0,
  last_page: 0,
  total: 0,
})

const allSelected = computed(
  () => entries.value.length > 0 && entries.value.every((e) => selected.value.has(e.id)),
)
const someSelected = computed(() => entries.value.some((e) => selected.value.has(e.id)))

async function load(page?: number) {
  const generation = ++loadGeneration
  const section = activeSection.value
  loading.value = true
  error.value = null
  entries.value = []
  selected.value = new Set()
  canPurge.value = false
  loadedSection.value = null
  try {
    // Счётчики обновляем на каждой загрузке: они меняются после
    // восстановления, удаления и перехода на другую вкладку.
    const [nextCounts, result] = await Promise.all([
      $api.trash.counts(), $api.trash.list(section, page),
    ])
    if (generation !== loadGeneration || section !== activeSection.value) return
    counts.value = nextCounts
    entries.value = result.data
    loadedSection.value = section
    meta.value = {
      current_page: result.meta.current_page,
      last_page: result.meta.last_page,
      total: result.meta.total,
    }
    canPurge.value = result.can_purge !== false
    // Выделение с прошлой вкладки или страницы не имеет смысла: номера
    // записей там другие, и «удалить совсем» ушло бы не туда.
    selected.value = new Set()
  } catch (err: any) {
    if (generation !== loadGeneration) return
    entries.value=[];selected.value=new Set();canPurge.value=false
    error.value = formatApiError(err, t('trash.load_failed'))
  } finally {
    if (generation === loadGeneration) loading.value = false
  }
}

function goToPage(page: number) {
  router.push({ query: { ...route.query, page } })
}

function toggleOne(id: number) {
  if (loading.value || busy.value || loadedSection.value !== activeSection.value || !entries.value.some(e => e.id === id)) return
  const next = new Set(selected.value)

  if (next.has(id)) {
    next.delete(id)
  } else {
    next.add(id)
  }

  selected.value = next
}

function toggleAll() {
  if (loading.value || busy.value || loadedSection.value !== activeSection.value) return
  selected.value = allSelected.value ? new Set() : new Set(entries.value.map((e) => e.id))
}

async function restoreSelected() {
  const section = activeSection.value
  if (loading.value || busy.value || loadedSection.value !== section) return
  const ids = [...selected.value].filter(id => entries.value.some(e => e.id === id))
  if (ids.length === 0) return

  busy.value = true
  try {
    const result = await $api.trash.restore(section, ids)
    const refused = Object.keys(result.failed ?? {})

    if (result.restored > 0) {
      $notify.add(
        refused.length > 0
          ? t('trash.restored_partly', { restored: result.restored, refused: refused.length })
          : t('trash.restored', { count: result.restored }),
        { type: 'success' },
      )
    }

    if (refused.length > 0) {
      // Причины показываем списком: иначе непонятно, что делать дальше —
      // молчаливый отказ читается как «ничего не произошло».
      $notify.add(
        t('trash.not_restored', {
          items: refused.map((title) => `${title} — ${result.failed[title]}`).join('; '),
        }),
        { type: 'error', timer: 15 },
      )
    }

    await load(Number(route.query.page) || 1)
  } catch (err: any) {
    $notify.add(formatApiError(err, t('trash.restore_failed')), { type: 'error', timer: 10 })
  } finally {
    busy.value = false
  }
}

async function purgeSelected() {
  const section = activeSection.value
  if (loading.value || busy.value || loadedSection.value !== section) return
  const ids = [...selected.value].filter(id => entries.value.some(e => e.id === id))
  if (ids.length === 0) return

  // Явное подтверждение с числом: восстановить потом будет нечего, а из
  // каскадов выживают не все — удаление хранилища уносит вложенные.
  if (!canPurge.value || section === 'user' || section.startsWith('shared-')) return
  if (!confirm(t('trash.purge_confirm', { count: ids.length }))) return

  busy.value = true
  try {
    const result = await $api.trash.purge(section, ids)

    $notify.add(t('trash.purged', { count: result.purged }), { type: 'success' })
    await load(Number(route.query.page) || 1)
  } catch (err: any) {
    $notify.add(formatApiError(err, t('list_common.delete_failed')), { type: 'error', timer: 10 })
  } finally {
    busy.value = false
  }
}

onMounted(() => load(Number(route.query.page) || 1))

watch(
  () => [route.query.tab, route.query.page],
  () => load(Number(route.query.page) || 1),
  { flush: 'sync' },
)
</script>

<style scoped>
.page-header {
  margin-bottom: 12px;
}

.page-title {
  margin: 0 0 4px;
  font-size: 18px;
  color: var(--text-secondary);
}

.page-hint {
  margin: 0;
  font-size: 13px;
  color: var(--text-muted);
}

.trash-tabs {
  margin: 14px 0 16px;
}

.trash-toolbar {
  display: flex;
  align-items: center;
  gap: 16px;
  flex-wrap: wrap;
  margin-bottom: 12px;
}

.trash-all {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 13px;
  color: var(--text-muted);
  cursor: pointer;
}

.trash-count {
  font-size: 13px;
  color: var(--text-muted);
}

.trash-actions {
  display: flex;
  gap: 10px;
  margin-left: auto;
}

.btn-restore,
.btn-purge {
  padding: 7px 16px;
  font-size: 13px;
  font-family: inherit;
  border-radius: 4px;
  cursor: pointer;
}

.btn-restore {
  color: var(--success-hover);
  background: var(--success-bg);
  border: 1px solid var(--accent);
}

.btn-restore:hover:not(:disabled) {
  background: color-mix(in srgb, var(--success) 24%, var(--bg-elevated));
}

.btn-purge {
  color: var(--danger-ink);
  background: var(--danger-bg);
  border: 1px solid var(--danger);
}

.btn-purge:hover:not(:disabled) {
  background: color-mix(in srgb, var(--danger) 24%, var(--bg-elevated));
}

.btn-restore:disabled,
.btn-purge:disabled {
  opacity: 0.5;
  cursor: default;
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

.trash-table {
  width: 100%;
  border-collapse: collapse;
}

.trash-table th,
.trash-table td {
  padding: 8px 12px;
  text-align: left;
  border-bottom: 1px solid var(--border);
  font-size: 14px;
}

.trash-table th {
  color: var(--text-muted);
  font-weight: 600;
  font-size: 12px;
  text-transform: uppercase;
}

.trash-table td {
  color: var(--text-secondary);
}

.cb-col {
  width: 1px;
  white-space: nowrap;
}

.pagination {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 16px;
  margin-top: 20px;
}

.page-btn {
  padding: 6px 14px;
  font-size: 13px;
  background: var(--bg-hover);
  color: var(--text-secondary);
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  cursor: pointer;
}

.page-btn:hover:not(:disabled) {
  background: color-mix(in srgb, var(--bg-hover) 70%, var(--text));
}

.page-btn:disabled {
  opacity: 0.4;
  cursor: default;
}

.page-info {
  font-size: 13px;
  color: var(--text-muted);
}

@media (max-width: 768px) {
  .trash-actions {
    margin-left: 0;
    flex-wrap: wrap;
  }

  .trash-table,
  .trash-table tbody,
  .trash-table tr,
  .trash-table td {
    display: block;
  }

  .trash-table thead {
    display: none;
  }

  .trash-table tr {
    position: relative;
    margin-bottom: 12px;
    padding: 34px 14px 12px;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 10px;
  }

  .trash-table td {
    width: 100%;
    box-sizing: border-box;
    padding: 4px 0;
    border-bottom: 0;
  }

  .trash-table td.cb-col {
    position: absolute;
    top: 10px;
    left: 12px;
    width: auto;
  }

  .trash-table td::before {
    content: attr(data-label);
    display: block;
    margin-bottom: 2px;
    color: var(--text-faint);
    font-size: 11px;
    letter-spacing: 0.6px;
    text-transform: uppercase;
  }
}
</style>
