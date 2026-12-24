<template>
  <div class="create-page">
    <h3 class="page-title">{{ t('items.create_title') }}</h3>

    <TabBar :tabs="tabs" class="create-tabs" />

    <div v-if="loading" class="loading">{{ t('form.loading') }}</div>
    <div v-else-if="loadError" class="error">{{ loadError }}</div>

    <form v-else @submit.prevent="save" class="create-form">
      <section v-if="activeTab === 'main'" class="tab-section">
        <label class="field">
          <span class="field-label">{{ t('form.title') }}</span>
          <input v-model="form.title" type="text" class="field-input" maxlength="500" required />
        </label>

        <label class="field">
          <span class="field-label">{{ t('form.title_print') }}</span>
          <input v-model="form.title_print" type="text" class="field-input" maxlength="500" />
        </label>

        <label class="field">
          <span class="field-label">{{ t('form.vendor') }}</span>
          <select v-model="form.vendor_id" class="field-select" :disabled="!catalogAllowed || catalogBusy">
            <option :value="null">{{ t('placeholders.none') }}</option>
            <option v-for="option in vendorOptions" :key="option.id" :value="option.id">
              {{ option.title }}
            </option>
          </select>
          <span class="field-hint">{{ t('items.vendor_hint') }}</span>
        </label>

        <div class="field">
          <StorageSearchSelect v-model="form.store_id" :label="t('form.store')" :options="storageOptions" compact @update:model-value="refreshCatalog" />
          <span class="field-hint">{{ t('items.own_storage_hint') }}</span>
          <span v-if="!catalogAllowed" class="field-hint">{{ t('access_rights.catalog_unavailable') }}</span>
        </div>

        <label class="field">
          <span class="field-label">{{ t('form.category') }}</span>
          <select v-model="form.category_id" class="field-select" :disabled="!catalogAllowed || catalogBusy" @change="onCategoryChange">
            <option :value="null">{{ t('placeholders.none') }}</option>
            <option v-for="option in categoryOptions" :key="option.id" :value="option.id">
              {{ '—'.repeat(option.depth) }}{{ option.depth > 0 ? ' ' : '' }}{{ option.title }}
            </option>
          </select>
          <span class="field-hint">{{ t('items.category_hint') }}</span>
        </label>

        <div class="field">
          <span class="field-label">{{ t('items.codes') }}</span>
          <p v-if="copyFrom" class="field-hint">{{ t('codes.copy_fresh_hint') }}</p>
          <ItemCodesEditor
            v-model="codes"
            v-model:release-code-on-writeoff="releaseCodeOnWriteoff"
            :release-blocked="partialProperties.length > 0"
          />
        </div>

        <label class="field">
          <span class="field-label">{{ t('form.quantity') }}</span>
          <!--
            Количество помеченного предмета — это число его кодов, и сервер
            считает его сам после сохранения. Поле остаётся видимым, но
            не редактируется: выставленное руками число разошлось бы с
            наклейками, и списание пошло бы не по тем единицам.
          -->
          <input
            v-model="quantityInput"
            type="number"
            class="field-input"
            step="1"
            :placeholder="t('items.quantity_placeholder')"
            :readonly="releaseCodeOnWriteoff || partialProperties.length > 0"
          />
          <span v-if="releaseCodeOnWriteoff" class="field-hint">
            {{ t('items.quantity_by_codes_hint') }}
          </span>
        </label>
      </section>

      <section v-if="activeTab === 'properties'" class="tab-section">
        <div v-if="propertiesLoading" class="loading">{{ t('form.loading') }}</div>
        <ItemPropertiesEditor
          v-else
          v-model="properties"
          :defaultProperties="categoryProperties"
          :availableProperties="allProperties"
          :dictionaries="dictionaries"
          :resetKey="propertiesKey"
          :readonly="!catalogAllowed || catalogBusy"
        />

        <!--
          Настройка расхода — под значениями свойств: расходуется именно то, что
          введено выше, и без этих значений настраивать нечего. Создаваемый
          предмет ещё не сохранён, поэтому список строится из полей ввода, а не
          из ответа сервера.
        -->
        <div v-if="!propertiesLoading" class="field partial-block">
          <span class="field-label">{{ t('items.partial_title') }}</span>
          <ItemPartialWriteoffEditor
            v-model="partialProperties"
            :properties="partialCandidates"
            :blocked="releaseCodeOnWriteoff"
            :readonly="!catalogAllowed || catalogBusy"
          />
        </div>
      </section>

      <!--
        Фото грузятся до сохранения: предмета ещё нет, привязать к нему не
        к чему. Файлы уходят на диск без привязки, а при создании их id
        перечисляются вместе с остальной формой — сервер привяжет их в той же
        транзакции, так что предмет не останется без части фотографий из-за
        ошибки на середине.
      -->
      <section v-if="activeTab === 'images'" class="tab-section">
        <ImagesTable v-model="images" entity="item" />
      </section>

      <section v-if="activeTab === 'files'" class="tab-section">
        <label v-if="copyFrom" class="field">
          <span>
            <input v-model="copyAttachments" type="checkbox" :disabled="saving" />
            {{ t('files.copy_source') }}
          </span>
        </label>
        <div class="field">
          <label class="field-label">{{ t('files.add') }}
            <input type="file" multiple :disabled="saving" @change="pickFiles" />
          </label>
          <p class="field-hint">{{ t('files.create_limit') }}</p>
          <div class="file-draft-drop" @dragover.prevent @drop.prevent="dropFiles">{{ t('files.drop') }}</div>
          <div v-for="(file, index) in pendingFiles" :key="index" class="file-draft-row">
            <span>{{ file.name }} ({{ (file.size / 1048576).toFixed(2) }} MiB)</span>
            <button type="button" class="btn-reset-code" :disabled="saving" @click="pendingFiles.splice(index, 1)">{{ t('common.delete') }}</button>
          </div>
          <p v-if="fileDraftError" role="alert" class="error">{{ fileDraftError }}</p>
        </div>
      </section>

      <section v-if="activeTab === 'labels'" class="tab-section">
        <LabelMembership kind="item" v-model="labelListIds" :readonly="sharedTarget" :disabled="saving" />
      </section>
      <div class="form-actions">
        <button type="submit" class="btn-save" :disabled="saving || catalogBusy">{{ t('form.save') }}</button>
        <button type="button" @click="saveAndCopy" class="btn-save-copy" :disabled="saving || catalogBusy">{{
          t('form.save_and_clone')
        }}</button>
        <NuxtLink to="/items" class="btn-cancel">{{ t('form.cancel') }}</NuxtLink>
      </div>
    </form>
  </div>
</template>

<script setup lang="ts">
import { ref, reactive, computed, onMounted, watch } from 'vue'
import type { CatalogChoices } from '~/repository/modules/access'
import type { StoreResponse } from '~/repository/modules/store'
import type { CategoryResponse } from '~/repository/modules/category'
import type { VendorResponse } from '~/repository/modules/vendor'
import type { DictionaryResponse } from '~/repository/modules/dictionary'
import type { PropertyResponse } from '~/repository/modules/property'
import type { ItemPropertyInput, ItemPartialPropertyInput } from '~/repository/modules/item'
import type { ImageResponse } from '~/repository/modules/image'
import { storagePaths, storageEmptyOption, type StorageSearchOption } from '~/utils/storageSearchOptions'
import { useStoreSelectOptions, type StoreSelectGroup } from '~/composables/storeSelectOptions'
import { categorySelectOptions } from '~/composables/categorySelectOptions'
import { vendorSelectOptions } from '~/composables/vendorSelectOptions'
import { useCodeConflictNotice } from '~/composables/useCodeConflictNotice'

const { $api, $notify } = useNuxtApp()
const { t } = useI18n()
const { notifyLabelQueues } = useLabelQueueNotice()
const { notifyCodeConflicts } = useCodeConflictNotice()
const router = useRouter()
const route = useRoute()

// A new saved copy must remount the form instead of keeping the preceding
// form's code buffer (Nuxt otherwise reuses the same /items/create page).
definePageMeta({ key: route => route.path + ':' + String(route.query.copy_from ?? '') + ':' + String(route.query.code ?? '') })
const scannedCode = typeof route.query.code === 'string' ? route.query.code : ''
const copyTitle = typeof route.query.copy_title === 'string' ? route.query.copy_title : ''
const copyTitlePrint =
  typeof route.query.copy_title_print === 'string' ? route.query.copy_title_print : ''
const copyStoreId = copyIdParam(route.query.copy_store_id)
/**
 * Число из параметра ссылки либо null.
 *
 * Отдельная функция, потому что Number('') даёт 0, а не «пусто»: ссылка
 * «создать копию» у предмета без поставщика и категории передаёт эти параметры
 * пустыми строками, и 0 уходил на сервер как id — с ответом «category_id не
 * найдена», из-за чего копия предмета вообще не сохранялась.
 */
function copyIdParam(raw: unknown): number | null {
  if (typeof raw !== 'string') return null
  const trimmed = raw.trim()

  if (trimmed === '') return null

  const value = Number(trimmed)

  return Number.isFinite(value) && value > 0 ? value : null
}

const copyVendorId = copyIdParam(route.query.copy_vendor_id)
const copyQuantity = typeof route.query.copy_quantity === 'string' ? route.query.copy_quantity : ''
// Копия предмета наследует категорию и заполненные ею свойства: иначе
// после «создать копию» пришлось бы вбивать всё заново.
const copyCategoryId = copyIdParam(route.query.copy_category_id)
const copyProperties = parseCopiedProperties(route.query.copy_properties)
const copyPartialProperties = parseCopiedPartialProperties(route.query.copy_partial_properties)
// Copies never inherit barcode values, including old bookmarked copy URLs.
const copyCodes: string[] = route.query.copy_from || route.query.copy_codes || route.query.copy_code
  ? ['']
  : scannedCode ? [scannedCode] : ['']

/** Настройки расхода из ссылки «создать копию». */
function parseCopiedPartialProperties(raw: unknown): ItemPartialPropertyInput[] {
  if (typeof raw !== 'string' || raw === '') return []

  try {
    const parsed = JSON.parse(raw)

    return Array.isArray(parsed) ? (parsed as ItemPartialPropertyInput[]) : []
  } catch {
    return []
  }
}

function parseCopiedProperties(raw: unknown): ItemPropertyInput[] {
  if (typeof raw !== 'string' || raw === '') return []

  try {
    const parsed = JSON.parse(raw)

    return Array.isArray(parsed) ? (parsed as ItemPropertyInput[]) : []
  } catch {
    // Ссылка могла прийти обрезанной — начинаем с пустых значений.
    return []
  }
}

const tabs = computed(() => [
  { key: 'main', label: t('items.main_tab') },
  { key: 'properties', label: t('form.properties_tab') },
  { key: 'images', label: t('images.title') },
  { key: 'files', label: t('files.title') },
  { key: 'labels', label: t('label_lists.membership_tab') },
])

// TabBar живёт на query, поэтому и здесь вкладка берётся из адреса, а не из
// локального состояния: иначе переход по табу не совпал бы с содержимым.
const activeTab = computed(() => {
  const q = route.query.tab
  if (typeof q === 'string' && tabs.value.some((t) => t.key === q)) {
    return q
  }
  return 'main'
})

const loading = ref(true)
const loadError = ref<string | null>(null)
const saving = ref(false)

/** Фото, загруженные до создания: ждут id предмета, чтобы быть привязанными. */
const images = ref<ImageResponse[]>([])
const labelListIds = ref<number[]>([])
const copyFrom = typeof route.query.copy_from === 'string' ? Number(route.query.copy_from) : null
const copyAttachments = ref(true)
const pendingFiles = ref<File[]>([])
const fileDraftError = ref('')
function addFiles(files: File[]) {
  if (saving.value) return
  fileDraftError.value = ''
  const rejected: string[] = []
  for (const file of files) {
    const total = pendingFiles.value.reduce((sum, f) => sum + f.size, 0)
    if (!file.size || file.size > 20 * 1024 * 1024 || total + file.size > 64 * 1024 * 1024 || pendingFiles.value.length >= 32) {
      rejected.push(file.name)
      continue
    }
    pendingFiles.value.push(file)
  }
  if (rejected.length) fileDraftError.value = t('files.create_limit') + ': ' + rejected.join(', ')
}
function pickFiles(event: Event) {
  const input = event.target as HTMLInputElement
  addFiles(Array.from(input.files || []))
  input.value = ''
}
function dropFiles(event: DragEvent) {
  addFiles(Array.from(event.dataTransfer?.files || []))
}

const form = reactive({
  title: copyTitle,
  title_print: copyTitlePrint,
  store_id: copyStoreId,
  vendor_id: copyVendorId,
  category_id: copyCategoryId,
})

/**
 * Коды приходят из трёх источников, и все три равноправны: скан на главной
 * открывает эту форму уже с кодом в ?code=, «создать копию» передаёт коды
 * оригинала, а дальше список пополняется кнопками.
 *
 * Строка в списке всегда есть, даже когда пустая: пустое поле нужно, чтобы
 * было куда прицелиться сканером, а на сервер пустые строки не уходят.
 */
const codes = ref<string[]>(copyCodes)

/**
 * Пометка «списывать по коду»: сервер хранит её у предмета, отдельным полем.
 *
 * По умолчанию выключена, и это осознанно. Пометка меняет смысл списания —
 * вместо «сколько угодно единиц» получается «ровно одна единица и один код на
 * каждую», — и включённая по умолчанию галочка вводила бы в заблуждение
 * невнимательных: человек поставил бы её, не читая, и потом удивлялся бы,
 * почему списание идёт не так. Включать её нужно осознанно, прочитав подсказку.
 */
const releaseCodeOnWriteoff = ref(false)

const quantityInput = ref(copyQuantity)

/**
 * Количество помеченного предмета — это число его кодов.
 *
 * Пересчёт идёт на лету, при каждой правке списка кодов, а не после
 * сохранения: иначе человек видел бы напротив своих кодов чужое число и
 * удивлялся, откуда оно взялось, только после сохранения. Сервер при
 * сохранении считает так же — здесь то же самое число нужно, чтобы форма
 * показывала то, что будет записано.
 */
watch(
  [codes, releaseCodeOnWriteoff],
  () => {
    if (!releaseCodeOnWriteoff.value) {
      return
    }

    // Пустые строки кодом не считаются: строки в списке бывают, и последняя
    // из них всегда пустая под следующий код.
    //
    // Ноль кодов — это ноль, а не пустое поле: пустое количество в интерфейсе
    // значит «единичный экземпляр», то есть ровно одна штука, и предмет без
    // кодов выглядел бы сразу непустым. Написать сюда надо именно 0.
    const count = codes.value.filter((code) => code.trim() !== '').length

    quantityInput.value = String(count)
  },
  { immediate: true },
)

const storeGroups = computed<StoreSelectGroup[]>(() => useStoreSelectOptions(stores.value))

const storageOptions = computed<StorageSearchOption[]>(() => {
  const paths = storagePaths(stores.value)
  const options: StorageSearchOption[] = []
  options.push(storageEmptyOption(t('placeholders.none')))
  for (const group of storeGroups.value) {
    for (const opt of group.options) {
      options.push({
        id: opt.id,
        title: (opt.own ? '● ' : '○ ') + opt.title,
        path: paths.get(opt.id) ?? group.label + ' / ' + opt.title,
        display: (opt.own ? '● ' : '○ ') + (paths.get(opt.id) ?? group.label + ' / ' + opt.title),
      })
    }
  }
  return options
})

const stores = ref<StoreResponse[]>([])
const categories = ref<CategoryResponse[]>([])
const vendors = ref<VendorResponse[]>([])
const dictionaries = ref<DictionaryResponse[]>([])
const allProperties = ref<PropertyResponse[]>([])
const ownCatalog = ref<CatalogChoices>({ categories: [], vendors: [], properties: [], dictionaries: [] })
const targetStore = computed(() => stores.value.find(s => s.id === form.store_id))
const sharedTarget = computed(() => targetStore.value?.is_owner === false)
const catalogAllowed = computed(() => !sharedTarget.value || targetStore.value?.can_catalog === true)
const catalogBusy = ref(false)
let catalogRequest = 0

/** Свойства, которые редактор расхода может предложить: заполненные и числовые. */
/**
 * Настройки расхода частями: какие свойства и с каким шагом.
 *
 * Объявлено до списка кандидатов и наблюдателей: они читают partialProperties
 * сразу при создании компонента, а `const` в этом месте ещё не инициализирован,
 * и страница падала с «Cannot access 'partialProperties' before initialization».
 */
const partialProperties = ref<ItemPartialPropertyInput[]>(copyPartialProperties)

const partialCandidates = computed(() => {
  const byId = new Map(allProperties.value.map((property) => [property.id, property]))

  return properties.value.map((entry) => {
    const property = byId.get(entry.property_id)
    const value = entry.values
      .map((item) => item.value)
      .find((item) => item !== null && item !== undefined && String(item).trim() !== '')

    return {
      property_id: entry.property_id,
      title: property?.title ?? String(entry.property_id),
      type: property?.type ?? 'text',
      value: value ?? null,
    }
  })
})

const categoryOptions = computed(() => categorySelectOptions(categories.value))

const vendorOptions = computed(() => vendorSelectOptions(vendors.value))

const properties = ref<ItemPropertyInput[]>(copyProperties)

const categoryProperties = ref<PropertyResponse[]>([])
const propertiesLoading = ref(false)
/** Редактор перечитывает значения только при смене ключа — так его не затирает собственная выдача. */
const propertiesKey = ref('')

async function load() {
  loading.value = true
  loadError.value = null
  try {
    if (copyFrom && Number.isSafeInteger(copyFrom) && copyFrom > 0) {
      const original = await $api.item.get(copyFrom)
      images.value = (original.images ?? []).map(image => ({ ...image }))
      labelListIds.value = original.is_owner === false ? [] : (await $api.labelList.choices('item', copyFrom)).filter(row => row.selected).map(row => row.id)
    }
    const [list, all, dicts, props, vendorList] = await Promise.all([
      $api.store.list(),
      $api.category.all(),
      $api.dictionary.all(),
      $api.property.all(),
      $api.vendor.all(),
    ])
    stores.value = list
    ownCatalog.value = { categories: all, vendors: vendorList, dictionaries: dicts, properties: props }
    await refreshCatalog()
  } catch (err: any) {
    loadError.value = err?.data?.error || err?.message || String(err)
  } finally {
    loading.value = false
  }
}

async function refreshCatalog() {
  const request = ++catalogRequest
  catalogBusy.value = true
  try {
    const data = sharedTarget.value
      ? (catalogAllowed.value && targetStore.value ? await $api.access.catalog(targetStore.value.id) : { categories: [], vendors: [], properties: [], dictionaries: [] })
      : ownCatalog.value
    if (request !== catalogRequest) return
    categories.value = data.categories
    vendors.value = data.vendors
    allProperties.value = data.properties
    dictionaries.value = data.dictionaries
    const before = JSON.stringify([form.category_id, form.vendor_id, properties.value, partialProperties.value])
    if (!data.categories.some(c => c.id === form.category_id)) form.category_id = null
    if (!data.vendors.some(v => v.id === form.vendor_id)) form.vendor_id = null
    const valid = new Set(data.properties.map(p => p.id))
    properties.value = properties.value.filter(p => valid.has(p.property_id))
    partialProperties.value = partialProperties.value.filter(p => valid.has(p.property_id))
    if (before !== JSON.stringify([form.category_id, form.vendor_id, properties.value, partialProperties.value])) {
      $notify.add(t('access_rights.catalog_reset'), { type: 'warning' })
    }
    await loadProperties(form.category_id)
    propertiesKey.value = `catalog-${request}`
  } catch (err: any) {
    if (request === catalogRequest) {
      loadError.value = formatApiError(err, t('categories.properties_load_failed'))
    }
  } finally {
    if (request === catalogRequest) catalogBusy.value = false
  }
}

async function loadProperties(categoryId: number | null) {
  propertiesLoading.value = true
  try {
    categoryProperties.value = categoryId === null || sharedTarget.value ? [] : await $api.category.properties(categoryId)
    propertiesKey.value = String(categoryId)
  } catch (err: any) {
    categoryProperties.value = []
    $notify.add(formatApiError(err, t('categories.properties_load_failed')), {
      type: 'error',
      timer: 10,
    })
  } finally {
    propertiesLoading.value = false
  }
}

/**
 * Смена категории меняет только набор по умолчанию: то, что пользователь
 * добавил и заполнил руками, остаётся — набор по умолчанию ничего не запрещает.
 */
async function onCategoryChange() {
  await loadProperties(form.category_id)
}

/** Пустые строки на сервер не уходят: он сам придумает код, если не пришлют ни одного. */
function filledCodes(): string[] {
  return codes.value.map((c) => c.trim()).filter((c) => c !== '')
}

function itemPayload() {
  return {
    title: form.title,
    title_print: form.title_print || null,
    store_id: form.store_id,
    category_id: form.category_id,
    vendor_id: form.vendor_id,
    codes: filledCodes(),
    // При одном коде высвобождать нечего, и сервер всё равно не станет
    // ничего освобождать: помечаем явно, чтобы в базе не лежала пометка,
    // которая ничего не значит.
    release_code_on_writeoff: releaseCodeOnWriteoff.value && filledCodes().length > 1,
    quantity: String(quantityInput.value).trim() === '' ? null : Number(quantityInput.value),
    properties: properties.value,
    partial_properties: partialProperties.value,
    images: imagesPayload(),
    ...(copyAttachments.value && copyFrom && Number.isSafeInteger(copyFrom) && copyFrom > 0 ? { copy_files_from: copyFrom } : {}),
    ...(!sharedTarget.value && labelListIds.value.length ? { label_list_ids: labelListIds.value } : {}),
  }
}

/**
 * Фото для отправки: сортировка по весу и без лишних полей.
 *
 * Порядок задаётся перестановкой в списке, а сервер расставляет веса заново по
 * порядку перечисления — поэтому сортируем здесь.
 */
function imagesPayload(): { id: number; alt?: string | null }[] {
  return [...images.value]
    .sort((a, b) => (a.weight ?? 0) - (b.weight ?? 0))
    .map((img) => ({ id: img.id, alt: img.alt ?? null }))
}

async function save() {
  if (saving.value || catalogBusy.value) return
  saving.value = true
  try {
    const created = await $api.item.create(itemPayload(), pendingFiles.value)
    $notify.add(t('form.created', { title: t('items.one') }), { type: 'success' })
    if (!sharedTarget.value) await notifyLabelQueues(labelListIds.value)
    // Коллизии по кодам предупреждаем до перехода: после перехода на карточку
    // уведомление ещё висит, а если человек уйдёт дальше — предупреждение о
    // совпадении кода уже не увидит.
    notifyCodeConflicts(created)
    router.push(`/items/${created.payload.id}`)
  } catch (err: any) {
    $notify.add(formatApiError(err, t('form.create_failed')), { type: 'error', timer: 10 })
  } finally {
    saving.value = false
  }
}

async function saveAndCopy() {
  if (saving.value || catalogBusy.value) return
  saving.value = true
  try {
    const created = await $api.item.create(itemPayload(), pendingFiles.value)
    $notify.add(t('form.created', { title: t('items.one') }), { type: 'success' })
    if (!sharedTarget.value) await notifyLabelQueues(labelListIds.value)
    notifyCodeConflicts(created)
    // The newly mounted form starts empty; the backend assigns a fresh UUID.
    await router.push({
      path: '/items/create',
      query: {
        copy_from: created.payload.id,
        copy_title: form.title,
        copy_title_print: form.title_print,
        copy_store_id: form.store_id,
        copy_category_id: form.category_id,
        copy_vendor_id: form.vendor_id,
        copy_quantity: quantityInput.value,
        copy_properties: JSON.stringify(properties.value),
        copy_partial_properties: JSON.stringify(partialProperties.value),
      },
    })
  } catch (err: any) {
    $notify.add(formatApiError(err, t('form.create_failed')), { type: 'error', timer: 10 })
  } finally {
    saving.value = false
  }
}

onMounted(load)
</script>

<style scoped>
.file-draft-drop{padding:18px;border:1px dashed currentColor;border-radius:8px;text-align:center}
.file-draft-row{display:flex;align-items:center;justify-content:space-between;gap:12px;overflow-wrap:anywhere;padding:6px 0}
.page-title {
  margin: 0 0 20px;
  font-size: 18px;
  color: var(--text-secondary);
}

.create-tabs {
  margin: 14px 0 20px;
}

/*
 * Отступ блока настроек расхода от значений свойств: это отдельная настройка
 * предмета, а не ещё одно поле в том же списке.
 */
.partial-block {
  margin-top: 20px;
  padding-top: 16px;
  border-top: 1px solid var(--border);
}

.loading,
.error {
  color: var(--text-muted);
  padding: 12px 0;
}

.error {
  color: var(--danger);
}

.create-form {
  width: 100%;
}

.tab-section {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.field {
  display: block;
  margin-bottom: 14px;
}

.tab-section .field {
  margin-bottom: 0;
}

.field-label {
  display: block;
  font-size: 13px;
  color: var(--text-muted);
  margin-bottom: 4px;
}

.field-input {
  width: 100%;
  padding: 8px 10px;
  font-size: 15px;
  font-family: inherit;
  background: var(--bg-elevated);
  color: var(--text);
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  outline: none;
  box-sizing: border-box;
}

.field-input:focus,
.field-select:focus {
  border-color: var(--border-strong);
}

.field-select {
  width: 100%;
  padding: 8px 10px;
  font-size: 15px;
  font-family: inherit;
  background: var(--bg-elevated);
  color: var(--text);
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  outline: none;
  box-sizing: border-box;
}

.field-hint {
  display: block;
  font-size: 12px;
  color: var(--text-dim);
  margin-top: 4px;
}

.form-actions {
  display: flex;
  gap: 10px;
  margin-top: 6px;
}

.btn-save {
  padding: 8px 24px;
  font-size: 14px;
  font-family: inherit;
  background: var(--accent-bg);
  color: var(--accent-ink);
  border: 1px solid var(--accent);
  border-radius: 4px;
  cursor: pointer;
}

.btn-save:disabled,
.btn-save-copy:disabled {
  opacity: 0.5;
  cursor: default;
}

/*
 * Кнопка действия «создать копию» — вторая по значимости, поэтому она спокойная,
 * а не акцентная: главная кнопка рядом («Сохранить») должна оставаться
 * единственной яркой.
 *
 * Раньше здесь стоял синий фон вместе с акцентным текстом и акцентной рамкой —
 * на сиреневой теме получался сиреневый текст на синем, кнопка не читалась.
 */
.btn-save-copy {
  padding: 8px 24px;
  font-size: 14px;
  font-family: inherit;
  color: var(--text);
  background: var(--bg-elevated);
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  cursor: pointer;
}

.btn-save-copy:hover:not(:disabled) {
  color: var(--text);
  background: var(--bg-hover);
  border-color: var(--accent);
}

.btn-cancel {
  padding: 8px 16px;
  font-size: 14px;
  color: var(--text-muted);
  text-decoration: none;
  border: 1px dashed var(--border-strong);
  border-radius: 4px;
  display: inline-flex;
  align-items: center;
}

.btn-cancel:hover {
  color: var(--text);
  background: var(--bg-hover);
  border-style: solid;
}

@media (max-width: 768px) {
  .form-actions {
    flex-wrap: wrap;
  }
}
</style>
