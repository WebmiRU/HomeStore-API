// Frame keyboard-wedge scans without merging two codes separated by Enter/Tab.
export class ScanBuffer {
  private value = ''
  private overflow = false
  get pending(): boolean { return this.value.length > 0 || this.overflow }
  append(character: string): void {
    if (this.overflow) return
    if (this.value.length + character.length > 256) {
      this.value = ''
      this.overflow = true
    } else {
      this.value += character
    }
  }
  finish(): { code: string | null; overflow: boolean } {
    const result = { code: !this.overflow && this.value.length >= 8 ? this.value : null, overflow: this.overflow }
    this.value = ''
    this.overflow = false
    return result
  }
}

export type QueuedScan = { code: string; actor: string; mode?: 'replenish' | 'writeoff' }
export function scanActor(): string {
  try { return localStorage.getItem('home-store-user-id') || 'local' }
  catch { return 'local' }
}

export function enqueueScan(queue: QueuedScan[], entry: QueuedScan): boolean {
  if (queue.length >= 1000) return false
  queue.push(entry)
  return true
}
export function completeScan(queue: QueuedScan[], entry: QueuedScan): boolean {
  if (queue[0] !== entry) return false
  queue.shift()
  return true
}
