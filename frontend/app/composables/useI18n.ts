import { computed } from 'vue'
import type { TranslationKey } from '~/i18n/ru'
import type { Locale } from '~/repository/modules/option'

const COOKIE = 'home-store-locale'
type Dictionary = Record<string, string>
export function useI18n() {
  const stored = useCookie<string | null>(COOKIE, { default: () => null, sameSite: 'lax' })
  const dictionaries = useState<Record<string, Dictionary>>('locale-dictionaries', () => ({}))
  const languages = useState<{ value: string; label: string }[]>('locale-languages', () => [])
  const locale = useState<Locale>('locale', () => stored.value || 'ru')
  const touched = useState<boolean>('locale-touched', () => false)
  const isLocale = (value: string): value is Locale => value === 'ru' || value === 'en' || Object.prototype.hasOwnProperty.call(dictionaries.value, value)
  const dictionary = computed(() => dictionaries.value[locale.value] ?? dictionaries.value.ru ?? {})
  function t(key: TranslationKey, params?: Record<string, string | number>): string {
    const template = dictionary.value[key] ?? dictionaries.value.ru?.[key] ?? key
    return params ? template.replace(/\{(\w+)\}/g, (match, name: string) =>
      Object.prototype.hasOwnProperty.call(params, name) ? String(params[name]) : match) : template
  }
  function setLocale(next: Locale): void {
    if (!isLocale(next)) return
    touched.value = true
    locale.value = next
    stored.value = next
  }
  const { options, loaded } = useOptions()
  watch(() => [loaded.value, options.value.locale] as const, ([ready, next]) => {
    if (ready && !touched.value && isLocale(next)) {
      locale.value = next
      stored.value = next
    }
  }, { immediate: true })
  function pluralForm(count: number): 'one' | 'few' | 'many' {
    try {
      const form = new Intl.PluralRules(locale.value).select(count)
      if (form === 'one' || form === 'few') return form
    } catch { if (count === 1) return 'one' }
    return 'many'
  }
  function tp(key: TranslationKey, count: number, params: Record<string, string | number> = {}): string {
    return t(`${key}.${pluralForm(count)}` as TranslationKey, { count, ...params })
  }
  return { t, tp, locale, setLocale, isLocale, languages }
}
