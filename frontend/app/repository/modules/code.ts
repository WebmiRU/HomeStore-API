import FetchFactory from '../factory'
import type { $Fetch } from 'ofetch'
import type { ImageResponse } from './image'
import type { AccessRight } from './access'

export type UserBrief = {
  id: number
  name: string
  email: string
}

export type StorePayload = {
  id: number
  /** Хранилище удалено мягко: у первого элемента цепочки, не у предков. */
  deleted?: boolean
  user_id?: number | null
  user?: UserBrief | null
  title: string
  parent_id: number | null
  created_at: string
  updated_at: string
  images?: ImageResponse[]
}

/**
 * Расходуемое свойство в ответе поиска по коду.
 *
 * Приходит вместе с предметом, потому что строка сканирования строит поля
 * расхода из них сразу: догружать карточку на каждый скан значило бы ждать
 * лишний запрос там, где человек и так торопится.
 */
export type ItemPartialProperty = {
  property_id: number
  property_title?: string | null
  step: number
  is_full_reason: boolean
  sort: number
  /** Норма на одну штуку. */
  norm: number
  /** Сколько осталось внутри текущей штуки. */
  remaining: number
  /** Сколько осталось всего, со всеми целыми штуками. */
  total: number
  /**
   * Сколько можно списать прямо сейчас.
   *
   * Меньше, чем total: пока текущую штуку держит другое отмеченное свойство,
   * расход в неё и упирается, и запасы следующих штук не тронутся.
   */
  available: number
}

export type ItemPayload = {
  id: number
  is_owner?: boolean
  can_move?: boolean
  can_stock?: boolean
  can_replenish?: boolean
  can_writeoff?: boolean
  can_correct?: boolean
  can_return?: boolean
  user_id?: number | null
  user?: UserBrief | null
  title: string
  title_print: string | null
  store_id: number | null
  category_id: number | null
  vendor_id: number | null
  quantity: number | null
  /**
   * Пометка «списывать по коду»: при списании код, по которому сканировали,
   * высвобождается и может быть наклеен на другую вещь.
   */
  release_code_on_writeoff?: boolean
  /**
   * Расход частями по свойствам. Сами свойства и остатки приходят в блоке
   * partial ответа предмета, здесь только признак, что режим включён: по нему
   * строка скана сразу предлагает расход по свойствам, а не количество штук.
   */
  partial_writeoff?: boolean
  /** Расходуемые свойства с остатками; пусто у обычного предмета. */
  partial?: ItemPartialProperty[]
  created_at: string
  updated_at: string
  images?: ImageResponse[]
}

export type CodeMatch = {
  code: string
  user_id: number | null
  user?: UserBrief | null
  type: 'item' | 'store' | null
  payload: ItemPayload | StorePayload | null
}

export type CodeSearchSingle = {
  code: string
  type: 'item' | 'store' | null
  payload: ItemPayload | StorePayload | null
}

export type CodeSearchAmbiguous = {
  code: string
  ambiguous: true
  matches: CodeMatch[]
}

/**
 * Код найден, но не привязан ни к предмету, ни к хранилищу: наклейка из
 * сгенерированного набора, ещё не использованная. Это не ошибка, поэтому
 * сервер отдаёт 200 с отдельным телом, а не 404.
 */
export type CodeSearchBlank = {
  code: string
  blank: true
  label_set?: {
    id: number
    title: string
  } | null
}

export type CodeSearchResponse = CodeSearchSingle | CodeSearchAmbiguous | CodeSearchBlank

/**
 * Возрастная корзина для выбора удаляемого. days = 0 — без ограничения
 * по возрасту. Список приходит с сервера: набор порогов влияет на то,
 * что страница вообще предложит удалить, и не должен расходиться с бэком.
 */
export type OrphanAgeBucket = {
  days: number
  label: string
  count: number
}

export type OrphanedCodesSummary = {
  total: number
  oldest: string | null
  newest: string | null
  buckets: OrphanAgeBucket[]
}

export type OrphanedCodesPreview = {
  blob: Blob
  /** Сколько кодов попало в выборку. */
  total: number
  /** Сколько из них реально отрисовано (может быть меньше при обрезке). */
  rendered: number
}

/**
 * Код, по которым предметов больше одного.
 *
 * Коллизии законны (один штрихкод на несколько экземпляров), поэтому это не
 * ошибка, а повод разобраться: при сканировании такого кода предмет придётся
 * выбирать.
 */
export type CodeConflict = {
  code: string
  items: Array<{ id: number; title: string }>
}

export type CodeConflictsPage = {
  data: CodeConflict[]
  meta: {
    current_page: number
    per_page: number
    total: number
    last_page: number
  }
}

export type FulltextSearchResult = {
  type: 'item' | 'store'
  rank: number
  sim: number
  payload: {
    id: number
    title: string
    title_print: string | null
    store_id?: number | null
    parent_id?: number | null
    created_at: string
    updated_at: string
    rights?: AccessRight[]
    is_owner?: boolean
    can_edit?: boolean
    can_move?: boolean
    can_delete?: boolean
    can_stock?: boolean
    can_replenish?: boolean
    can_writeoff?: boolean
    can_correct?: boolean
    can_return?: boolean
    images?: ImageResponse[]
    code?: string | null
  }
}

export type FavoriteState = { favorite: boolean; sort_order: number }

class CodeModule extends FetchFactory<CodeSearchResponse> {
  private readonly baseUrl = '/code'

  constructor(fetcher: $Fetch) {
    super(fetcher)
  }

  async search(q: string): Promise<CodeSearchResponse> {
    const result = await this.call('GET', `${this.baseUrl}/search`, undefined, {
      params: { q },
    })
    // Laravel JsonResource оборачивает ответ в ключ 'data'
    if (result && typeof result === 'object' && 'data' in result) {
      return (result as { data: CodeSearchResponse }).data
    }
    return result as CodeSearchResponse
  }

  async favorites(): Promise<FulltextSearchResult[]> {
    const result = await this.call('GET', '/favorites')
    return (result as unknown as { data: FulltextSearchResult[] }).data
  }

  async favorite(id: number): Promise<FavoriteState> {
    const result = await this.call('GET', `/favorites/${id}`)
    return (result as unknown as { data: FavoriteState }).data
  }

  async setFavorite(id: number, data: FavoriteState): Promise<FavoriteState> {
    const result = await this.call('PUT', `/favorites/${id}`, data)
    return (result as unknown as { data: FavoriteState }).data
  }

  async fulltextSearch(q: string): Promise<FulltextSearchResult[]> {
    const result = await this.call('GET', '/search', undefined, {
      params: { q },
    })
    if (result && typeof result === 'object' && 'data' in result) {
      return (result as { data: FulltextSearchResult[] }).data
    }
    return []
  }

  /**
   * Коды, по которым предметов больше одного, — коллизии. Страница нужна,
   * чтобы найти и починить дубли, не сканируя каждый код руками.
   */
  async regenerateConflicts(code?:string):Promise<{regenerated:number;items:number;groups:number}>{
    return await this.call('POST',`${this.baseUrl}/conflicts/regenerate`,{confirm:true,...(code?{code}:{})}) as unknown as {regenerated:number;items:number;groups:number}
  }

  async conflicts(page?: number, perPage?: number): Promise<CodeConflictsPage> {
    const result = await this.call('GET', `${this.baseUrl}/conflicts`, undefined, {
      params: { ...(page ? { page } : {}), ...(perPage ? { per_page: perPage } : {}) },
    })
    return (
      (result as unknown as CodeConflictsPage) ?? {
        data: [],
        meta: { current_page: 1, per_page: 10, total: 0, last_page: 1 },
      }
    )
  }

  /** Сводка по кодам, потерявшим связь с набором этикеток. */
  async orphanedCodes(): Promise<OrphanedCodesSummary> {
    const result = await this.call('GET', `${this.baseUrl}/orphans`)
    return (
      (result as unknown as OrphanedCodesSummary) ?? {
        total: 0,
        oldest: null,
        newest: null,
        buckets: [],
      }
    )
  }

  /**
   * PDF с кодами, которые удалит deleteOrphanedCodes с тем же фильтром.
   * Нужен, чтобы увидеть, что именно удаляется, и сверить с бумагой.
   */
  async orphanedCodesPreview(days: number): Promise<OrphanedCodesPreview> {
    let total = 0
    let rendered = 0

    const blob = await this.call('GET', `${this.baseUrl}/orphans/preview`, undefined, {
      params: { older_than_days: days },
      responseType: 'blob',
      onResponse({ response }) {
        total = Number(response.headers.get('x-codes-total') ?? 0)
        rendered = Number(response.headers.get('x-codes-rendered') ?? 0)
      },
    })

    return { blob: blob as unknown as Blob, total, rendered }
  }

  /** Массовое удаление осиротевших кодов; возвращает количество удалённых. */
  async deleteOrphanedCodes(days: number): Promise<number> {
    const result = await this.call('DELETE', `${this.baseUrl}/orphans`, undefined, {
      params: { older_than_days: days },
    })
    return Number((result as unknown as { deleted?: number })?.deleted ?? 0)
  }
}

export default CodeModule
