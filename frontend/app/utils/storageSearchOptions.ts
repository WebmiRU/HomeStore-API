export type StorageSearchOption = {
  id: number | null
  title: string
  path: string
  disabled?: boolean
  display?: string
}

type StorageNode = {
  id: number
  title: string
  parent_id: number | null
  warehouse?: { title: string } | null
}
type StorageLocation = StorageNode & { parents?: StorageNode[] }

export function storageEmptyOption(title: string): StorageSearchOption {
  return { id: null, title, path: title }
}

/** Build searchable paths without making additional ancestors selectable. */
export function storagePaths(stores: StorageLocation[]): Map<number, string> {
  const nodes = new Map<number, StorageNode>()
  for (const store of stores) {
    for (const parent of store.parents ?? []) nodes.set(parent.id, parent)
  }
  for (const store of stores) nodes.set(store.id, store)
  const paths = new Map<number, string>()
  for (const store of stores) {
    const titles: string[] = []
    const seen = new Set<number>()
    let current: StorageNode | undefined = store
    let warehouse: string | undefined
    while (current && !seen.has(current.id)) {
      seen.add(current.id)
      titles.unshift(current.title)
      warehouse ??= current.warehouse?.title
      current = current.parent_id === null ? undefined : nodes.get(current.parent_id)
    }
    paths.set(store.id, [warehouse, ...titles].filter(Boolean).join(' / '))
  }
  return paths
}

export function searchStorageOptions(options: StorageSearchOption[], query: string): StorageSearchOption[] {
  const words = query.toLocaleLowerCase().trim().split(/\s+/).filter(Boolean)
  return options.filter(option => words.every(word => (option.title + ' ' + option.path).toLocaleLowerCase().includes(word)))
    .sort((a, b) => a.id === b.id ? 0 : a.id === null ? -1 : b.id === null ? 1 :
      a.path.localeCompare(b.path, undefined, { numeric: true }))
}

export function initialStorageOption(options: StorageSearchOption[], selected?: number | null): number | null | undefined {
  const enabled = options.filter(option => !option.disabled)
  const active = enabled.find(option => option.id === selected) ?? enabled[0]
  return active?.id
}

export function stepStorageOption(options: StorageSearchOption[], active: number | null | undefined, delta: number): number | null | undefined {
  const enabled = options.filter(option => !option.disabled)
  const index = enabled.findIndex(option => option.id === active)
  const next = index < 0 ? (delta > 0 ? 0 : enabled.length - 1) : Math.max(0, Math.min(enabled.length - 1, index + delta))
  return enabled[next]?.id
}
