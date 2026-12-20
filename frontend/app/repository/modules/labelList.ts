import FetchFactory from '../factory'
import type { $Fetch } from 'ofetch'
import type { LabelPresetResponse } from './labelPreset'
import type { ItemResponse } from './item'
import type { StoreResponse } from './store'
import type { UserBrief } from './code'

export type LabelSheetStats = {
  labels_count: number
  labels_per_sheet: number
  full_sheets: number
  total_sheets: number
  last_sheet_labels: number
  free_slots: number
}

export type LabelListResponse = {
  id: number
  user_id?: number | null
  user?: UserBrief | null
  title: string
  label_preset_id: number
  /**
   * Печатать все коды предмета, а не только главный. Без этого набор
   * выдаёт по одной этикетке на предмет.
   */
  print_all_codes?: boolean
  created_at: string
  updated_at: string
  label_preset?: LabelPresetResponse | null
  items?: (ItemResponse & { label_copies?: number })[]
  stores?: (StoreResponse & { label_copies?: number })[]
  /** Сколько кодов сгенерировано в наборе. Непустой — набор безымянных этикеток. */
  codes_count?: number
  has_collisions?: boolean
  sheet_stats?: LabelSheetStats | null
}

export type LabelListChoice = { id: number; title: string; selected: boolean }

export type LabelListCreateData = {
  label_copies?: { kind: 'item' | 'store'; id: number; copies: number }[]
  title: string
  label_preset_id: number
  print_all_codes?: boolean
}

type PaginatedResponse<T> = {
  data: T[]
  links: {
    first: string | null
    last: string | null
    prev: string | null
    next: string | null
  }
  meta: {
    current_page: number
    from: number | null
    last_page: number
    per_page: number
    to: number | null
    total: number
  }
}

export type SharedLabelSet={id:number;title:string;owner_name:string;preset_title:string}

class LabelListModule extends FetchFactory<any> {
  private readonly baseUrl = '/label-list'

  constructor(fetcher: $Fetch) {
    super(fetcher)
  }

  async list(page?: number, perPage?: number): Promise<PaginatedResponse<LabelListResponse>> {
    const result = await this.call('GET', this.baseUrl, undefined, {
      params: { ...(page ? { page } : {}), ...(perPage ? { per_page: perPage } : {}) },
    })
    return result as unknown as PaginatedResponse<LabelListResponse>
  }

  async shared(page:number,perPage=10):Promise<PaginatedResponse<SharedLabelSet>>{
    return await this.call('GET',`${this.baseUrl}/shared`,undefined,{params:{page,per_page:perPage}}) as PaginatedResponse<SharedLabelSet>
  }
  async sharedCollisions(id:number):Promise<{has_collisions:boolean}>{
    return await this.call('GET',`${this.baseUrl}/shared/${id}/collisions`) as {has_collisions:boolean}
  }
  async generateShared(id:number):Promise<Blob>{
    return await this.call('GET',`${this.baseUrl}/shared/${id}/generate`,undefined,{responseType:'blob'}) as Blob
  }
  async get(id: number): Promise<LabelListResponse> {
    const result = await this.call('GET', `${this.baseUrl}/${id}`)
    const unwrapped = (result as any)?.data ?? result
    return unwrapped as LabelListResponse
  }

  async create(data: LabelListCreateData): Promise<LabelListResponse> {
    const result = await this.call('POST', this.baseUrl, data)
    const unwrapped = (result as any)?.data ?? result
    return unwrapped as LabelListResponse
  }

  /**
   * Создаёт набор безымянных этикеток: столько свободных кодов, сколько
   * помещается на лист по шаблону. Название назначает сервер.
   */
  async createBlank(labelPresetId: number): Promise<LabelListResponse> {
    const result = await this.call('POST', `${this.baseUrl}/blank`, {
      label_preset_id: labelPresetId,
    })
    const unwrapped = (result as any)?.data ?? result
    return unwrapped as LabelListResponse
  }

  async update(id: number, data: Partial<LabelListCreateData>): Promise<LabelListResponse> {
    const result = await this.call('PUT', `${this.baseUrl}/${id}`, data)
    const unwrapped = (result as any)?.data ?? result
    return unwrapped as LabelListResponse
  }

  async delete(id: number): Promise<void> {
    await this.call('DELETE', `${this.baseUrl}/${id}`)
  }

  async choices(kind: 'item' | 'store', target?: number): Promise<LabelListChoice[]> {
    const result = await this.call('GET', `${this.baseUrl}/choices`, undefined, { params: { kind, target } })
    return (result as any)?.data ?? result
  }

  async all(): Promise<LabelListResponse[]> {
    const result = await this.call('GET', `${this.baseUrl}/all`)
    const data = (result as any)?.data ?? result
    return (Array.isArray(data) ? data : []) as LabelListResponse[]
  }

  async generate(id: number): Promise<Blob> {
    const blob = await this.call('GET', `${this.baseUrl}/${id}/generate`, undefined, {
      responseType: 'blob',
    })
    return blob as unknown as Blob
  }

  async printDocument(id: number, shared = false, fullOnly = false): Promise<Blob> {
    return await this.call('GET', `${this.baseUrl}/${shared ? 'shared/' : ''}${id}/generate`, undefined, {
      params: { direct: true, full_only: fullOnly },
      responseType: 'blob',
    }) as Blob
  }

  async attachBatch(labelListId: number, itemIds: number[], storeIds: number[]): Promise<void> {
    await this.call('POST', `${this.baseUrl}/${labelListId}/attach-batch`, { item_ids: itemIds, store_ids: storeIds }, { retry: 0 })
  }

  async attachItem(labelListId: number, itemId: number): Promise<void> {
    await this.call('POST', `${this.baseUrl}/${labelListId}/item/${itemId}`)
  }

  async detachItem(labelListId: number, itemId: number): Promise<void> {
    await this.call('DELETE', `${this.baseUrl}/${labelListId}/item/${itemId}`)
  }

  async attachStore(labelListId: number, storeId: number): Promise<void> {
    await this.call('POST', `${this.baseUrl}/${labelListId}/store/${storeId}`)
  }

  async detachStore(labelListId: number, storeId: number): Promise<void> {
    await this.call('DELETE', `${this.baseUrl}/${labelListId}/store/${storeId}`)
  }
}

export default LabelListModule
