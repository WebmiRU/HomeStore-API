type Dictionary = Record<string, string>
export default defineNuxtPlugin(async () => {
  const dictionaries = useState<Record<string, Dictionary>>('locale-dictionaries', () => ({}))
  const languages = useState<{ value: string; label: string }[]>('locale-languages', () => [])
  const read = async (url: string) => {
    const response = await fetch(url, { cache: 'no-store' })
    if (!response.ok) throw new Error('Locale unavailable')
    return response.json()
  }
  let codes: { value: string; label: string }[]
  try {
    codes = await read('/locales/index.json')
    if (!Array.isArray(codes)) throw new Error('Invalid locale index')
  } catch {
    codes = [{ value: 'ru', label: 'Русский' }, { value: 'en', label: 'English' }]
  }
  const loaded = await Promise.all(codes.filter(x => /^[a-z]{2,3}(-[a-z0-9]{2,8})?$/.test(x.value)).map(async x => {
    try {
      const data = await read('/locales/' + x.value + '.json')
      if (!data || Array.isArray(data) || typeof data !== 'object') throw new Error('Invalid locale')
      const valid = Object.fromEntries(Object.entries(data).filter(([,v]) => typeof v === 'string')) as Dictionary
      if (!Object.keys(valid).length) throw new Error('Empty locale')
      return { ...x, data: valid }
    } catch { return null }
  }))
  const available = loaded.filter((x): x is NonNullable<typeof x> => x !== null)
  dictionaries.value = Object.fromEntries(available.map(x => [x.value, x.data]))
  languages.value = available.map(({ value, label }) => ({ value, label }))
})
