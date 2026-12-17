/** Print the server-rendered vector document through the current device's
 * installed printer driver. No PDF, download, or external print service. */
export async function printLabels(blob: Blob): Promise<void> {
  const html = await blob.text()
  if (!blob.type.startsWith('text/html') || !html.startsWith('<!doctype html>')) {
    throw new Error('Invalid print document')
  }
  await new Promise<void>((resolve, reject) => {
    const frame = document.createElement('iframe')
    frame.setAttribute('sandbox', 'allow-same-origin allow-modals')
    frame.setAttribute('aria-hidden', 'true')
    frame.style.cssText = 'position:fixed;left:-10000px;top:0;width:1px;height:1px;border:0'
    let fallback: number | undefined
    const cleanup = () => { window.clearTimeout(timeout); window.clearTimeout(fallback); frame.remove() }
    const timeout = window.setTimeout(() => { cleanup(); reject(new Error('Print document timed out')) }, 30000)
    frame.onload = () => {
      if (!frame.contentDocument?.querySelector('svg')) return
      window.clearTimeout(timeout)
      const target = frame.contentWindow
      if (!target) { cleanup(); reject(new Error('Print window unavailable')); return }
      target.addEventListener('afterprint', cleanup, { once: true })
      // Some browser engines don't emit afterprint when the dialog is cancelled.
      fallback = window.setTimeout(cleanup, 10 * 60 * 1000)
      try {
        target.focus()
        target.print()
        resolve()
      } catch (error) {
        cleanup()
        reject(error)
      }
    }
    frame.srcdoc = html
    document.body.appendChild(frame)
  })
}
