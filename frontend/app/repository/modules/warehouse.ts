import FetchFactory from '../factory'
import type { $Fetch } from 'ofetch'
import type { AccessRight } from './access'
import type { UserProfileResponse } from './userProfile'
import type { ImageResponse } from './image'
import type { ContentsNode } from './store'

export type WarehouseResponse = {
  id: number
  title: string
  user_id: number
  rights: AccessRight[]
  is_owner: boolean
  can_create: boolean
  can_move?: boolean
  user?: UserProfileResponse | null
  /** Фотографии склада: снимок с парковки, по которому склад узнают. */
  images?: ImageResponse[]
  created_at: string
  updated_at: string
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

class WarehouseModule extends FetchFactory<any> {
  private readonly baseUrl = '/warehouse'

  constructor(fetcher: $Fetch) {
    super(fetcher)
  }

  async list(page?: number, perPage?: number): Promise<PaginatedResponse<WarehouseResponse>> {
    const result = await this.call('GET', this.baseUrl, undefined, {
      params: { ...(page ? { page } : {}), ...(perPage ? { per_page: perPage } : {}) },
    })
    return result as unknown as PaginatedResponse<WarehouseResponse>
  }

  async all(): Promise<WarehouseResponse[]> {
    const result = await this.call('GET', `${this.baseUrl}/all`)
    return (result as any)?.data ?? result
  }

  /** Дерево содержимого склада: хранилища склада с предметами. */
  async contents(id: number): Promise<ContentsNode> {
    const result = await this.call('GET', `${this.baseUrl}/${id}/contents`)
    return ((result as any)?.data ?? result) as ContentsNode
  }

  async get(id: number): Promise<WarehouseResponse> {
    const result = await this.call('GET', `${this.baseUrl}/${id}`)
    const unwrapped = (result as any)?.data ?? result
    return unwrapped as WarehouseResponse
  }

  async create(data: {
    title: string
    /**
     * Фото, загруженные до создания: сущности ещё не было, привязать их было
     * не к чему, и теперь они перечисляются здесь — сервер привяжет их в той
     * же транзакции, что и сам склад.
     */
    images?: { id: number; alt?: string | null }[]
  }): Promise<WarehouseResponse> {
    const result = await this.call('POST', this.baseUrl, data)
    const unwrapped = (result as any)?.data ?? result
    return unwrapped as WarehouseResponse
  }

  async update(id: number, data: { title?: string }): Promise<WarehouseResponse> {
    const result = await this.call('PUT', `${this.baseUrl}/${id}`, data)
    const unwrapped = (result as any)?.data ?? result
    return unwrapped as WarehouseResponse
  }

  async delete(id: number): Promise<void> {
    await this.call('DELETE', `${this.baseUrl}/${id}`)
  }
}

export default WarehouseModule
