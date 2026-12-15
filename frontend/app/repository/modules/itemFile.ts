import FetchFactory from '../factory'
import type { $Fetch } from 'ofetch'

export type ItemFile = {
  id: number
  original_name: string
  mime: string
  size: number
  description: string | null
  sha256: string
  created_at: string
}

export default class ItemFileModule extends FetchFactory<any> {
  constructor(fetcher: $Fetch) { super(fetcher) }
  private path(item: number, id?: number) {
    return '/item/' + item + '/files' + (id === undefined ? '' : '/' + id)
  }
  async list(item: number): Promise<ItemFile[]> {
    return (await this.call('GET', this.path(item))).data
  }
  async upload(item: number, file: File): Promise<{data: ItemFile, attached: boolean}> {
    const form = new FormData()
    form.append('file', file)
    return this.call('POST', this.path(item), form)
  }
  async download(item: number, id: number): Promise<Blob> {
    return this.call('GET', this.path(item, id), undefined, { responseType: 'blob' })
  }
  async edit(item: number, id: number, description: string | null): Promise<ItemFile> {
    return (await this.call('PATCH', this.path(item, id), { description })).data
  }
  async remove(item: number, id: number) {
    await this.call('DELETE', this.path(item, id))
  }
}
