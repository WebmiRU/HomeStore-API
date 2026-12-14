import { ITEM_RETURN_QUERY, itemPath, safeItemReturn } from '~/utils/itemReturn'

export default defineNuxtRouteMiddleware((to, from) => {
  if (import.meta.server) return
  const target = itemPath(to.path)
  if (!target || safeItemReturn(to.query[ITEM_RETURN_QUERY], target)) return
  if (!from.matched.length || itemPath(from.path) === target) return
  // Returning to a different item must not make the just-closed item its origin.
  if (safeItemReturn(from.query[ITEM_RETURN_QUERY], from.path) === to.fullPath) return
  const origin = safeItemReturn(from.fullPath, target)
  if (!origin) return
  // Vue Router redirects the pending navigation, preserving its push/replace
  // semantics. Do not replace the originating list entry in browser history.
  return navigateTo({ path: to.path, query: { ...to.query, [ITEM_RETURN_QUERY]: origin }, hash: to.hash })
})
