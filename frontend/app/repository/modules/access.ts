import FetchFactory from '../factory'
import type { $Fetch } from 'ofetch'
import type { UserBrief } from '~/composables/useCurrentUser'
import type { CategoryResponse } from './category'
import type { VendorResponse } from './vendor'
import type { PropertyResponse } from './property'
import type { DictionaryResponse } from './dictionary'
export type CatalogChoices = { categories: CategoryResponse[]; vendors: VendorResponse[]; properties: PropertyResponse[]; dictionaries: DictionaryResponse[] }

export type AccessRight = 'view' | 'create'  | 'delete' | 'modify' | 'move' | 'catalog' | 'replenish' | 'writeoff' | 'correct' | 'return' | 'restore' | 'labels' | 'manage_access'
export const STOCK_RIGHTS = ['replenish','writeoff','correct','return'] as const
export const ACCESS_PRESETS: Record<'observer'|'keeper'|'editor'|'manager', AccessRight[]> = {
  observer: ['view'],
  keeper: ['view','replenish','writeoff','move'],
  editor: ['view','create','modify','catalog'],
  manager: ['view','create','modify','move','catalog','delete','restore','labels',...STOCK_RIGHTS],
}

export type AccessGrantResponse = {
  id: number
  parent_grant_id?: number | null
  entity_type: string
  entity_id: number | null
  warehouse: { id: number; title: string } | null
  user: UserBrief | null
  rights: AccessRight[]
  created_at: string
  updated_at: string
}

export type IncomingGrant = {
  id:number
  parent_grant_id?:number|null
  warehouse:{id:number;title:string}
  owner:{id:number;name:string}
  rights:AccessRight[]
  created_at:string
  updated_at:string
}

export type AccessHistoryRow={id:number;action:string;grant_id:string|number|null;owner:string|null;actor:string|null;warehouse:string|null;recipient:string|null;rights:AccessRight[]|null;reason:string|null;created_at:string}
export type AccessHistoryPage={data:AccessHistoryRow[];meta:{current_page:number;last_page:number;total:number}}

class AccessModule extends FetchFactory<any> {
  private readonly baseUrl = '/access'

  constructor(fetcher: $Fetch) {
    super(fetcher)
  }

  async list(): Promise<AccessGrantResponse[]> {
    const result = await this.call('GET', this.baseUrl)
    return (result as any)?.data ?? result
  }

  async history(page:number,perPage=10):Promise<AccessHistoryPage>{
    return await this.call('GET',`${this.baseUrl}/history`,undefined,{params:{page,per_page:perPage}}) as AccessHistoryPage
  }
  async delegated():Promise<AccessGrantResponse[]> {
    const result=await this.call('GET',`${this.baseUrl}/delegated`)
    return (result as any)?.data ?? result
  }
  async delegate(parent:number,user_id:number,rights:AccessRight[]){
    return await this.call('POST',`${this.baseUrl}/delegate/${parent}`,{user_id,rights})
  }
  async revokeDelegated(id:number){
    await this.call('DELETE',`${this.baseUrl}/delegate/${id}`)
  }
  async incoming(): Promise<IncomingGrant[]> {
    const result = await this.call('GET', `${this.baseUrl}/incoming`)
    return (result as any)?.data ?? result
  }

  async catalog(storeId: number): Promise<CatalogChoices> {
    const result = await this.call('GET', `${this.baseUrl}/catalog/${storeId}`)
    return ((result as any)?.data ?? result) as CatalogChoices
  }

  async forWarehouse(warehouseId: number): Promise<AccessGrantResponse[]> {
    const result = await this.call('GET', `${this.baseUrl}/warehouse/${warehouseId}`)
    return (result as any)?.data ?? result
  }

  async create(data: {
    warehouse_id: number
    user_id: number
    rights: AccessRight[]
  }): Promise<AccessGrantResponse> {
    const result = await this.call('POST', this.baseUrl, data)
    const unwrapped = (result as any)?.data ?? result
    return unwrapped as AccessGrantResponse
  }

  async update(id: number, data: { rights: AccessRight[] }): Promise<AccessGrantResponse> {
    const result = await this.call('PUT', `${this.baseUrl}/${id}`, data)
    const unwrapped = (result as any)?.data ?? result
    return unwrapped as AccessGrantResponse
  }

  async delete(id: number): Promise<void> {
    await this.call('DELETE', `${this.baseUrl}/${id}`)
  }
}

export default AccessModule
