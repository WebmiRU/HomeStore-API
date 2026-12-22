<template>
  <section class="home-favorites">
    <SearchResultsTable
      :title="t('favorites.title')"
      :results="results"
      :loading="loading"
      :error="error"
      :empty-message="t('favorites.empty')"
      :actions-disabled="actionsDisabled" :label-actions="false" route-pagination
    />
    <button v-if="error" type="button" @click="load">{{ t('favorites.retry') }}</button>
  </section>
</template>
<script setup lang="ts">
import type { FulltextSearchResult } from '~/repository/modules/code'
const props = defineProps<{ actionsDisabled: boolean; submitting: boolean }>()
const { t } = useI18n()
const { $api } = useNuxtApp()
const results = ref<FulltextSearchResult[]>([])
const loading = ref(true)
const error = ref<string | null>(null)
let revision=0
async function load() {
  const request = ++revision
  loading.value = true
  error.value = null
  try {
    const rows = await $api.code.favorites()
    if (request === revision) results.value = rows
  } catch (err) {
    if (request === revision) error.value = formatApiError(err, t('favorites.load_failed'))
  } finally {
    if (request === revision) loading.value = false
  }
}
onMounted(load)
watch(() => props.submitting, (next, prev) => { if (prev && !next) void load() })
onBeforeUnmount(() => { revision++ })
</script>
<style scoped>
.home-favorites { margin-top: 24px; width: 100%; min-width: 0; }
</style>
