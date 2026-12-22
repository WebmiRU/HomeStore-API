<template>
  <div v-if="loading">{{ t('form.loading') }}</div>
  <div v-else-if="error" role="alert">
    {{ error }}
    <button type="button" @click="load">{{ t('favorites.retry') }}</button>
  </div>
  <div v-else class="favorite-fields" @keydown.enter.prevent="save">
    <label class="favorite-check">
      <input type="checkbox" v-model="favorite" :disabled="saving" />
      {{ t('favorites.add') }}
    </label>
    <label class="favorite-order">
      <span>{{ t('favorites.sort_order') }}</span>
      <input type="number" v-model.number="sortOrder" step="1" min="-2147483648" max="2147483647" :disabled="saving || !favorite" />
    </label>
    <small>{{ t('favorites.sort_hint') }}</small>
    <div><button type="button" class="btn-save" :disabled="saving || !dirty || !valid" @click="save">{{ t('form.save') }}</button></div>
  </div>
</template>
<script setup lang="ts">
import type { FavoriteState } from '~/repository/modules/code'
const props = defineProps<{ itemId: number }>()
const { t } = useI18n()
const { $api, $notify } = useNuxtApp()
const loading = ref(true)
const saving = ref(false)
const error = ref<string | null>(null)
const initial = ref<FavoriteState>({ favorite: false, sort_order: 0 })
const favorite = ref(false)
const sortOrder = ref<number | string>(0)
const valid = computed(() => !favorite.value || (typeof sortOrder.value === 'number' && Number.isInteger(sortOrder.value) && sortOrder.value >= -2147483648 && sortOrder.value <= 2147483647))
const dirty = computed(() => favorite.value !== initial.value.favorite || (favorite.value && sortOrder.value !== initial.value.sort_order))
function apply(value: FavoriteState) {
  initial.value = value
  favorite.value = value.favorite
  sortOrder.value = value.sort_order
}
async function load() {
  loading.value = true
  error.value = null
  try { apply(await $api.code.favorite(props.itemId)) }
  catch (err) { error.value = formatApiError(err, t('favorites.load_failed')) }
  finally { loading.value = false }
}
async function save() {
  if (saving.value || !valid.value || !dirty.value) return
  saving.value = true
  try {
    apply(await $api.code.setFavorite(props.itemId, { favorite: favorite.value, sort_order: favorite.value ? Number(sortOrder.value) : 0 }))
    $notify.add(t('favorites.saved'), { type: 'success' })
  } catch (err) {
    $notify.add(formatApiError(err, t('form.save_failed')), { type: 'error', timer: 10 })
  } finally { saving.value = false }
}
onMounted(load)
</script>
<style scoped>
.favorite-fields { display: flex; flex-direction: column; align-items: flex-start; gap: 12px; }
.favorite-check { display: flex; align-items: center; gap: 8px; }
.favorite-order { display: flex; flex-direction: column; gap: 6px; }
.favorite-order input { width: 140px; max-width: 100%; }
.btn-save { background: var(--accent-bg); color: var(--accent-ink); border: 1px solid var(--accent); border-radius: 4px; padding: 8px 24px; font: inherit; cursor: pointer; }
.btn-save:disabled { opacity: .5; cursor: default; }
small { color: var(--text-muted); }
</style>
