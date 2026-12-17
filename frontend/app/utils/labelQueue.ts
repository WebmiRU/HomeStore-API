import type { LabelSheetStats } from '../repository/modules/labelList'

/** Capacity and count are supplied by the same server queries that render labels. */
export function queueNotice(stats: LabelSheetStats | null | undefined) {
  if (!stats || stats.labels_per_sheet <= 0) return null
  return {
    ready: stats.full_sheets > 0,
    count: stats.labels_count,
    capacity: stats.labels_per_sheet,
    sheets: stats.full_sheets,
    remainder: stats.labels_count % stats.labels_per_sheet,
  }
}
