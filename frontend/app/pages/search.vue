<template>
  <SearchResultsTable
    :title="t('search.title', { query })"
    :results="results"
    :loading="loading"
    :error="error"
    :empty-message="t('search.empty')"
    @refresh="search"
    route-pagination
  />
</template>
<script setup lang="ts">
import type { FulltextSearchResult } from '~/repository/modules/code'
const { t } = useI18n()
const { $api } = useNuxtApp()
const route = useRoute()
const router = useRouter()
const query = ref(typeof route.query.q === 'string' ? route.query.q : '')
const results = ref<FulltextSearchResult[]>([])
const loading = ref(true)
const error = ref<string | null>(null)
/**
 * Введён ли в поиск код — буквально, символ в символ.
 *
 * Код набирают руками чаще, чем кажется: принтер этикеток отдал лист, код
 * сгорел, наклейка переехала с ящика на ящик. Искать его в общем поиске —
 * путь: он не название, не артикул и не производитель, и в выдаче он
 * терялся среди предметов «похожих». Теперь такой ввод идёт тем же путём,
 * что и сканирование, — на главную с кодом, где сценарий уже есть целиком:
 * предмет найден, код не найден, код без привязки.
 *
 * Проверка идёт тем же запросом, что и у сканера, и «найдено» считается
 * строго: ответ с предметом или хранилищем и без вариантов. Код без
 * привязки и код, подходящий под несколько предметов, — это уже не
 * однозначное совпадение, и обычный поиск полезнее.
 */
async function isExactCode(q: string): Promise<boolean> {
  try {
    const result = await $api.code.search(q)

    return 'payload' in result && result.payload !== null
  } catch {
    // Код не найден или сеть отвалилась — ищем как обычный текст.
    return false
  }
}

let revision = 0
async function search() {
  const request = ++revision
  const q = typeof route.query.q === 'string' ? route.query.q : ''
  if (!q) {
    results.value = []
    error.value = t('search.no_query')
    loading.value = false
    return
  }
  loading.value = true
  error.value = null
  results.value = []
  if (await isExactCode(q)) {
    if (request === revision) void router.push({ path: '/', query: { scan: q } })
    return
  }
  if (request !== revision) return
  if (query.value !== q && route.query.page !== undefined) {
    void router.replace({ query: { ...route.query, page: undefined } })
  }
  query.value = q
  try {
    const rows = await $api.code.fulltextSearch(q)
    if (request === revision) results.value = rows
  } catch (err: unknown) {
    if (request === revision) error.value = formatApiError(err, t('search.failed'))
  } finally {
    if (request === revision) loading.value = false
  }
}

const { trigger } = useSearchTrigger()
onMounted(search)
onBeforeUnmount(() => { revision++ })
watch(() => route.query.q, search)
watch(trigger, search)
</script>
