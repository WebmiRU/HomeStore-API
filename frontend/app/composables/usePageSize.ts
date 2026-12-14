import { parsePageSize } from '~/utils/pageSize'
export function usePageSize() {
  const route = useRoute()
  const router = useRouter()
  const perPage = computed(() => parsePageSize(route.query.per_page))
  function setPerPage(value: number) {
    const size = parsePageSize(value)
    if (size === perPage.value) return
    return router.push({ query: { ...route.query, page: undefined, per_page: size === 10 ? undefined : size } })
  }
  return { perPage, setPerPage }
}
