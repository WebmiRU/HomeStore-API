import { queueNotice } from '~/utils/labelQueue'

export function useLabelQueueNotice() {
  const { $api, $notify } = useNuxtApp()
  const { t } = useI18n()

  // Called only after a successful mutation. A failed refresh must never
  // report that the already-committed mutation failed.
  async function notifyLabelQueues(ids: number[]) {
    await Promise.all([...new Set(ids)].map(async (id) => {
      const links = [{ label: t('label_lists.queue_open'), to: `/label-lists/${id}` }]
      try {
        const list = await $api.labelList.get(id)
        const state = queueNotice(list.sheet_stats)
        if (!state) {
          $notify.add(t('label_lists.added_to', { title: list.title }), { timer: 5, links })
          return
        }
        const title = list.label_preset?.title || list.title
        const { ready, ...counts } = state
        const params = { title, ...counts }
        if (ready) {
          $notify.add(t('label_lists.queue_ready', params), {
            type: 'print-ready',
            heading: t('label_lists.queue_ready_heading'),
            timer: 5,
            links: [{ label: t('label_lists.queue_open_print'), to: `/label-lists/${id}` }],
          })
        } else {
          $notify.add(t('label_lists.queue_progress', params), { timer: 5, links })
        }
      } catch {
        $notify.add(t('label_lists.queue_refresh_failed'), { timer: 5, type: 'warning', links })
      }
    }))
  }
  return { notifyLabelQueues }
}
