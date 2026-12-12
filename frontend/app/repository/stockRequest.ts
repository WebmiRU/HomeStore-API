/**
 * Keep a stock request identity until its outcome is known. A network error
 * does not prove that the server rolled back. Retrying the identical request
 * reuses the same identity, including after reload in this browser tab.
 */
type Pending = { key: string; body: string; committed?: boolean }
const fallback = new Map<string, Pending>()
const inFlight = new Set<string>()

function read(slot: string): Pending | undefined {
  try {
    const raw = sessionStorage.getItem(slot)
    if (raw) return JSON.parse(raw) as Pending
  } catch { /* storage may be disabled */ }
  return fallback.get(slot)
}

function write(slot: string, pending?: Pending) {
  if (pending) fallback.set(slot, pending)
  else fallback.delete(slot)
  try {
    if (pending) sessionStorage.setItem(slot, JSON.stringify(pending))
    else sessionStorage.removeItem(slot)
  } catch { /* in-memory fallback for this page */ }
}

function newKey() {
  // randomUUID is unavailable on insecure LAN origins; getRandomValues is not.
  return Array.from(crypto.getRandomValues(new Uint8Array(16)),
    byte => byte.toString(16).padStart(2, '0')).join('')
}

export async function submitStock<T>(
  url: string, body: object, send: (data: object) => Promise<T>,
): Promise<T> {
  if (!import.meta.client) throw new Error('Stock operations require a browser session')
  let actor = 'local'
  try { actor = localStorage.getItem('home-store-user-id') || actor } catch {}
  const slot = 'homestore-stock-pending:' + actor + ':' + url
  const serialized = JSON.stringify(body)
  const english = document.documentElement.lang.toLowerCase().startsWith('en')
  const unresolved = english
    ? 'The previous stock request may already have been applied. Check the movement journal before starting a new operation.'
    : 'Предыдущая складская операция могла быть выполнена. Проверьте журнал движений перед отправкой новой операции.'
  if (inFlight.has(slot)) throw new Error(unresolved)
  let pending = read(slot)
  if (pending && (pending.body !== serialized || pending.committed)) {
    if (!window.confirm(unresolved + (english
      ? '\n\nStart a NEW independent operation?'
      : '\n\nНачать НОВУЮ самостоятельную операцию?'))) {
      throw new Error(unresolved)
    }
    pending = undefined
  }
  const retried = Boolean(pending)
  pending ??= { key: newKey(), body: serialized }
  write(slot, pending)
  inFlight.add(slot)
  try {
    const result = await send({ ...body, request_id: pending.key })
    write(slot)
    return result
  } catch (error: any) {
    const status = error?.response?.status ?? error?.statusCode
    const details = error?.data ?? error?.response?._data
    if (status === 422 && details?.errors?.request_id) {
      // The server explicitly rejected a committed key; never silently
      // generate another one when the user clicks the same button again.
      write(slot, { ...pending, committed: true })
      throw error
    }
    if (!retried && [400, 401, 403, 404, 422, 429].includes(status)) {
      // These explicit first-attempt rejections did not commit a movement.
      write(slot)
      throw error
    }
    // A timeout, proxy/server failure or uncertain retry cannot establish
    // the outcome. Keep the identity and make the uncertainty visible.
    throw new Error(unresolved + (english
      ? ' Retrying the identical request will reuse its identifier.'
      : ' Повтор того же запроса использует прежний идентификатор.'))
  } finally {
    inFlight.delete(slot)
  }
}
