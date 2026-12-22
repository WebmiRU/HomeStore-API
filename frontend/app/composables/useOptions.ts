import type { OptionData, OptionResponse } from '~/repository/modules/option'
import { isNavGroup, navTree, sortNavKeys, type NavEntry } from '~/utils/navigation'

/**
 * Умолчания повторяют то, что отдаёт сервер для пользователя без строки
 * настроек. Дублирование неприятное, но вынужденное: до первого ответа
 * настройки в клиенте нет, и без своих значений меню на миг соберётся не так.
 * Сервер остаётся источником правды: load() перезаписывает это значение его
 * ответом.
 */
const defaultOptions = (): OptionResponse => ({
  menu_order: [],
  menu_hidden: [],
  operation_mode: 'search',
  locale: 'ru',
  remember_operation_mode: true,
  show_favorites: true,
  link_click: 'navigate',
  // Те же умолчания, что отдаёт сервер: тема «как в системе» и синий акцент.
  // Дублирование неприятное, но без него на первый экран, пока настройки не
  // приехали, показалось бы тёмное с зелёным, а потом щёлкнуло на другое.
  theme: 'system',
  accent: 'blue',
})

// Serialize partial settings updates from all components in this browser.
let writeTail: Promise<unknown> = Promise.resolve()
let revision = 0
let writeRevision = 0
let loadedIdentity: string | null = null
let loading: Promise<void> | null = null
let loadingIdentity: string | null = null

function identity(): string {
  if (!import.meta.client) return ''
  return localStorage.getItem('home-store-token') ?? ('local:' + (localStorage.getItem('home-store-user-id') ?? ''))
}

export function useOptions() {
  const { $api } = useNuxtApp()
  const state = useState<OptionResponse | null>('user-options', () => null)

  /** Настройки всегда объект: null означает «ещё не пришли», а не «пусто». */
  const options = computed<OptionResponse>(() => state.value ?? defaultOptions())
  const loaded = computed(() => state.value !== null)

  const systemAllowed = useState<boolean>('system-admin-allowed', () => false)
  const singleUserMode = useState<boolean>('single-user-mode', () => false)
  const hidden = computed(() => new Set(options.value.menu_hidden))

  async function load(): Promise<void> {
    if (import.meta.server) return
    const session = identity()
    if (loadedIdentity === session && state.value) return
    if (loading && loadingIdentity === session) return loading
    if (loadedIdentity !== session) state.value = null
    const version = revision
    const writeVersion = writeRevision
    loadingIdentity = session
    const task = (async () => {
      try {
        const result = await $api.option.get()
        if (session === identity() && version === revision && writeVersion === writeRevision) {
          state.value = result
          loadedIdentity = session
        }
      } catch {
        // Keep defaults for display, but retry on the next load.
      }
    })()
    loading = task
    try { await task } finally {
      if (loading === task) { loading = null; loadingIdentity = null }
    }
  }

  async function save(patch: OptionData): Promise<OptionResponse> {
    const session = identity()
    const version = revision
    // Send only changed fields. Both engines apply patches transactionally.
    // Sending an old full settings object could overwrite another device.
    const task = writeTail.catch(() => {}).then(async () => {
      if (session !== identity() || revision !== version) throw new Error('Session changed')
      writeRevision++
      const saved = await $api.option.update(patch)
      if (session === identity() && revision === version) {
        // Invalidate GETs that started while the PUT was still in flight.
        writeRevision++
        state.value = saved
        loadedIdentity = session
      }
      return saved
    })
    writeTail = task
    return task
  }

  /** Discard data from the old authenticated session. */
  function reset(): void {
    revision++
    loadedIdentity = null
    loadingIdentity = null
    loading = null
    state.value = null
  }

  const isHidden = (key: string): boolean => hidden.value.has(key)

  /**
   * Меню, каким его видит этот пользователь: без спрятанных пунктов и в его
   * порядке. Вложенные пункты сортируются внутри своей группы.
   *
   * Права пользователей, когда они появятся, встанут здесь же — отдельным
   * фильтром перед фильтром скрытых. Смешивать их в один список не надо:
   * скрытие — это «не хочу видеть», права — «нельзя».
   */
  const visibleTree = computed<NavEntry[]>(() => {
    const order = options.value.menu_order
    const visible = navTree.filter(
      (entry) => !isHidden(entry.key) && (entry.key !== 'backups' || systemAllowed.value) && (entry.key !== 'team' || !singleUserMode.value),
    )
    const shown = (keys: string[]) =>
      sortNavKeys(
        keys.filter((key) => !isHidden(key)),
        order,
      )

    // Верхний уровень сортируется целиком, вместе с группами. Раньше в карту
    // порядка попадали только пункты без вложенных: у группы в карте не было
    // ключа, сравнение давало NaN, а сортировка на NaN ничего не меняет. Из-за
    // этого группу с вложенными пунктами нельзя было переставить вообще —
    // ни настройкой, ни вручную.
    const topKeys = shown(visible.map((entry) => entry.key))

    return topKeys.map((key) => {
      const entry = visible.find((item) => item.key === key)!

      if (!isNavGroup(entry)) return entry

      return {
        ...entry,
        items: shown(entry.items.map((item) => item.key)).map(
          (itemKey) => entry.items.find((item) => item.key === itemKey)!,
        ),
      }
    })
  })

  return { options, loaded, load, save, reset, isHidden, visibleTree }
}
