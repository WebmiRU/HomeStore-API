import { systemJSON } from '~/utils/systemApi'
export function useSystemAccess() {
 const allowed = useState<boolean>('system-admin-allowed', () => false)
 async function refresh() {
  if (import.meta.server) return false
  const token = localStorage.getItem('home-store-token')
  if (!token) { allowed.value = false; return false }
  try {
   const result = await systemJSON<{ allowed: boolean }>('access')
   if (token === localStorage.getItem('home-store-token')) allowed.value = result.allowed
  } catch { if (token === localStorage.getItem('home-store-token')) allowed.value = false }
  return allowed.value
 }
 return { allowed, refresh }
}
