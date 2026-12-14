<template>
  <div class="edit-page">
    <h3 class="page-title">{{ t('warehouses.edit_title', { id }) }}</h3>

    <div v-if="loading" class="loading">{{ t('form.loading') }}</div>
    <div v-else-if="loadError" class="error">{{ loadError }}</div>

    <template v-else>
      <InventoryStartButton v-if="warehouse?.is_owner === true" class="inventory-page-action" kind="warehouse" :root="id" />
      <TabBar :tabs="tabs" class="edit-tabs" />

      <form @submit.prevent="save" class="edit-form">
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


          <div class="form-actions">
            <button v-if="canEdit" type="submit" class="btn-save" :disabled="saving">{{
              t('form.save')
            }}</button>
            <NuxtLink to="/warehouses" class="btn-cancel">{{ t('form.cancel') }}</NuxtLink>
          </div>
        </section>

        <section v-if="activeTab === 'contents'" class="tab-section">
          <ContentsTree kind="warehouse" :entity-id="Number(id)" />
        </section>

        <section v-if="activeTab === 'images'" class="tab-section">
          <ImagesTable
            v-model="images"
            entity="warehouse"
            :entity-id="Number(id)"
            :readonly="!canEdit"
          />
        </section>

        <section v-if="activeTab === 'rights'" class="tab-section">
          <AccessGrants :scoped-warehouse="warehouse" />
        </section>

        <section v-if="activeTab === 'stats'" class="tab-section">
          <EntityAuditStats entity-type="warehouse" :entity-id="Number(id)" />
        </section>
      </form>
    </template>
  </div>
</template>

<script setup lang="ts">
import { ref, reactive, computed, onMounted } from 'vue'
import { formatApiError } from '~/composables/formatApiError'
import type { WarehouseResponse } from '~/repository/modules/warehouse'
import type { ImageResponse } from '~/repository/modules/image'

const { $api, $notify } = useNuxtApp()
const { t } = useI18n()
const singleUserMode = useState<boolean>('single-user-mode', () => false)
const route = useRoute()

const id = route.params.id as string

const loading = ref(true)
const loadError = ref<string | null>(null)
const saving = ref(false)
const warehouse = ref<WarehouseResponse | null>(null)
/** Фотографии склада: правятся вкладкой «Изображения», как у предмета. */
const images = ref<ImageResponse[]>([])

const form = reactive({
  title: '',
})

const tabs = computed(() => {
  const base = [{ key: 'main', label: t('warehouses.main_tab') }]
  const isOwner = warehouse.value?.is_owner === true
  base.push({ key: 'contents', label: t('warehouses.contents_tab') })
  base.push({ key: 'images', label: t('warehouses.images_tab') })
  if (isOwner && !singleUserMode.value) {
    base.push({ key: 'rights', label: t('warehouses.rights_tab') })
  }
  base.push({ key: 'stats', label: t('warehouses.stats_tab') })
  return base
})

const canEdit = computed(() => warehouse.value?.rights?.includes('modify') ?? false)

const activeTab = computed(() => {
  const q = route.query.tab
  if (typeof q === 'string' && tabs.value.some((t) => t.key === q)) {
    return q
  }
  return 'main'
})

async function load() {
  loading.value = true
  loadError.value = null
  try {
    const warehouseResult = await $api.warehouse.get(Number(id))
    warehouse.value = warehouseResult
    images.value = warehouseResult.images ?? []
    form.title = warehouseResult.title
  } catch (err: any) {
    loadError.value = err?.data?.error || err?.message || String(err)
  } finally {
    loading.value = false
  }
}

async function save() {
  if (!canEdit.value) return
  saving.value = true
  try {
    await $api.warehouse.update(Number(id), {
      title: form.title,
    })
    $notify.add(t('form.saved', { title: t('warehouses.one') }), { type: 'success' })
  } catch (err: any) {
    $notify.add(formatApiError(err, t('form.save_failed')), { type: 'error', timer: 10 })
  } finally {
    saving.value = false
    void refreshAccess()
  }
}

const refreshAccess = useAccessRefresh(warehouse, loading, saving,
  () => $api.warehouse.get(Number(id)),
  () => { images.value = []; loadError.value = t('access_rights.access_lost') },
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

.field-input[readonly],
.field-select:disabled {
  opacity: 0.7;
  cursor: default;
}

.btn-cancel {
  padding: 8px 16px;
  font-size: 14px;
  color: var(--text-muted);
  text-decoration: none;
  border: 1px dashed var(--border-strong);
  border-radius: 4px;
  display: inline-flex;
  align-items: center;
}

.btn-cancel:hover {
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
