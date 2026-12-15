<template>
  <div class="items-page">
    <div class="page-header">
      <h3 class="page-title">{{ t('items.list') }}</h3>
      <div class="page-header-actions">
        <MassLabelListButton :item-ids="selectedIds" :store-ids="[]" @done="clearSelection" />
        <NuxtLink to="/item-import" class="btn-add btn-exchange">{{ t('item_packs.import_short') }}</NuxtLink>
        <NuxtLink :to="{path:'/item-export',query:selectedIds.length?{ids:selectedIds.join(',')}:{}}" class="btn-add btn-exchange">{{ t('item_packs.export_short') }}</NuxtLink>
        <!--
          Фильтры свёрнуты, а кнопка живёт рядом с «Добавить».
          --
          Развёрнутая панель занимала 75px над таблицей на каждой странице
          списка, и на ноутбуке выдавала список из десяти строк с кнопками
          пагинации за нижним краем экрана: половина списка и «вперёд/назад» —
          внизу, а отбор — наверху, и прокрутка туда-обратно ради одного
          переключателя. Свернутая панель занимает одну кнопку, а когда
          фильтры заданы, кнопка показывает, что они заданы, и панель
          подсвечивается.
        -->
        <button
          type="button"
          class="btn-add btn-filters"
          :class="{ 'btn-filters--on': filtersOpen || hasActiveFilters }"
          :aria-expanded="filtersOpen"
          @click="filtersOpen = !filtersOpen"
        >
          <img src="/img/icon/funnel.svg" class="btn-filters-icon" alt="" />
          {{ t('items.filters') }}
        </button>
        <NuxtLink to="/items/create" class="btn-add">{{ t('items.add') }}</NuxtLink>
      </div>
    </div>

    <div v-if="filtersOpen" class="filter-bar">
      <!--
        Подсказка про вложенные категории стоит под своим селектом, а не в
        конце панели: у производителя вложенности нет, и рядом с ним такая
        надпись читалась как относящаяся к нему.
      -->
      <label class="filter">
        <span class="filter-label">{{ t('items.category') }}</span>
        <select :value="categoryFilter" class="filter-select" @change="onCategoryChange">
          <option :value="null">{{ t('placeholders.all') }}</option>
          <option v-for="option in categoryOptions" :key="option.id" :value="option.id">
            {{ '—'.repeat(option.depth) }}{{ option.depth > 0 ? ' ' : '' }}{{ option.title }}
          </option>
        </select>
        <span class="filter-hint">{{ t('categories.with_nested') }}</span>
      </label>

      <label class="filter">
        <span class="filter-label">{{ t('items.vendor') }}</span>
        <select :value="vendorFilter" class="filter-select" @change="onVendorChange">
          <option :value="null">{{ t('placeholders.all') }}</option>
          <option v-for="option in vendors" :key="option.id" :value="option.id">
            {{ option.title }}
          </option>
        </select>
      </label>

      <!--
        Хранилище — третий фильтр, рядом с категорией и производителем.
        Вложенности у него нет: у предмета ровно одно хранилище, и отбор «лежит
        здесь» — это и есть вопрос, который фильтр и задаёт.
      -->
      <label class="filter">
        <span class="filter-label">{{ t('items.store') }}</span>
        <select :value="storeFilter" class="filter-select" @change="onStoreChange">
          <option :value="null">{{ t('placeholders.all') }}</option>
          <option v-for="option in storeOptions" :key="option.id" :value="option.id">
            {{ '—'.repeat(option.depth) }}{{ option.depth > 0 ? ' ' : '' }}{{ option.title }}
          </option>
        </select>
      </label>

      <span class="filter-reset-wrap">
        <a
          v-if="categoryFilter || vendorFilter || storeFilter"
          href="#"
          class="filter-reset"
          @click.prevent="resetFilters"
          >{{ t('common.reset') }}</a
        >
      </span>
    </div>

    <div v-if="loading" class="loading">{{ t('common.loading') }}</div>

    <div v-else-if="error" class="error">{{ error }}</div>

    <template v-else>
      <IndexTable size-selectable
        :rows="items"
        :columns="columns"
        :loading="loading"
        :error="error"
        :empty-text="t('items.no_items')"
        :page="meta.current_page || 1"
        :last-page="meta.last_page"
        :open-to="(item) => itemLink(item.payload.id, route.fullPath)"
        :row-key="(item) => item.payload.id"
        @page="goToPage"
      >
        <template #select-all>
          <input
            type="checkbox"
            :checked="allSelected"
            :indeterminate.prop="someSelected && !allSelected"
            @change="toggleAll"
          />
        </template>
        <template #cell-select="{ row: item }">
          <input
            type="checkbox"
            :checked="selected.has(item.payload.id)" :disabled="loading || item.is_owner === false"
            @change="toggleOne(item.payload.id)"
          />
        </template>
        <template #cell-id="{ row: item }">{{ item.payload.id }}</template>
        <template #cell-image="{ row: item }">
          <ItemPhoto :images="item.images" :alt="item.payload.title" :size="48" lightbox />
        </template>
        <template #cell-title="{ row: item }">{{ item.payload.title }}</template>
        <template #cell-vendor="{ row: item }">
          <NuxtLink
            v-if="item.vendor && !item.vendor.deleted"
            :to="objectLink(`/vendors/${item.vendor.id}`, 'vendor_id', item.vendor.id)"
            class="row-link"
          >
            {{ item.vendor.title }}
          </NuxtLink>
          <span v-else-if="item.vendor" class="muted"
            >{{ item.vendor.title }} {{ t('placeholders.deleted') }}</span
          >
          <span v-else class="muted">—</span>
        </template>
        <template #cell-category="{ row: item }">
          <NuxtLink
            v-if="item.category && !item.category.deleted"
            :to="objectLink(`/categories/${item.category.id}`, 'category_id', item.category.id)"
            class="row-link"
          >
            {{ item.category.title }}
          </NuxtLink>
          <span v-else-if="item.category" class="muted"
            >{{ item.category.title }} {{ t('placeholders.deleted') }}</span
          >
          <span v-else class="muted">—</span>
        </template>
        <template #cell-store="{ row: item }">
          <!-- Ссылка на карточку хранилища, как у категории и производителя.
               В цепочке store первым идёт само хранилище, дальше — предки.
               У удалённого ссылки нет: переход вёл бы в 404, поэтому название
               остаётся текстом с пометкой. -->
          <NuxtLink
            v-if="item.store?.[0] && !item.store[0].deleted"
            :to="objectLink(`/stores/${item.store[0].id}`, 'store_id', item.store[0].id)"
            class="row-link"
          >
            {{ item.store[0].title }}
          </NuxtLink>
          <span v-else-if="item.store?.[0]" class="muted"
            >{{ item.store[0].title }} {{ t('placeholders.deleted') }}</span
          >
          <span v-else class="muted">—</span>
        </template>
        <!--
          У расходуемого предмета одного числа мало: «2» ничего не говорит о
          том, сколько на самом деле осталось, — расход идёт по свойствам, и штука
          может быть неполной. Поэтому штуки и запас рядом: «2 шт (1800 мл)».
        -->
        <template #cell-quantity="{ row: item }">
          <template v-if="item.partial && item.partial.length">
            <span class="qty-main"
              >{{ item.payload.quantity ?? '—' }} {{ t('items.pieces_word') }}</span
            >
            <span
              class="qty-partial"
              :title="
                item.partial
                  .map(
                    (p) =>
                      `${p.property_title}: ${formatAmount(p.total)} ${p.unit_full ?? p.unit_short ?? ''}`,
                  )
                  .join('; ')
              "
            >
              ({{
                item.partial
                  .map((p) => `${formatAmount(p.total)} ${p.unit_short ?? ''}`.trim())
                  .join(', ')
              }})
            </span>
          </template>
          <template v-else>{{ item.payload.quantity ?? '—' }}</template>
        </template>
        <template #cell-created_at="{ row: item }">{{
          formatDate(item.payload.created_at)
        }}</template>
        <template #cell-updated_at="{ row: item }">{{
          formatDate(item.payload.updated_at)
        }}</template>
        <template #cell-owner="{ row: item }">
          <span
            v-if="item.payload.user"
            class="owner-name"
            :class="isOwner(item.payload.user) ? 'owner--me' : 'owner--other'"
            >{{ item.payload.user.name }}</span
          >
          <span v-else>—</span>
        </template>
        <template #actions="{ row: item }">
          <LabelListToggler
            :item-id="item.payload.id"
            :in-any-list="itemsInLists.has(item.payload.id)"
            @changed="onTogglerChanged"
          />
          <NuxtLink
            v-if="canEdit(item)"
            :to="itemLink(item.payload.id, route.fullPath)"
            class="action-link action-edit"
            :title="t('common.edit')"
            :aria-label="t('common.edit')"
          >
            <img src="/img/icon/edit.svg" class="action-icon" alt="" />
          </NuxtLink>
          <NuxtLink
            v-else
            :to="itemLink(item.payload.id, route.fullPath)"
            class="action-link action-view"
            :title="t('common.open')"
            :aria-label="t('common.open')"
          >
            <img src="/img/icon/view.svg" class="action-icon" alt="" />
          </NuxtLink>
          <a
            href="#"
            class="action-link action-del"
            :class="{ 'action-del--forbidden': !canDelete(item) }"
            :title="canDelete(item) ? t('common.delete') : t('items.delete_blocked')"
            :aria-label="canDelete(item) ? t('common.delete') : t('items.delete_blocked')"
            @click.prevent="deleteItem(item.payload.id)"
          >
            <img src="/img/icon/delete.svg" class="action-icon" alt="" />
          </a>
        </template>
      </IndexTable>
    </template>
  </div>
</template>

<script setup lang="ts">
import { itemLink } from '~/utils/itemReturn'
import { ref, computed, onMounted, watch } from 'vue'
import { formatAmount } from '~/utils/amount'
import type { ItemResponse } from '~/repository/modules/item'
import type { CategoryResponse } from '~/repository/modules/category'
import type { VendorResponse } from '~/repository/modules/vendor'
import type { StoreResponse } from '~/repository/modules/store'
import type { AccessRight } from '~/repository/modules/access'
import { useCurrentUser } from '~/composables/useCurrentUser'
import { categorySelectOptions } from '~/composables/categorySelectOptions'

const { $api, $notify } = useNuxtApp()
// Настройка «клик по ссылке»: переход на страницу объекта или отбор в списке.
const { options } = useOptions()
const { t } = useI18n()
const singleUserMode = useState<boolean>('single-user-mode', () => false)
const { isOwner } = useCurrentUser()
const route = useRoute()
const router = useRouter()
const { perPage } = usePageSize()

const items = ref<ItemResponse[]>([])
const categories = ref<CategoryResponse[]>([])
const vendors = ref<VendorResponse[]>([])
const stores = ref<StoreResponse[]>([])
const loading = ref(true)
let loadGeneration = 0
let labelsGeneration = 0
const deleting = ref(new Set<number>())
const error = ref<string | null>(null)
const meta = ref<{ current_page: number; last_page: number }>({ current_page: 0, last_page: 0 })
const selected = ref<Set<number>>(new Set())
const itemsInLists = ref<Set<number>>(new Set())

/** Фильтр живёт в адресе: ссылку на «предметы категории» можно переслать. */
const categoryFilter = computed<number | null>(() => {
  const value = Number(route.query.category_id)

  return Number.isFinite(value) && value > 0 ? value : null
})

const categoryOptions = computed(() => categorySelectOptions(categories.value))

/** Фильтр по производителю живёт в адресе — как и фильтр по категории. */
const vendorFilter = computed<number | null>(() => {
  const value = Number(route.query.vendor_id)

  return Number.isFinite(value) && value > 0 ? value : null
})

/** Фильтр по хранилищу живёт в адресе — как и остальные два. */
const storeFilter = computed<number | null>(() => {
  const value = Number(route.query.store_id)

  return Number.isFinite(value) && value > 0 ? value : null
})

/**
 * Хранилища плоским списком с отступом по глубине.
 *
 * Готовый useStoreSelectOptions отдаёт группы по складам — так устроен выбор
 * хранилища в карточке предмета, где сначала выбирают склад, потом ящик. В
 * фильтре складов нет, и группы превратились бы в лишний уровень вложенности.
 */
const storeOptions = computed(() => {
  const byParent = new Map<number | null, StoreResponse[]>()
  for (const store of stores.value) {
    const list = byParent.get(store.parent_id) ?? []
    list.push(store)
    byParent.set(store.parent_id, list)
  }

  const rows: { id: number; title: string; depth: number }[] = []
  const walk = (parentId: number | null, depth: number) => {
    for (const store of (byParent.get(parentId) ?? []).sort((a, b) => a.id - b.id)) {
      rows.push({ id: store.id, title: store.title, depth })
      walk(store.id, depth + 1)
    }
  }
  walk(null, 0)

  return rows
})

/**
 * Панель фильтров свёрнута.
 *
 * Открыта сразу только тогда, когда фильтр уже задан — пришли по ссылке
 * «предметы категории» и должны увидеть, что список отобран, иначе кнопка
 * молчала бы о чужом состоянии.
 */
const filtersOpen = ref(false)

watch(
  [categoryFilter, vendorFilter, storeFilter],
  ([category, vendor, store]) => {
    if (category || vendor || store) filtersOpen.value = true
  },
  { immediate: true },
)

const hasActiveFilters = computed(
  () => !!(categoryFilter.value || vendorFilter.value || storeFilter.value),
)

/**
 * Куда ведёт клик по названию объекта: на его страницу или в фильтр списка.
 *
 * В режиме отбора человек остаётся в списке, а объект попадает в фильтр:
 * посмотреть, что лежит в этом хранилище, не выходя из списка, — обычный
 * вопрос, и уход со страницы его не закрывает. Отбор уходит в адрес по той же
 * причине, что и прочие фильтры: его можно переслать ссылкой, а кнопка «назад»
 * возвращает к прошлому состоянию.
 */
function objectLink(
  to: string,
  filterKey: 'vendor_id' | 'category_id' | 'store_id',
  id: number,
): string {
  if (options.value.link_click !== 'filter') return to

  return `/items?${filterKey}=${id}`
}

const selectable = computed(() => items.value.filter(i => i.is_owner !== false).map(i => i.payload.id))
const selectedIds = computed(() => loading.value ? [] : [...selected.value].filter(id => selectable.value.includes(id)))
const someSelected = computed(() => selected.value.size > 0)
const allSelected = computed(
  () => selectable.value.length > 0 && selectable.value.every(id => selected.value.has(id)),
)
const showOwnerColumn = computed(() => !singleUserMode.value && items.value.some((i) => i.payload.user && i.payload.user.id))

const columns = computed(() => [
  { key: 'id', label: 'ID' },
  // «Фото», а не «Изображение», как в выдаче поиска: колонок здесь больше
  // десяти, и слово из одиннадцати букв отдавало картинке вдвое больше места,
  // чем она занимает, — колонка выходила 94px против 42px самой картинки, а
  // «Название» сжималось.
  { key: 'image', label: t('items.image'), class: 'img-col' },
  { key: 'title', label: t('items.title') },
  { key: 'vendor', label: t('items.vendor') },
  { key: 'category', label: t('items.category') },
  { key: 'store', label: t('items.store') },
  { key: 'quantity', label: t('items.quantity_short') },
  { key: 'created_at', label: t('common.created') },
  { key: 'updated_at', label: t('common.updated') },
  ...(showOwnerColumn.value ? [{ key: 'owner', label: t('common.owner') }] : []),
])

const rightsOf = (item: ItemResponse): AccessRight[] => item.rights ?? []
const canEdit = (item: ItemResponse): boolean => (rightsOf(item).includes('modify') || rightsOf(item).includes('move'))
const canDelete = (item: ItemResponse): boolean => rightsOf(item).includes('delete')

function toggleAll() {
  if (loading.value) return
  if (allSelected.value) {
    selected.value = new Set()
  } else {
    selected.value = new Set(items.value.filter(i => i.is_owner !== false).map((i) => i.payload.id))
  }
}

function toggleOne(id: number) {
  if (loading.value || !items.value.some(i => i.payload.id === id && i.is_owner !== false)) return
  const next = new Set(selected.value)
  if (next.has(id)) {
    next.delete(id)
  } else {
    next.add(id)
  }
  selected.value = next
}

function clearSelection() {
  selected.value = new Set()
  loadLabelListInfo()
}

function onTogglerChanged(e: { itemId?: number; storeId?: number; added: boolean }) {
  if (e.itemId) {
    const next = new Set(itemsInLists.value)
    if (e.added) next.add(e.itemId)
    else next.delete(e.itemId)
    itemsInLists.value = next
  }
}

function formatDate(iso: string): string {
  if (!iso) return ''
  const d = new Date(iso)
  return d.toLocaleString('ru-RU', {
    day: '2-digit',
    month: '2-digit',
    year: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  })
}

async function loadItems(page?: number) {
  const generation = ++loadGeneration
  loading.value = true
  error.value = null
  selected.value = new Set()
  items.value = []
  try {
    const result = await $api.item.list(
      page,
      categoryFilter.value,
      vendorFilter.value,
      storeFilter.value,
      perPage.value,
    )
    if (generation !== loadGeneration) return
    items.value = result.data
    meta.value = {
      current_page: result.meta.current_page,
      last_page: result.meta.last_page,
    }
    selected.value = new Set()
    void loadLabelListInfo()
  } catch (err: any) {
    if (generation === loadGeneration) error.value = formatApiError(err, t('form.load_failed'))
  } finally {
    if (generation === loadGeneration) loading.value = false
  }
}

async function loadLabelListInfo() {
  const generation = ++labelsGeneration
  try {
    const lists = await $api.labelList.all()
    const ids = new Set<number>()
    for (const list of lists) {
      for (const item of list.items ?? []) {
        ids.add(item.payload.id)
      }
    }
    if (generation === labelsGeneration) itemsInLists.value = ids
  } catch {
    // silently ignore — indicator is optional
  }
}

function goToPage(page: number) {
  router.push({ query: { ...route.query, page } })
}

function onCategoryChange(event: Event, value: number | null = null) {
  const raw = value !== null ? value : Number((event.target as HTMLSelectElement).value)
  const query = { ...route.query, page: undefined, category_id: raw > 0 ? raw : undefined }

  router.push({ query })
}

function onVendorChange(event: Event) {
  const raw = Number((event.target as HTMLSelectElement).value)
  const query = { ...route.query, page: undefined, vendor_id: raw > 0 ? raw : undefined }

  router.push({ query })
}

function onStoreChange(event: Event) {
  const raw = Number((event.target as HTMLSelectElement).value)
  const query = { ...route.query, page: undefined, store_id: raw > 0 ? raw : undefined }

  router.push({ query })
}

/** Сброс снимает оба фильтра разом: сбросили категорию — остался производитель. */
function resetFilters() {
  router.push({
    query: { ...route.query, page: undefined, category_id: undefined, vendor_id: undefined, store_id: undefined },
  })
}

async function deleteItem(id: number) {
  const item = items.value.find((i) => i.payload.id === id)
  if (loading.value || !item || !canDelete(item) || deleting.value.has(id)) return
  if (!confirm(t('items.delete_confirm'))) return
  deleting.value.add(id)
  try {
    await $api.item.delete(id)
    $notify.add(t('items.delete_done'), { type: 'success' })
    await loadItems(Number(route.query.page) || 1)
  } catch (err: any) {
    $notify.add(formatApiError(err, t('items.delete_failed')), { type: 'error', timer: 10 })
  } finally {
    deleting.value.delete(id)
  }
}

onMounted(async () => {
  try {
    categories.value = await $api.category.all()
  } catch {
    // Список предметов отфильтровать нечем, но сам он показывается.
  }

  try {
    vendors.value = await $api.vendor.all()
  } catch {
    // Производители нужны только фильтру: без них список всё равно виден.
  }

  try {
    stores.value = await $api.store.list()
  } catch {
    // Хранилища нужны только фильтру — так же, как производители.
  }

  loadItems(Number(route.query.page) || 1)
})

watch(
  () => [route.query.page, route.query.per_page, route.query.category_id, route.query.vendor_id, route.query.store_id],
  () => loadItems(Number(route.query.page) || 1),
  { flush: 'sync' },
)
</script>

<style scoped>
.items-page {
  /* */
}

.page-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 10px;
}

.page-title {
  margin: 0;
  font-size: 18px;
  color: var(--text-secondary);
}

.page-header-actions {
  display: flex;
  align-items: center;
  gap: 8px;
}

/*
 * Панель фильтров: метка, селект и подсказка стоят столбиком внутри одного
 * фильтра, а сами фильтры — в строку.
 *
 * Раньше всё лежало в одну линию, и подсказка про вложенные категории
 * оказывалась между двумя селектами — и читалась как относящаяся ко второму.
 * Столбик вернул её под свой селект, где ей и место.
 */
.filter-bar {
  display: flex;
  align-items: flex-start;
  gap: 12px;
  flex-wrap: wrap;
  margin-bottom: 8px;
}

.filter {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 4px;
}

.filter-label {
  font-size: 13px;
  color: var(--text-muted);
}

.filter-select {
  /* Ширина держится у обоих селектов: в столбике иначе он схлопывается до
     ширины самой длинной подписи, и панель прыгает при выборе. */
  width: 260px;
  max-width: 100%;
  padding: 6px 10px;
  font-size: 14px;
  font-family: inherit;
  background: var(--bg-elevated);
  color: var(--text);
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  outline: none;
}

.filter-select:focus {
  border-color: var(--border-strong);
}

.filter-hint {
  font-size: 12px;
  color: var(--text-dim);
}

.filter-reset {
  color: var(--link);
  text-decoration: none;
  margin-left: 4px;
}

.filter-reset:hover {
  color: var(--link-hover);
  text-decoration: underline;
}

.row-link {
  color: var(--link);
  text-decoration: none;
}

.row-link:hover {
  color: var(--link-hover);
  text-decoration: underline;
}

.muted {
  color: var(--text-faint);
}

/*
 * Остаток у расходуемого предмета — вторая строка под количеством, мельче и
 * приглушённее: главное в колонке число штук, а запас по свойствам его
 * уточняет. Отдельной строкой, а не в скобках в том же: у предмета с двумя
 * расходуемыми свойствами запись в скобках не помещалась в колонку и ломала
 * строку таблицы.
 */
.qty-partial {
  display: block;
  font-size: 12px;
  color: var(--text-faint);
  white-space: nowrap;
}

.btn-add {
  padding: 6px 16px;
  font-size: 14px;
  background: var(--accent-bg);
  color: var(--accent-ink);
  border: 1px solid var(--accent);
  border-radius: 4px;
  text-decoration: none;
  cursor: pointer;
}

.btn-add:hover {
  background: var(--accent-bg);
  color: var(--text);
  box-shadow: inset 0 0 0 1px var(--accent);
}
.btn-exchange:hover, .btn-exchange:focus-visible {
  background: var(--bg-hover);
  color: var(--text);
  border-color: var(--accent);
}

/*
 * Кнопка «Фильтры» — бирюзовая, как воронка у строки категории.
 *
 * Тот же знак фильтра в том же цвете уже стоит в списке категорий, и
 * кнопка, раскрывающая отбор, читалась как чужеродная серая вставка рядом с
 * акцентным «Добавить». Цвет тот же, что и в иконке категории, — иначе
 * пришлось бы красить саму иконку, а она в SVG фиксированная.
 *
 * Акцент «Добавить» не перенимает: он ведёт на новую карточку, а эта
 * кнопка раскрывает панель на этой же странице.
 */
.btn-filters {
  --funnel: #55aaaa;

  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 6px 12px;
  background: transparent;
  color: var(--funnel);
  border-color: color-mix(in srgb, var(--funnel) 45%, var(--bg));
}

.btn-filters:hover {
  background: color-mix(in srgb, var(--funnel) 14%, transparent);
  color: var(--funnel);
}

/*
 * Задан фильтр — кнопка залита. Иначе человек видит короткий отфильтрованный
 * список и не понимает, почему он такой: панель-то свёрнута.
 */
.btn-filters--on {
  background: color-mix(in srgb, var(--funnel) 22%, transparent);
  border-color: var(--funnel);
}

.btn-filters-icon {
  width: 15px;
  height: 15px;
  display: block;
}

.loading,
.error,
.empty {
  padding: 20px;
  color: var(--text-muted);
}

.error {
  color: var(--danger);
  background: var(--danger-bg);
  border-radius: 4px;
}

.actions {
  white-space: nowrap;
}

.action-link {
  color: var(--link);
  text-decoration: none;
  margin-right: 8px;
  font-size: 13px;
  display: inline-flex;
  align-items: center;
  vertical-align: middle;
}

.action-link img.action-icon {
  width: 18px;
  height: 18px;
  display: block;
}

.action-link:hover {
  color: var(--link-hover);
}

.action-del {
  color: var(--danger);
}

.action-del:hover {
  color: var(--danger);
}

.action-view {
  color: var(--link);
}

.action-del--forbidden {
  color: var(--text-faint);
  cursor: not-allowed;
}

.action-del--forbidden:hover {
  color: var(--text-faint);
}

.action-del--forbidden .action-icon {
  filter: grayscale(1);
  opacity: 0.55;
}

@media (max-width: 768px) {
  .page-header {
    flex-wrap: wrap;
    gap: 8px;
  }
}
</style>
