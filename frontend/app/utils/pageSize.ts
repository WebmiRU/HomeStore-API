export const PAGE_SIZES = [5, 10, 25, 50, 100] as const
export const DEFAULT_PAGE_SIZE = 10
export function parsePageSize(raw: unknown): number {
  const size = typeof raw === 'string' || typeof raw === 'number' ? Number(raw) : NaN
  return PAGE_SIZES.some(n => n === size) ? size : DEFAULT_PAGE_SIZE
}
