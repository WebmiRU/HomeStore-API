export default defineNuxtRouteMiddleware(async (to) => {
  if (import.meta.server) return
  const stockWrite = useState<boolean>('backend-stock-write', () => false)
  const catalogWrite = useState<boolean>('backend-catalog-write', () => false)
  const thumbnailPrefix = useState<string>('backend-thumbnail-prefix', () => '/image')
  const thumbnails = useState<boolean>('backend-thumbnails-available', () => true)
  const readOnly = useState<boolean>('backend-read-only', () => false)
  const single = useState<boolean>('single-user-mode', () => false)
  const id = useState<number | null>('current-user-id', () => null)
  const allowed = useState<boolean>('system-admin-allowed', () => false)
  const token = localStorage.getItem('home-store-token')
  try {
    const response = await fetch('/api/system/session', { cache: 'no-store' })
    if (!response.ok) throw new Error('Session status unavailable')
    const session = (await response.json()) as { single_user_mode: boolean; user?: { id: number }; read_only?: boolean; catalog_write?: boolean; stock_write?: boolean; admin_available?: boolean; thumbnails_available?: boolean; thumbnail_prefix?: string }
    readOnly.value = session.read_only === true
    thumbnails.value = session.thumbnails_available !== false
    thumbnailPrefix.value = session.thumbnail_prefix ?? '/image'
    catalogWrite.value = session.catalog_write === true
    stockWrite.value = session.stock_write === true
    if (session.single_user_mode && session.user) {
      single.value = true
      localStorage.removeItem('home-store-token')
      localStorage.setItem('home-store-user-id', String(session.user.id))
      id.value = session.user.id
      allowed.value = session.admin_available !== false && !readOnly.value
      if (to.path === '/login' || to.path === '/access' || to.path === '/users' || to.path === '/users/create' || (to.path.startsWith('/users/') && to.path !== `/users/${session.user.id}`)) return navigateTo('/', { replace: true })
      return
    }
  } catch {
    // Never infer that authentication is disabled on a failed request.
  }
  if (single.value) {
    localStorage.removeItem('home-store-user-id')
    id.value = null
    allowed.value = false
  }
  single.value = false
  if (to.path === '/login') return
  if (!token) return navigateTo('/login?redirect=' + encodeURIComponent(to.fullPath))
})
