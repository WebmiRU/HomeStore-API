import FetchFactory from '../factory'
import type { $Fetch } from 'ofetch'
import type { UserBrief } from './code'
import type { DictionaryResponse } from './dictionary'
import type { PropertyGroupResponse } from './propertyGroup'
import type { UnitResponse } from './unit'

/**
 * Типы свойств в том виде, в каком их отдаёт сервер. Набор закрытый:
 * сервер валидирует `type` по этому же списку, и лишнее значение в интерфейсе
 * только сбивало бы с толку.
 */
export const PROPERTY_TYPES = ['string', 'int', 'float', 'bool', 'dictionary'] as const

export type PropertyType = (typeof PROPERTY_TYPES)[number]

/**
 * Подписи типов берутся из i18n; сервер тоже отдаёт type_label, и он
 * переводится на его стороне. Здесь — для тех мест, где подпись нужна до
 * ответа сервера (выбор типа в форме).
 */
/*
 * Ключ подписи типа. У целого и дробного числа ключи свои: когда они были
 * одним ключом, в селекте типа стояли два одинаковых пункта «Число», и
 * выбрать было нельзя — различались только подсказки под полем. Словари api
 * переводят эти подписи так же, поэтому карточка свойства и форма говорят
 * одно и то же.
 */
const TYPE_LABEL_KEYS: Record<PropertyType, string> = {
  string: 'property_types.text',
  int: 'property_types.int',
  float: 'property_types.float',
  bool: 'property_types.bool',
  dictionary: 'property_types.dictionary',
}

export function propertyTypeLabel(type: PropertyType): string {
  const { t } = useI18n()

  return t(TYPE_LABEL_KEYS[type])
}

/** Единица измерения бывает только у числового свойства. */
export function propertyAcceptsUnit(type: PropertyType | '' | null | undefined): boolean {
  return type === 'int' || type === 'float'
}

/** Справочник бывает только у свойства типа «Из справочника». */
export function propertyNeedsDictionary(type: PropertyType | '' | null | undefined): boolean {
  return type === 'dictionary'
}

/** Пометка мягкого удаления: сервер отдаёт её у связанных записей. */
export type DeletedMark = { deleted?: boolean }

export type PropertyUsage = {
  id: number
  item_id: number
  title: string
  deleted: boolean
  raw: string | null
  dictionary_value_id: number | null
  dictionary_title: string | null
  reason?: string
}

export type PropertyCorrection = {
  id: number
  old_raw: string | null
  old_dictionary_value_id: number | null
  old_dictionary_title: string | null
  value: string
}

export type PropertyResponse = {
  usage?: PropertyUsage[]
  id: number
  user_id: number
  user?: UserBrief | null
  title: string
  type: PropertyType
  /** Готовое название типа для показа: сервер отдаёт его вместе со значением. */
  type_label: string
  group_id: number | null
  group?: (PropertyGroupResponse & DeletedMark) | null
  unit_id: number | null
  unit?: (UnitResponse & DeletedMark) | null
  dictionary_id: number | null
  dictionary?: (DictionaryResponse & DeletedMark) | null
  created_at: string
  updated_at: string
}

export type PropertyData = {
  conversion_values?: PropertyCorrection[]
  title?: string
  type?: PropertyType
  group_id?: number | null
  unit_id?: number | null
  dictionary_id?: number | null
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

class PropertyModule extends FetchFactory<any> {
  private readonly baseUrl = '/property'

  constructor(fetcher: $Fetch) {
    super(fetcher)
  }

  async list(page?: number, perPage?: number): Promise<PaginatedResponse<PropertyResponse>> {
    const result = await this.call('GET', this.baseUrl, undefined, {
      params: { ...(page ? { page } : {}), ...(perPage ? { per_page: perPage } : {}) },
    })
    return result as unknown as PaginatedResponse<PropertyResponse>
  }

  async all(): Promise<PropertyResponse[]> {
    const result = await this.call('GET', `${this.baseUrl}/all`)
    return (result as any)?.data ?? result
  }

  async get(id: number): Promise<PropertyResponse> {
    const result = await this.call('GET', `${this.baseUrl}/${id}`)
    return ((result as any)?.data ?? result) as PropertyResponse
  }

  async create(data: PropertyData): Promise<PropertyResponse> {
    const result = await this.call('POST', this.baseUrl, data)
    return ((result as any)?.data ?? result) as PropertyResponse
  }

  async update(id: number, data: PropertyData): Promise<PropertyResponse> {
    const result = await this.call('PUT', `${this.baseUrl}/${id}`, data)
    return ((result as any)?.data ?? result) as PropertyResponse
  }

  async delete(id: number): Promise<void> {
    await this.call('DELETE', `${this.baseUrl}/${id}`)
  }
}

export default PropertyModule

