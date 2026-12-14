import FetchFactory from '../factory'
import type { $Fetch } from 'ofetch'

export type UserProfileResponse = {
  id: number
  name: string
  email: string
  blocked_at?: string | null
  avatar_url: string | null
  /**
   * sha256 аватара: по нему берётся лёгкая миниатюра. Без него пришлось бы
   * грузить оригинал целиком.
   */
  avatar_sha: string | null
  /** Размеры аватара: нужны, чтобы не предлагать увеличенные варианты. */
  avatar_width: number | null
  avatar_height: number | null
  /** Пределы миниатюр аватара: см. ImageResponse.thumbs. */
  avatar_thumbs: { cover: number; contain: number } | null
  created_at: string
  updated_at: string
}

export type TransferPlan = {source_id:number; target_id:number; counts:Record<string,number>; target_counts:Record<string,number>; allowed:boolean; blockers:string[]}
export type ObjectKind = 'warehouse' | 'item'
export type TransferObject = {id:number;title:string}
export type ObjectTransferPlan = {source_id:number;target_id:number;kind:ObjectKind;entity_id:number;ids:Record<string,number[]>;counts:Record<string,number>;allowed:boolean;blockers:string[]}
export type DeletedUser = { id:number; name:string; email:string; deleted_at:string; warehouses:number; stores:number; items:number }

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

class UserProfileModule extends FetchFactory<any> {
  private readonly baseUrl = '/user'

  constructor(fetcher: $Fetch) {
    super(fetcher)
  }

  async list(page?: number, perPage?: number): Promise<PaginatedResponse<UserProfileResponse>> {
    const result = await this.call('GET', this.baseUrl, undefined, {
      params: { ...(page ? { page } : {}), ...(perPage ? { per_page: perPage } : {}) },
    })
    return result as unknown as PaginatedResponse<UserProfileResponse>
  }

  async all(): Promise<UserProfileResponse[]> {
    const result = await this.call('GET', `${this.baseUrl}/all`)
    return (result as any)?.data ?? result
  }

  async get(id: number): Promise<UserProfileResponse> {
    const result = await this.call('GET', `${this.baseUrl}/${id}`)
    const unwrapped = (result as any)?.data ?? result
    return unwrapped as UserProfileResponse
  }

  async create(data: {
    name: string
    email: string
    password: string
  }): Promise<UserProfileResponse> {
    const result = await this.call('POST', this.baseUrl, data)
    const unwrapped = (result as any)?.data ?? result
    return unwrapped as UserProfileResponse
  }

  async update(
    id: number,
    data: { name?: string; email?: string; password?: string; current_password?: string },
  ): Promise<UserProfileResponse> {
    const result = await this.call('PUT', `${this.baseUrl}/${id}`, data)
    const unwrapped = (result as any)?.data ?? result
    return unwrapped as UserProfileResponse
  }

  async updateAvatar(id: number, file: File): Promise<UserProfileResponse> {
    const form = new FormData()
    form.append('file', file)
    const result = await this.call('POST', `${this.baseUrl}/${id}/avatar`, form)
    const unwrapped = (result as any)?.data ?? result
    return unwrapped as UserProfileResponse
  }

  async setBlocked(id:number, blocked:boolean):Promise<UserProfileResponse> {
    const result = await this.call('PUT', `${this.baseUrl}/${id}/blocked`, {blocked})
    return (result as any)?.data ?? result
  }

  async ownershipPreview(id:number):Promise<Record<string,number>> {
    const result = await this.call('GET', `${this.baseUrl}/${id}/ownership-preview`)
    return (result as any).data
  }

  async transferPreview(id:number,target_id:number):Promise<TransferPlan>{
    return await this.call('POST', `${this.baseUrl}/${id}/transfer-preview`, {target_id}) as TransferPlan
  }
  async transfer(id:number,target_id:number,expected:TransferPlan,password:string,reason:string,confirm_revoke:boolean){
    return await this.call('POST', `${this.baseUrl}/${id}/transfer`, {target_id,expected,password,reason,confirm_revoke})
  }
  async transferObjects(id:number,kind:ObjectKind,page:number,q:string,perPage=10):Promise<PaginatedResponse<TransferObject>>{
    return await this.call('GET', `${this.baseUrl}/${id}/transfer-objects`,undefined,{params:{kind,page,q,per_page:perPage}}) as PaginatedResponse<TransferObject>
  }
  async objectTransferPreview(id:number,kind:ObjectKind,entity_id:number,target_id:number):Promise<ObjectTransferPlan>{
    return await this.call('POST', `${this.baseUrl}/${id}/object-transfer-preview`,{kind,entity_id,target_id}) as ObjectTransferPlan
  }
  async objectTransfer(id:number,expected:ObjectTransferPlan,password:string,reason:string){
    const {kind,entity_id,target_id}=expected
    return await this.call('POST', `${this.baseUrl}/${id}/object-transfer`,{kind,entity_id,target_id,expected,password,reason,confirm_revoke:true})
  }
  async recovery():Promise<{data:DeletedUser[];truncated:boolean}> {
    return await this.call('GET', `${this.baseUrl}/recovery`) as any
  }

  async recover(id:number,password:string,reason:string):Promise<UserProfileResponse> {
    const result = await this.call('POST', `${this.baseUrl}/${id}/recover`, {password,reason})
    return (result as any)?.data ?? result
  }

  async delete(id: number): Promise<void> {
    await this.call('DELETE', `${this.baseUrl}/${id}`)
  }
}

export default UserProfileModule
