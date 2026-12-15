<template>
  <div class="units-page">
    <div class="page-header">
      <h3 class="page-title">{{ t('properties.units_list') }}</h3>
      <NuxtLink to="/units/create" class="btn-add">{{ t('common.add') }}</NuxtLink>
    </div>

    <!--
      Таблица, пагинация и раскладка на узкий экран — из IndexTable: то же
      самое написано было здесь вручную, хотя пагинация уже была отдельным
      компонентом TablePagination. Копии разъезжались: правили одну — забывали
      про другую.
    -->
    <IndexTable size-selectable
      :rows="units"
      :columns="columns"
      :loading="loading"
      :error="error"
      :empty-text="t('properties.no_units')"
      :page="meta.current_page || 1"
      :last-page="meta.last_page"
      :open-to="(u) => `/units/${u.id}`"
      @page="goToPage"
    >
      <template #cell-created_at="{ row: u }">
        {{ formatDate(u.created_at) }}
      </template>
      <template #actions="{ row: u }">
        <NuxtLink
          :to="`/units/${u.id}`"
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
          @click.prevent="deleteUnit(u)"
        >
          <img src="/img/icon/delete.svg" class="action-icon" alt="" />
        </a>
      </template>
    </IndexTable>
  </div>
</template>

<script setup lang="ts">
import { ref, computed, onMounted, watch } from 'vue'
import { formatDate } from '~/utils/auditLabels'
import { formatApiError } from '~/composables/formatApiError'
import type { UnitResponse } from '~/repository/modules/unit'

const { $api, $notify } = useNuxtApp()
const { t } = useI18n()
const route = useRoute()
const router = useRouter()
const { perPage } = usePageSize()

const units = ref<UnitResponse[]>([])
const columns = computed(() => [
  { key: 'id', label: 'ID' },
  { key: 'title_short', label: t('properties.abbreviation') },
  { key: 'title_full', label: t('common.title') },
  { key: 'created_at', label: t('common.created') },
])

const loading = ref(true)
const error = ref<string | null>(null)
const meta = ref<{ current_page: number; last_page: number }>({ current_page: 0, last_page: 0 })

async function load(page?: number) {
  loading.value = true
  error.value = null
  try {
    const result = await $api.unit.list(page, perPage.value)
    units.value = result.data
    meta.value = { current_page: result.meta.current_page, last_page: result.meta.last_page }
  } catch (err: any) {
    error.value = formatApiError(err, t('properties.units_load_failed'))
  } finally {
    loading.value = false
  }
}

function goToPage(page: number) {
  router.push({ query: { ...route.query, page } })
}

async function deleteUnit(u: UnitResponse) {
  // Единицу измерения могут держать свойства, поэтому предупреждаем: у
  // них пропадёт обозначение, а проверить это заранее нельзя — счётчика
  // использования сервер не отдаёт.
  if (
    !confirm(t('properties.unit_delete_confirm', { title: `${u.title_short} — ${u.title_full}` }))
  )
    return

  try {
    await $api.unit.delete(u.id)
    $notify.add(t('properties.unit_delete_done'), { type: 'success' })
    await load(meta.value.current_page)
  } catch (err: any) {
    $notify.add(formatApiError(err, t('list_common.delete_failed')), { type: 'error', timer: 10 })
  }
}

onMounted(() => load(Number(route.query.page) || 1))

watch(
  () => [route.query.page, route.query.per_page],
  () => load(Number(route.query.page) || 1),
)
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

.actions {
  white-space: nowrap;
}

.action-link {
  color: var(--link);
  text-decoration: none;
  margin-right: 8px;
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
