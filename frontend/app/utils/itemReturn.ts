// Keep the entry point with this visit, not with the item ID or a shared
// localStorage key: two browser tabs may open the same item from different lists.
export const ITEM_RETURN_QUERY = 'returnTo'
export const ITEM_RETURN_FALLBACK = '/items'

export function itemPath(path: string): string | null {
  const match = /^\/items\/([0-9]+)\/?$/.exec(path)
  return match ? '/items/' + match[1] : null
}

export function safeItemReturn(value: unknown, currentPath: string): string | null {
  if (typeof value !== 'string' || value.length > 4096 ||
      !value.startsWith('/') || value.startsWith('//') ||
      /[\\\u0000-\u0020\u007f]/.test(value)) return null
  const path = value.split(/[?#]/, 1)[0]!
  // No external URLs, API endpoints, login/setup loops, or return to the same card.
  // Encoded slashes/backslashes in a path can be interpreted differently by routers.
  if (/%(?:2f|5c|00|0a|0d)/i.test(path) ||
      /^\/(?:api|login|setup)(?:\/|$)/i.test(path) ||
      (itemPath(currentPath) !== null && itemPath(path) === itemPath(currentPath))) return null
  return value
}

/** Used in real hrefs as well as router navigation, so Ctrl+click keeps its origin. */
export function itemLink(id: number, origin: string): string {
  const path = '/items/' + id
  const safe = safeItemReturn(origin, path)
  return safe ? path + '?' + ITEM_RETURN_QUERY + '=' + encodeURIComponent(safe) : path
}
