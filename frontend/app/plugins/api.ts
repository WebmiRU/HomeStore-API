import { $fetch } from 'ofetch'
import type { FetchOptions } from 'ofetch'
import { invalidateLocationCache } from '~/composables/useLocationChain'
import AccessModule from '~/repository/modules/access'
import AuditLogModule from '~/repository/modules/auditLog'
import AuthModule from '~/repository/modules/auth'
import CategoryModule from '~/repository/modules/category'
import CodeModule from '~/repository/modules/code'
import DictionaryModule from '~/repository/modules/dictionary'
import ImageModule from '~/repository/modules/image'
import ItemModule from '~/repository/modules/item'
import ItemFileModule from '~/repository/modules/itemFile'
import LabelListModule from '~/repository/modules/labelList'
import LabelPresetModule from '~/repository/modules/labelPreset'
import VendorModule from '~/repository/modules/vendor'
import OperationModule from '~/repository/modules/operation'
import OptionModule from '~/repository/modules/option'
import PropertyGroupModule from '~/repository/modules/propertyGroup'
import PropertyModule from '~/repository/modules/property'
import StockOperationModule from '~/repository/modules/stockOperation'
import TrashModule from '~/repository/modules/trash'
import StoreModule from '~/repository/modules/store'
import UnitModule from '~/repository/modules/unit'
import UserProfileModule from '~/repository/modules/userProfile'
import WarehouseModule from '~/repository/modules/warehouse'

interface IApiInstance {
  access: AccessModule
  auditLog: AuditLogModule
  auth: AuthModule
  category: CategoryModule
  code: CodeModule
  dictionary: DictionaryModule
  item: ItemModule
  itemFile: ItemFileModule
  image: ImageModule
  labelList: LabelListModule
  labelPreset: LabelPresetModule
  vendor: VendorModule
  operation: OperationModule
  option: OptionModule
  property: PropertyModule
  propertyGroup: PropertyGroupModule
  stockOperation: StockOperationModule
  store: StoreModule
  trash: TrashModule
  unit: UnitModule
  userProfile: UserProfileModule
  warehouse: WarehouseModule
}

export default defineNuxtPlugin(() => {
  // Ответы сервера (сообщения об ошибках, валидация) приходят на том же
  // языке, на котором читается интерфейс: заголовок Accept-Language.
  const { locale } = useI18n()

  // В dev-режиме запросы идут через Nuxt server proxy (/api/...),
  // в production — напрямую к API (если настроен reverse proxy на том же домене)
  const apiBaseUrl = '/api'

  const isLoginRequest = (url?: string) => Boolean(url && url.endsWith('/login'))

  const fetchOptions: FetchOptions = {
    baseURL: apiBaseUrl,
    onRequest({ options, request }) {
      const headers = new Headers(options.headers)
      headers.set('Accept-Language', locale.value)
      options.headers = headers

      if (isLoginRequest(String(request)) || !import.meta.client) return
      const token = localStorage.getItem('home-store-token')
      if (token) headers.set('Authorization', `Bearer ${token}`)
    },
    onResponseError({ response, request, options }) {
      if (import.meta.client && (response.status === 403 || response.status === 404) && !['GET','HEAD'].includes(String(options.method ?? 'GET').toUpperCase())) {
        invalidateLocationCache()
        window.dispatchEvent(new Event('homestore-access-denied'))
      }
      if (!import.meta.client || !response || response.status !== 401) {
        return
      }
      if (isLoginRequest(String(request))) return
      // An old request can finish after a different account has logged in
      // (including from another browser tab). Never revoke the new session
      // because the old request returned 401.
      const sent = new Headers(options.headers).get('Authorization')
      const current = localStorage.getItem('home-store-token')
      if (sent !== (current ? `Bearer ${current}` : null)) return
      invalidateLocationCache()
      localStorage.removeItem('home-store-token')
      localStorage.removeItem('home-store-user-id')
      if (window.location.pathname !== '/login') {
        navigateTo('/login')
      }
    },
  }

  const apiFetcher = $fetch.create(fetchOptions)

  const modules: IApiInstance = {
    access: new AccessModule(apiFetcher),
    auditLog: new AuditLogModule(apiFetcher),
    auth: new AuthModule(apiFetcher),
    category: new CategoryModule(apiFetcher),
    code: new CodeModule(apiFetcher),
    dictionary: new DictionaryModule(apiFetcher),
    item: new ItemModule(apiFetcher),
    itemFile: new ItemFileModule(apiFetcher),
    image: new ImageModule(apiFetcher),
    labelList: new LabelListModule(apiFetcher),
    labelPreset: new LabelPresetModule(apiFetcher),
    vendor: new VendorModule(apiFetcher),
    operation: new OperationModule(apiFetcher),
    option: new OptionModule(apiFetcher),
    property: new PropertyModule(apiFetcher),
    propertyGroup: new PropertyGroupModule(apiFetcher),
    stockOperation: new StockOperationModule(apiFetcher),
    trash: new TrashModule(apiFetcher),
    store: new StoreModule(apiFetcher),
    unit: new UnitModule(apiFetcher),
    userProfile: new UserProfileModule(apiFetcher),
    warehouse: new WarehouseModule(apiFetcher),
  }

  return {
    provide: {
      api: modules,
    },
  }
})
