<template>
  <div class="vendors-page">
    <div class="page-header">
      <h3 class="page-title">{{ t('vendors.list') }}</h3>
      <NuxtLink to="/vendors/create" class="btn-add">{{ t('vendors.add') }}</NuxtLink>
    </div>

    <IndexTable size-selectable
      :rows="vendors"
      :columns="columns"
      :loading="loading"
      :error="error"
      :empty-text="t('vendors.no_vendors')"
      :page="meta.current_page || 1"
      :last-page="meta.last_page"
      :open-to="(m) => `/vendors/${m.id}`"
      @page="goToPage"
    >
      <template #cell-logo="{ row: m }">
        <VendorLogo
          :size="48"
          :logo-sha="m.logo_sha"
          :logo-url="m.logo_url"
          :logo-width="m.logo_width"
          :logo-height="m.logo_height"
          :logo-thumbs="m.logo_thumbs"
          :title="m.title"
          lightbox
        />
      </template>
      <template #cell-description="{ row: m }">
        <!-- Описание в списке обрезаем: в таблице ему место в одну строку,
             а целиком оно живёт в карточке. -->
        {{ m.description || '—' }}
      </template>
      <template #cell-created_at="{ row: m }">
        {{ formatDate(m.created_at) }}
      </template>
      <template #actions="{ row: m }">
        <!--
          Воронка, как у категорий: пункт ведёт в список предметов этого
          производителя. Глаз в приложении уже значит «только чтение», и второй
          значок на то же место сбивал бы с толку.
        -->
        <NuxtLink
          :to="`/items?vendor_id=${m.id}`"
          class="action-link action-view"
          :title="t('vendors.items_of_vendor')"
          :aria-label="t('vendors.items_of_vendor')"
        >
          <img src="/img/icon/funnel.svg" class="action-icon" alt="" />
        </NuxtLink>
        <NuxtLink
          :to="`/vendors/${m.id}`"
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
          @click.prevent="deleteVendor(m)"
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
import type { VendorResponse } from '~/repository/modules/vendor'

const { $api, $notify } = useNuxtApp()
const { t } = useI18n()
const route = useRoute()
const router = useRouter()
const { perPage } = usePageSize()

const vendors = ref<VendorResponse[]>([])
const columns = computed(() => [
  { key: 'logo', label: t('list_common.logo'), class: 'img-col cell-logo' },
  { key: 'title', label: t('vendors.title') },
  { key: 'description', label: t('list_common.description'), class: 'cell-description' },
  { key: 'created_at', label: t('common.created') },
])
const loading = ref(true)
const error = ref<string | null>(null)
const meta = ref<{ current_page: number; last_page: number }>({ current_page: 0, last_page: 0 })

async function load(page?: number) {
  loading.value = true
  error.value = null
  try {
    const result = await $api.vendor.list(page, perPage.value)
    vendors.value = result.data
    meta.value = { current_page: result.meta.current_page, last_page: result.meta.last_page }
  } catch (err: any) {
    error.value = formatApiError(err, t('vendors.load_failed'))
  } finally {
    loading.value = false
  }
}

function goToPage(page: number) {
  router.push({ query: { ...route.query, page } })
}

async function deleteVendor(m: VendorResponse) {
  if (!confirm(t('list_common.delete_confirm', { title: m.title }))) return

  try {
    await $api.vendor.delete(m.id)
    $notify.add(t('vendors.delete_done'), { type: 'success' })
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

.cell-description {
  max-width: 420px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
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
