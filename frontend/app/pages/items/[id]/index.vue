<template>
  <div class="edit-page">
    <div class="item-page-header">
      <h3 class="page-title">
        <span class="edit-prefix">{{ t('items.edit_prefix') }}</span>
        <span class="item-page-name">{{ form.title || itemEntity?.payload?.title || (loading ? t('form.loading') : '#' + id) }}</span>
      </h3>
      <NuxtLink v-if="false" :to="returnTo" replace class="btn-return" :aria-disabled="saving || deleting" @click="guardReturn">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m12 19-7-7 7-7M5 12h14"/></svg>
        {{ t('items.return') }}
      </NuxtLink>
    </div>

    <div v-if="loading" class="loading">{{ t('form.loading') }}</div>
    <div v-else-if="loadError" class="error">{{ loadError }}</div>

    <template v-else>
      <TabBar :tabs="tabs" replace-history class="edit-tabs" />

      <!--
      Обе формы — поверх всего, а не внутри вкладки: диалог смены нормы
      приходит с вкладки свойств, а вкладка основных параметров в этот момент
      не отрисована, и модалка внутри неё просто не появилась бы.
    -->
      <ItemCorrectionDialog
        :item="correctionOpen ? itemEntity : null"
        @close="correctionOpen = false"
        @applied="onCorrected"
      />

      <ItemNormChangeDialog
        v-if="normDialogOpen"
        :rows="normChangeRows"
        @cancel="normDialogOpen = false"
        @apply="applyNormDecision"
      />

      <form @submit.prevent="save()" class="edit-form" :inert="saving || deleting">
        <section v-if="activeTab === 'main'" class="tab-section">
          <label class="field">
            <span class="field-label">{{ t('form.title') }}</span>
            <input
              v-model="form.title"
              type="text"
              class="field-input"
              maxlength="500"
              required
              :readonly="!canEdit"
            />
          </label>

          <label class="field">
            <span class="field-label">{{ t('form.title_print') }}</span>
            <input
              v-model="form.title_print"
              type="text"
              class="field-input"
              maxlength="500"
              :readonly="!canEdit"
            />
          </label>

          <label class="field">
            <span class="field-label">{{ t('form.vendor') }}</span>
            <select v-model="form.vendor_id" class="field-select" :disabled="!canEditRefs">
              <option :value="null">{{ t('placeholders.none') }}</option>
              <option v-if="deletedVendor" :value="deletedVendor.id" disabled>
                {{ deletedVendor.label }}
              </option>
              <option v-for="option in vendorOptions" :key="option.id" :value="option.id">
                {{ option.title }}
              </option>
            </select>
            <span class="field-hint">{{ t('items.vendor_hint') }}</span>
          </label>

          <div class="field">
            <StorageSearchSelect v-model="form.store_id" :label="t('form.store')" :options="storageOptions" compact :disabled="!canMove" />
            <span class="field-hint">{{ t('items.own_storage_hint') }}</span>
          </div>

          <label class="field">
            <span class="field-label">{{ t('form.category') }}</span>
            <select
              v-model="form.category_id"
              class="field-select"
              :disabled="!canEditRefs"
              @change="onCategoryChange"
            >
              <option :value="null">{{ t('placeholders.none') }}</option>
              <option v-if="deletedCategory" :value="deletedCategory.id" disabled>
                {{ deletedCategory.label }}
              </option>
              <option v-for="option in categoryOptions" :key="option.id" :value="option.id">
                {{ '—'.repeat(option.depth) }}{{ option.depth > 0 ? ' ' : '' }}{{ option.title }}
              </option>
            </select>
            <span class="field-hint">{{ t('items.category_hint') }}</span>
          </label>

          <div class="field">
            <span class="field-label">{{ t('items.codes') }}</span>
            <ItemCodesEditor
              v-model="codes"
              v-model:release-code-on-writeoff="releaseCodeOnWriteoff"
              :release-blocked="partialEnabled"
              :hide-release-toggle="!fullEdit"
              :readonly="!canEditCodes"
            />
            <button
              v-if="codesChanged && canEditCodes"
              type="button"
              class="btn-reset-code"
              @click="resetCodes"
              >{{ t('common.reset') }}</button
            >
          </div>

          <label class="field">
            <span class="field-label">{{ t('form.quantity') }}</span>
            <!--
              У предмета, который живёт по кодам, количество равно числу его
              кодов: сервер считает его сам. Поле оставлено видимым, но не
              редактируемым — иначе человек выставил бы число, противоречащее
              наклейкам, и списание пошло бы не по тем единицам.
            -->
            <!--
              Кнопка корректировки — в группе с полем, справа от него, а не
              отдельной строкой под формой. Отдельной строкой она отрывалась от
              того, к чему относится, съедала высоту и из-за себя вытягивала
              страницу на лишний скролл.
            -->
            <div class="quantity-row">
              <input
                v-model="quantityInput"
                type="number"
                class="field-input quantity-row__control"
                step="1"
                :placeholder="t('items.quantity_placeholder')"
                :readonly="!fullEdit || releaseCodeOnWriteoff || partialEnabled"
              />
              <!--
                У предмета, который живёт по кодам, кнопки нет: количество равно
                числу наклеек, и поправить его можно только кодом. Показывать
                кнопку значило бы предлагать действие, которое сервер всё равно
                перезапишет.
              -->
              <button
                v-if="canCorrect && !releaseCodeOnWriteoff"
                type="button"
                class="quantity-row__btn"
                :title="t('correction.title')"
                @click="correctionOpen = true"
              >
                {{ t('correction.title') }}
              </button>
            </div>
            <span v-if="releaseCodeOnWriteoff" class="field-hint">
              {{ t('items.quantity_by_codes_hint') }}
            </span>
            <span v-else-if="partialEnabled" class="field-hint">
              {{ t('items.quantity_by_partial_hint') }}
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
            :readonly="!canEditProps"
          />

          <!--
            Настройка расхода живёт под значениями свойств, а не рядом с
            кодами: расходуется именно то, что только что заполнено выше, и
            без этих значений настраивать нечего.
          -->
          <div v-if="!propertiesLoading" class="field partial-block">
            <span class="field-label">{{ t('items.partial_title') }}</span>
            <ItemPartialWriteoffEditor
              v-model="partialProperties"
              :properties="partialCandidates"
              :readonly="!canEditNorms"
              :blocked="releaseCodeOnWriteoff"
            />
          </div>
        </section>

        <section v-if="activeTab === 'images'" class="tab-section">
          <ImagesTable
            v-model="images"
            entity="item"
            :entity-id="Number(id)"
            :readonly="!canEdit"
          />
        </section>

        <section v-if="activeTab === 'balance'" class="tab-section">
          <EntityBalanceChart entity-type="item" :entity-id="Number(id)" />
        </section>

        <section v-if="activeTab === 'movements'" class="tab-section">
          <ItemMovementsList :item-id="Number(id)" />
        </section>

        <section v-if="activeTab === 'files'" class="tab-section">
          <ItemFiles :key="Number(id)" :item-id="Number(id)" :readonly="!canEdit" />
        </section>

        <section v-if="activeTab === 'labels'" class="tab-section">
          <LabelMembership kind="item" :target="Number(id)" :readonly="itemEntity?.is_owner === false" :disabled="saving" />
        </section>

        <section v-if="activeTab === 'favorites'" class="tab-section">
          <ItemFavorite :key="Number(id)" :item-id="Number(id)" />
        </section>

        <section v-if="activeTab === 'stats'" class="tab-section">
          <EntityAuditStats
            entity-type="item"
            :entity-id="Number(id)"
            :partial="itemEntity?.partial ?? []"
          />
        </section>

        <div class="form-actions">
          <button v-if="activeTab !== 'labels' && activeTab !== 'files' && activeTab !== 'favorites'" type="submit" class="btn-save" :disabled="saving || (!canEdit && !canMove)">{{
            t('form.save')
          }}</button>
          <NuxtLink
            v-if="canEdit"
            :to="{
              path: '/items/create',
              query: {
                copy_from: Number(id),
                copy_title: form.title,
                copy_title_print: form.title_print,
                copy_store_id: form.store_id,
                copy_category_id: form.category_id,
                copy_vendor_id: form.vendor_id,
                copy_quantity: quantityInput,
                copy_properties: JSON.stringify(properties),
                // Без .value: в шаблоне ссылка на ref уже развёрнута, и
                // «partialProperties.value» здесь давал undefined — параметр
                // молча пропадал из ссылки «создать копию».
                copy_partial_properties: JSON.stringify(partialProperties),
              },
            }"
            class="btn-copy"
            >{{ t('form.clone') }}</NuxtLink
          >
          <NuxtLink v-if="itemEntity?.is_owner !== false" :to="{path:'/item-export',query:{ids:String(id)}}" class="btn-copy">{{t('item_packs.export')}}</NuxtLink>
          <NuxtLink :to="returnTo" replace class="btn-cancel" @click="guardReturn">{{ t('form.cancel') }}</NuxtLink>
          <button v-if="itemEntity?.rights?.includes('delete')" type="button" class="btn-delete-item" :disabled="saving || deleting" @click="deleteCurrentItem"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="3 6 5 6 21 6" /><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6m3 0V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2m-6 4v7m4-7v7" /></svg> {{ t('common.delete') }}</button>
        </div>
      </form>
    </template>
  </div>
</template>

<script setup lang="ts">
import { ref, reactive, computed, onMounted, watch } from 'vue'
import type { ItemPayload } from '~/repository/modules/code'
import type {
  ItemResponse,
  ItemPropertyInput,
  ItemPartialPropertyInput,
} from '~/repository/modules/item'
import type { ImageResponse } from '~/repository/modules/image'
import type { StoreResponse } from '~/repository/modules/store'
import type { CategoryResponse } from '~/repository/modules/category'
import type { VendorResponse } from '~/repository/modules/vendor'
import type { DictionaryResponse } from '~/repository/modules/dictionary'
import type { PropertyResponse } from '~/repository/modules/property'
import { storagePaths, storageEmptyOption, type StorageSearchOption } from '~/utils/storageSearchOptions'
import { useStoreSelectOptions, type StoreSelectGroup } from '~/composables/storeSelectOptions'
import { categorySelectOptions } from '~/composables/categorySelectOptions'
import { deletedOption } from '~/composables/deletedOption'
import { vendorSelectOptions } from '~/composables/vendorSelectOptions'
import { useCodeConflictNotice } from '~/composables/useCodeConflictNotice'
import { ITEM_RETURN_QUERY, ITEM_RETURN_FALLBACK, safeItemReturn } from '~/utils/itemReturn'

const { $api, $notify } = useNuxtApp()
const { t } = useI18n()
const { notifyCodeConflicts } = useCodeConflictNotice()
const route = useRoute()
const router = useRouter()
const returnTo = computed(() => {
  const origin = safeItemReturn(route.query[ITEM_RETURN_QUERY], route.path)
  if (!origin) return ITEM_RETURN_FALLBACK
  try {
    return router.resolve(origin).matched.length ? origin : ITEM_RETURN_FALLBACK
  } catch {
    return ITEM_RETURN_FALLBACK
  }
})

const id = route.params.id as string

const loading = ref(true)
const loadError = ref<string | null>(null)
const saving = ref(false)
const deleting = ref(false)
function guardReturn(event: MouseEvent) {
  if (saving.value || deleting.value) event.preventDefault()
}
async function deleteCurrentItem(){
  if(saving.value||deleting.value||!itemEntity.value?.rights?.includes('delete')||!window.confirm(t('items.delete_confirm')))return
  deleting.value=true
  try{await $api.item.delete(Number(id));$notify.add(t('items.delete_done'),{type:'success'});await navigateTo(returnTo.value, { replace: true })}catch(err){$notify.add(formatApiError(err,t('items.delete_failed')),{type:'error',timer:10})}finally{deleting.value=false}
}
const quantityInput = ref('')
const images = ref<ImageResponse[]>([])
const itemEntity = ref<ItemResponse | null>(null)

const canEdit = computed(() => itemEntity.value?.rights?.includes('modify') ?? false)
const canMove = computed(() => itemEntity.value?.rights?.includes('move') ?? false)
const fullEdit = computed(() => canEdit.value && itemEntity.value?.is_owner !== false)
const canCorrect = computed(() => itemEntity.value?.can_correct ?? (itemEntity.value?.is_owner !== false && fullEdit.value))
const canEditRefs = computed(() => fullEdit.value || (canEdit.value && itemEntity.value?.can_catalog === true))
const canEditProps = computed(() => canEditRefs.value && (fullEdit.value || !itemEntity.value?.payload?.partial_writeoff || canCorrect.value))
const canEditNorms = computed(() => fullEdit.value || (canEditRefs.value && canCorrect.value))
const canEditCodes = computed(() => canEdit.value && (fullEdit.value || !itemEntity.value?.payload?.release_code_on_writeoff || canCorrect.value))

const tabs = computed(() => [
  { key: 'main', label: t('items.main_tab') },
  { key: 'properties', label: t('form.properties_tab') },
  { key: 'images', label: t('items.images_tab') },
  { key: 'files', label: t('files.title') },
  { key: 'labels', label: t('label_lists.membership_tab') },
  { key: 'favorites', label: t('favorites.title') },
  { key: 'balance', label: t('form.balance_tab') },
  { key: 'movements', label: t('form.movements_tab') },
  { key: 'stats', label: t('items.stats_tab') },
])

const activeTab = computed(() => {
  const q = route.query.tab
  if (typeof q === 'string' && tabs.value.some((t) => t.key === q)) {
    return q
  }
  return 'main'
})

const stores = ref<StoreResponse[]>([])
const categories = ref<CategoryResponse[]>([])
const vendors = ref<VendorResponse[]>([])
const dictionaries = ref<DictionaryResponse[]>([])
const allProperties = ref<PropertyResponse[]>([])

const storeGroups = computed<StoreSelectGroup[]>(() =>
  useStoreSelectOptions(
    fullEdit.value || !itemEntity.value ? stores.value : stores.value.filter(s => s.user_id === itemEntity.value?.payload?.user_id).map(s => ({ ...s, can_create: s.can_move ?? false })),
    itemEntity.value?.payload?.store_id ?? null,
  ),
)

const categoryOptions = computed(() => categorySelectOptions(categories.value))

const vendorOptions = computed(() => vendorSelectOptions(vendors.value))

// Позиция «текущее значение удалено» для каждого селекта: значение задано,
// но родителя в списке уже нет, и без неё форма врала бы, что поле пустое.
const deletedVendor = computed(() =>
  deletedOption(vendorOptions.value, form.vendor_id, itemEntity.value?.vendor),
)

const deletedCategory = computed(() =>
  deletedOption(categoryOptions.value, form.category_id, itemEntity.value?.category),
)

const deletedStore = computed(() => {
  const chain = itemEntity.value?.store ?? []

  return deletedOption(
    storeGroups.value.flatMap((group) => group.options),
    form.store_id,
    chain[0],
  )
})

const storageOptions = computed<StorageSearchOption[]>(() => {
  const paths = storagePaths(stores.value)
  const options: StorageSearchOption[] = []
  if (fullEdit.value) options.push(storageEmptyOption(t('placeholders.none')))
  if (deletedStore.value) options.push({ id: deletedStore.value.id, title: deletedStore.value.label, path: deletedStore.value.label, disabled: true })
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

const form = reactive({
  title: '',
  title_print: '',
  store_id: null as number | null,
  category_id: null as number | null,
  vendor_id: null as number | null,
})

const codes = ref<string[]>([''])
/** Коды как их отдал сервер: по ним считается «изменились» и работает «Сброс». */
const originalCodes = ref<string[]>([''])

/**
 * Пометка «списывать по коду». Отдельное поле, а не часть codes: сервер
 * хранит её у предмета, и она не имеет отношения к списку кодов — у codes
 * и общий сброс, и общая копирование.
 */
const releaseCodeOnWriteoff = ref(false)

/** Открыта ли форма корректировки остатка. */
const correctionOpen = ref(false)

/** Диалог смены нормы и решение, принятое по нему. */
const normDialogOpen = ref(false)
const normChangeRows = ref<
  {
    property_id: number
    title: string
    from: number
    to: number
    current: number
    unit: string | null
  }[]
>([])

/**
 * После корректировки перечитываем предмет.
 *
 * Количество и остатки свойств считает сервер, и в форме они неправлены
 * (у расходуемого поле количества вообще не редактируется) — значит, без
 * перечитывания человек увидел бы прежний остаток и решил, что правка не
 * сработала.
 */
async function onCorrected(): Promise<void> {
  try {
    const item = await $api.item.get(Number(id))
    const previous = itemEntity.value
    if (!previous) return
    // A correction refreshes the balance, not the baseline of unsaved
    // metadata edits. Keep the original code snapshot if the user edited it.
    const retainCodes = codesChanged.value
    if (!retainCodes && (item.payload.release_code_on_writeoff ?? false) === originalReleaseCodeOnWriteoff.value) {
      codes.value = (item.codes ?? []).length ? [...item.codes!] : ['']
      originalCodes.value = [...codes.value]
    }
    itemEntity.value = {
      ...previous,
      payload: { ...previous.payload, quantity: item.payload.quantity },
      codes: retainCodes ? previous.codes : (item.payload.release_code_on_writeoff ?? false) === originalReleaseCodeOnWriteoff.value ? item.codes : previous.codes,
    }
    quantityInput.value = item.payload.quantity != null ? String(item.payload.quantity) : ''
  } catch (err: any) {
    $notify.add(formatApiError(err, t('form.load_failed')), { type: 'error', timer: 10 })
  }
}
/** Пометка как её отдал сервер: к ней возвращает «Сброс». */
const originalReleaseCodeOnWriteoff = ref(false)

/**
 * Количество помеченного предмета — это число его кодов, и пересчёт идёт на
 * лету, при каждой правке списка кодов, а не после сохранения: иначе рядом с
 * кодами стояло бы чужое число, и человек узнал бы правильное лишь после
 * сохранения.
 *
 * Сервер при сохранении считает так же — это число нужно, чтобы форма
 * показывала то, что будет записано, а не то, что было при открытии.
 */
watch([codes, releaseCodeOnWriteoff], () => {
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
})

const properties = ref<ItemPropertyInput[]>([])
const categoryProperties = ref<PropertyResponse[]>([])

/**
 * Свойства, которые редактор расхода может предложить: заполненные значения с
 * их типами и названиями.
 *
 * Список полей ввода для этого не годится: он меняется на каждый символ и не
 * знает типов, а редактору нужно знать, какое свойство числовое и каким оно
 * заполнено — по этому и предлагается расход.
 */
const partialCandidates = computed(() => {
  const byId = new Map(allProperties.value.map((property) => [property.id, property]))

  return properties.value.map((entry) => {
    const property = byId.get(entry.property_id)
    // Числовой тип нужен для отсева: свойство без него в списке расхода было бы
    // ошибкой, потому что расходнуть «да/нет» или значение из справочника нельзя.
    const type = property?.type ?? 'text'
    // Берётся первое непустое значение: у свойства их может быть несколько, а
    // нормой списания служит то, что человек видит в поле.
    const value = entry.values
      .map((item) => item.value)
      .find((item) => item !== null && item !== undefined && String(item).trim() !== '')

    return {
      property_id: entry.property_id,
      title: property?.title ?? String(entry.property_id),
      type,
      value: value ?? null,
    }
  })
})

/** Настройки расхода частями: какие свойства и с каким шагом. */
const partialProperties = ref<ItemPartialPropertyInput[]>([])

/** Включено ли частичное списание — есть хоть одно расходуемое свойство. */
const partialEnabled = computed(() => partialProperties.value.length > 0)

/**
 * Два режима списания взаимоисключающи, и выключает включающий.
 *
 * Там единица — код, здесь — запас свойства. При обоих включённых количество
 * уменьшалось бы двумя несовместимыми способами, и прав выяснилось бы только
 * в журнале. Молча снимать нельзя: человек должен знать, что режим сменился,
 * поэтому ему показывается объяснение.
 */
const propertiesLoading = ref(false)
let propertiesGeneration = 0
const propertiesKey = ref('')

/**
 * «Сброс» показывается только когда есть что сбрасывать.
 *
 * Пустая строка в списке — это не изменение: такая строка означает
 * «придумай код», а не «удали мой». Иначе кнопка вылезла бы сразу после
 * открытия карточки и путала с пустым полем, в которое просто прицеливаются
 * сканером.
 */
const codesChanged = computed(
  () =>
    normalizedCodes(codes.value) !== normalizedCodes(originalCodes.value) ||
    releaseCodeOnWriteoff.value !== originalReleaseCodeOnWriteoff.value,
)

function normalizedCodes(list: string[]): string {
  // Разделитель нужен, чтобы «ab» + «c» и «a» + «bc» не сравнились как
  // равные: без него это один и тот же ключ от двух разных списков.
  return JSON.stringify(list.map(c => c.trim()).filter(c => c !== ''))
}

/** Коды, которые действительно поедут на сервер: без пустых строк. */
function filledCodes(): string[] {
  return codes.value.map((c) => c.trim()).filter((c) => c !== '')
}

function resetCodes() {
  codes.value = [...originalCodes.value]
  releaseCodeOnWriteoff.value = originalReleaseCodeOnWriteoff.value
}

/** Приводит ответ сервера к виду, который принимает редактор. */
function toPropertyInputs(rows: ItemResponse['properties']): ItemPropertyInput[] {
  const byProperty = new Map<number, ItemPropertyInput>()

  for (const row of rows ?? []) {
    const entry = byProperty.get(row.property_id) ?? { property_id: row.property_id, values: [] }
    entry.values.push(
      row.dictionary_value_id !== null
        ? { value: null, dictionary_value_id: row.dictionary_value_id }
        : { value: row.value, dictionary_value_id: null },
    )
    byProperty.set(row.property_id, entry)
  }

  return [...byProperty.values()]
}

async function loadProperties(categoryId: number | null) {
  const generation = ++propertiesGeneration
  propertiesLoading.value = true
  categoryProperties.value = []
  try {
    const result = categoryId === null || itemEntity.value?.is_owner === false ? [] : await $api.category.properties(categoryId)
    if (generation !== propertiesGeneration) return
    categoryProperties.value = result
    propertiesKey.value = String(categoryId)
  } catch (err: any) {
    if (generation !== propertiesGeneration) return
    categoryProperties.value = []
    $notify.add(formatApiError(err, t('categories.properties_load_failed')), {
      type: 'error',
      timer: 10,
    })
  } finally {
    if (generation === propertiesGeneration) propertiesLoading.value = false
  }
}

/**
 * Смена категории меняет только набор по умолчанию. Заведённые вручную
 * свойства и их значения остаются: набор по умолчанию — подсказка, а не
 * ограничение, и стирать из-за него руками введённое незачем.
 */
async function onCategoryChange() {
  await loadProperties(form.category_id)
}

async function load() {
  loading.value = true
  loadError.value = null
  try {
    const [item, list, all, dicts, props, vendorList] = await Promise.all([
      $api.item.get(Number(id)),
      $api.store.list(),
      $api.category.all(),
      $api.dictionary.all(),
      $api.property.all(),
      $api.vendor.all(),
    ])

    stores.value = list
    categories.value = all
    vendors.value = vendorList
    dictionaries.value = dicts
    allProperties.value = props
    itemEntity.value = item
    if (item.is_owner === false) {
      const shared = item.can_catalog && item.payload.store_id != null
        ? await $api.access.catalog(item.payload.store_id)
        : { categories: [], vendors: [], properties: [], dictionaries: [] }
      categories.value = shared.categories
      vendors.value = shared.vendors
      dictionaries.value = shared.dictionaries
      allProperties.value = shared.properties
    }
    form.title = item.payload.title
    form.title_print = item.payload.title_print ?? ''
    form.store_id = item.payload.store_id
    form.category_id = item.payload.category_id
    form.vendor_id = item.payload.vendor_id ?? null
    codes.value = (item.codes ?? []).length > 0 ? [...item.codes!] : ['']
    originalCodes.value = [...codes.value]
    releaseCodeOnWriteoff.value = item.payload.release_code_on_writeoff ?? false
    originalReleaseCodeOnWriteoff.value = releaseCodeOnWriteoff.value
    quantityInput.value = item.payload.quantity != null ? String(item.payload.quantity) : ''
    images.value = item.images ?? []
    properties.value = toPropertyInputs(item.properties)
    partialProperties.value = (item.partial ?? []).map((row) => ({
      property_id: row.property_id,
      step: row.step,
      is_full_reason: row.is_full_reason,
      sort: row.sort,
    }))
    await loadProperties(form.category_id)
  } catch (err: any) {
    loadError.value = err?.data?.error || err?.message || String(err)
  } finally {
    loading.value = false
  }
}

/**
 * Сохранение карточки.
 *
 * Смена нормы расходуемого свойства требует решения, и сервер без него
 * сохранение отклоняет: объём и число штук связаны через норму, а угадать, что
 * человек имел в виду, нельзя. Отказ разбирается здесь же — показывается
 * выбор, и сохранение повторяется с решением.
 *
 * @param  Record<number, 'recalculate' | 'keep'>  $normDecisions  решение по нормам, если оно уже принято
 */
async function save(
  $normDecisions: Record<number, 'recalculate' | 'keep' | 'custom'> = {},
  $normActual?: { quantity: number; properties: Record<number, number> },
) {
  if (saving.value || loading.value || (!canEdit.value && !canMove.value)) return
  const original = itemEntity.value
  if (!original) return
  if (form.store_id !== original.payload.store_id && !canMove.value) {
    $notify.add(t('access_rights.operation_denied'), {type:'warning', timer:10})
    return
  }
  if (!canEdit.value) {
    if (form.store_id === original.payload.store_id) return
    saving.value = true
    try {
      itemEntity.value = await $api.item.update(Number(id), {store_id:form.store_id})
      $notify.add(t('form.saved', {title:t('items.one')}), {type:'success'})
    } catch (err:any) {
      $notify.add(formatApiError(err,t('form.save_failed')), {type:'error',timer:10})
    } finally { saving.value=false; void refreshAccess() }
    return
  }
  saving.value = true
  try {
    const payload: Partial<ItemPayload> & {
      codes?: string[]
      properties?: ItemPropertyInput[]
      partial_properties?: ItemPartialPropertyInput[]
      partial_norms?: Record<number, 'recalculate' | 'keep' | 'custom'>
      partial_actual?: { quantity: number; properties: Record<number, number> }
      expected_stock?: { quantity: number | null; codes: string[]; release_code_on_writeoff: boolean }
    } = {
      title: form.title,
      title_print: form.title_print || null,
      store_id: form.store_id,
      category_id: form.category_id,
      vendor_id: form.vendor_id,
      codes: filledCodes(),
      properties: properties.value,
      partial_properties: partialProperties.value,
      release_code_on_writeoff: releaseCodeOnWriteoff.value,
    }

    if (Object.keys($normDecisions).length > 0) {
      payload.partial_norms = $normDecisions
    }

    if ($normActual) {
      payload.partial_actual = $normActual
    }
    const qty = String(quantityInput.value).trim()
    const nextQuantity = qty === '' ? null : Number(qty)
    // Only send changed fields. A metadata save must not overwrite stock
    // or restore a code released by another client since the card was opened.
    for (const key of ['title','title_print','store_id','category_id','vendor_id'] as const) {
      if ((payload[key] ?? null) === (original.payload[key] ?? null)) delete payload[key]
    }
    if (!codesChanged.value) delete payload.codes
    if (releaseCodeOnWriteoff.value === originalReleaseCodeOnWriteoff.value) delete payload.release_code_on_writeoff
    if (JSON.stringify(properties.value) === JSON.stringify(toPropertyInputs(original.properties))) delete payload.properties
    const baselinePartial = (original.partial ?? []).map(row => ({ property_id: row.property_id, step: row.step, is_full_reason: row.is_full_reason, sort: row.sort }))
    if (JSON.stringify(partialProperties.value) === JSON.stringify(baselinePartial)) delete payload.partial_properties
    if (!releaseCodeOnWriteoff.value && !originalReleaseCodeOnWriteoff.value && nextQuantity !== (original.payload.quantity ?? null)) {
      if (nextQuantity !== null && (!Number.isSafeInteger(nextQuantity) || nextQuantity < 0)) {
        $notify.add(t('main.quantity_hint'), {type:'warning'})
        return
      }
      payload.quantity = nextQuantity
    }
    if (fullEdit.value && ('quantity' in payload || 'codes' in payload || 'release_code_on_writeoff' in payload || 'partial_norms' in payload || 'partial_actual' in payload || 'partial_properties' in payload || ('properties' in payload && original.payload.partial_writeoff))) {
      payload.expected_stock = { quantity: original.payload.quantity ?? null, codes: [...(original.codes ?? [])], release_code_on_writeoff: original.payload.release_code_on_writeoff ?? false }
    }
    const previous = itemEntity.value
    const sharedPayload: typeof payload = {
      ...('title' in payload ? {title:payload.title} : {}),
      ...('title_print' in payload ? {title_print:payload.title_print} : {}),
      ...('store_id' in payload ? {store_id:payload.store_id} : {}),
      ...(canEditCodes.value && 'codes' in payload ? { codes: filledCodes() } : {}),
    }
    if (canEditRefs.value && previous) {
      if (form.category_id !== previous.payload.category_id) sharedPayload.category_id = form.category_id
      if (form.vendor_id !== (previous.payload.vendor_id ?? null)) sharedPayload.vendor_id = form.vendor_id
      if (canEditProps.value && JSON.stringify(properties.value) !== JSON.stringify(toPropertyInputs(previous.properties))) sharedPayload.properties = properties.value
      const oldPartial = (previous.partial ?? []).map(row => ({ property_id: row.property_id, step: row.step, is_full_reason: row.is_full_reason, sort: row.sort }))
      if (canEditNorms.value && JSON.stringify(partialProperties.value) !== JSON.stringify(oldPartial)) sharedPayload.partial_properties = partialProperties.value
      if (canEditNorms.value && Object.keys($normDecisions).length) sharedPayload.partial_norms = $normDecisions
      if (canEditNorms.value && $normActual) sharedPayload.partial_actual = $normActual
    }
    const patch = fullEdit.value ? payload : sharedPayload
    if (!Object.keys(patch).length) return
    const saved = await $api.item.update(Number(id), patch)
    itemEntity.value = saved
    $notify.add(t('form.saved', { title: t('items.one') }), { type: 'success' })
    notifyCodeConflicts(saved)

    // Ответ содержит то, что сервер сделал с предметом, а форма до этого
    // показывала то, что человек в неё вводил. Разница видна не сразу, и
    // обе величины меняются сами собой:
    //
    //   - коды: обычному предмету без кодов сервер подставляет сгенерированный
    //     UUID, и в форме до перезагрузки страницы его не видно;
    //   - количество помеченного предмета пересчитано по кодам.
    // Значения свойств — тоже: при смене нормы по «своим числам» человек ввёл
    // 10 000 мл, а сервер вывел из факта 200 и записал именно это. Без
    // обновления форма показывала бы введённое, и человек решил бы, что
    // норма не применилась.
    if (saved.properties) {
      properties.value = toPropertyInputs(saved.properties)

      // Редактор значений перечитывает буфер только по resetKey: без смены
      // ключа он продолжал бы показывать то, что человек ввёл, а не то, что
      // сервер записал. При смене нормы по «своим числам» это и было видно
      // глазом: введено 10 000, записано 200.
      propertiesKey.value = String(Date.now())
    }

    const savedCodes = saved.codes ?? []
    codes.value = savedCodes.length ? [...savedCodes] : ['']
    originalCodes.value = [...codes.value]
    releaseCodeOnWriteoff.value = saved.payload.release_code_on_writeoff ?? false
    originalReleaseCodeOnWriteoff.value = releaseCodeOnWriteoff.value
    form.title = saved.payload.title
    form.title_print = saved.payload.title_print ?? ''
    form.store_id = saved.payload.store_id
    form.category_id = saved.payload.category_id
    form.vendor_id = saved.payload.vendor_id ?? null

    const savedQuantity = saved.payload?.quantity
    quantityInput.value = savedQuantity != null ? String(savedQuantity) : ''

    // Настройки расхода сервер мог поправить: включённый режим выключает
    // второй, и отмеченное свойство могло перестать быть числовым. Форма
    // обязана показать то, что реально записано, а не то, что отправляла.
    if (saved.partial) {
      partialProperties.value = saved.partial.map((row) => ({
        property_id: row.property_id,
        step: row.step,
        is_full_reason: row.is_full_reason,
        sort: row.sort,
      }))
    }
  } catch (err: any) {
    const rows = err?.data?.errors?.partial_norms_rows

    // Отказ именно по нормам — не ошибка, а вопрос: показываем варианты и
    // повторяем сохранение с решением, а не ругаемся на сервер.
    if (Array.isArray(rows) && rows.length > 0) {
      normChangeRows.value = rows.map((row: any) => ({
        property_id: Number(row.property_id),
        title: propertyTitleOf(Number(row.property_id)),
        from: Number(row.from),
        to: Number(row.to),
        current: Number(row.current),
        unit: unitOf(Number(row.property_id)),
        // Признак «остаток помещается» едет вместе с числами: без него
        // вариант, который раздул бы запас с 4 500 до 40 000, выглядел бы
        // как обычный и оставался бы доступным.
        outcomes: row.outcomes
          ? {
              recalculate: {
                quantity: Number(row.outcomes.recalculate?.quantity ?? 0),
                stock: Number(row.outcomes.recalculate?.stock ?? 0),
                fits: row.outcomes.recalculate?.fits !== false,
              },
              keep: {
                quantity: Number(row.outcomes.keep?.quantity ?? 0),
                stock: Number(row.outcomes.keep?.stock ?? 0),
                fits: row.outcomes.keep?.fits !== false,
              },
            }
          : undefined,
      }))
      normDialogOpen.value = true
    } else {
      $notify.add(formatApiError(err, t('form.save_failed')), { type: 'error', timer: 10 })
    }
  } finally {
    saving.value = false
    void refreshAccess()
  }
}

/**
 * Решение по нормам из диалога.
 *
 * При «своих числах» решение одно на все свойства набора, а фактические
 * величины едут отдельным полем: сервер выводит из них норму сам, иначе
 * введённые 10 000 мл остались бы нормой при 200 бутылках по 200 мл.
 */
function applyNormDecision(
  mode: 'recalculate' | 'keep' | 'custom',
  actual: { quantity: number; properties: Record<number, number> } | null = null,
): void {
  const decisions = Object.fromEntries(
    normChangeRows.value.map((row) => [row.property_id, mode]),
  ) as Record<number, 'recalculate' | 'keep' | 'custom'>

  normDialogOpen.value = false

  if (mode === 'custom' && actual) {
    save(decisions, actual)
    return
  }

  save(decisions)
}

function propertyTitleOf(propertyId: number): string {
  return allProperties.value.find((p) => p.id === propertyId)?.title ?? String(propertyId)
}

function unitOf(propertyId: number): string | null {
  return allProperties.value.find((p) => p.id === propertyId)?.unit?.title_short ?? null
}

const refreshAccess = useAccessRefresh(itemEntity, loading, saving,
  () => $api.item.get(Number(id)),
  () => { images.value = []; stores.value = []; categories.value = []; vendors.value = []; dictionaries.value = []; allProperties.value = []; loadError.value = t('access_rights.access_lost') },
  (next) => {
    if(next.can_correct===false)correctionOpen.value=false
    if(next.can_catalog!==true && next.is_owner===false){categories.value=[];vendors.value=[];dictionaries.value=[];allProperties.value=[]}
    $notify.add(t('access_rights.access_changed'), {type:'warning', timer:10})
  })
onMounted(load)
</script>

<style scoped>
.edit-page {
  display: flex;
  flex-direction: column;
}

.item-page-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 12px;
  margin: 24px 0 8px;
}
.page-title {
  display: flex;
  align-items: baseline;
  flex-wrap: wrap;
  gap: 8px;
  margin: 0;
  flex: 1 1 240px;
  min-width: 0;
  overflow-wrap: anywhere;
  font-size: 20px;
  color: var(--text-secondary);
}
.edit-prefix {
  display: inline-flex;
  align-items: center;
  flex: 0 0 auto;
  padding: 4px 9px;
  border-radius: 5px;
  background: #facc15;
  color: #422006;
  font-size: 12px;
  line-height: 1.3;
  font-weight: 700;
}
.item-page-name { min-width: 0; overflow-wrap: anywhere; }
.btn-return {
  margin-inline-start: auto;
  display: inline-flex;
  align-items: center;
  gap: 8px;
  flex-shrink: 0;
  padding: 8px 14px;
  border: 1px solid var(--border-strong);
  border-radius: 6px;
  background: var(--bg-elevated);
  color: var(--text);
  text-decoration: none;
  font-size: 14px;
  line-height: 1.4;
}
.btn-return svg { width: 18px; height: 18px; }
.btn-return:hover {
  background: var(--bg-hover);
  color: var(--link);
  text-decoration: none;
}
.btn-return[aria-disabled="true"] { opacity: .5; cursor: default; }

/*
 * Отступ блока настроек расхода от значений свойств: это отдельная настройка
 * предмета, а не ещё одно поле в списке, и без отступа он читается как часть
 * того же списка.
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

.edit-tabs {
  margin: 14px 0 20px;
}

.tab-section {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.edit-form {
  max-width: none;
  width: 100%;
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

.code-field {
  display: flex;
  align-items: center;
  gap: 8px;
}

.field-input--changed {
  border-color: var(--warn);
  box-shadow: 0 0 0 1px var(--warn);
}

/*
 * Кнопка стоит после списка кодов вместе с подсказкой о них, и без отступа
 * прилипала к тексту подсказки: получалось, что «Сброс» относится к словам,
 * а не к кодам.
 */
.btn-reset-code {
  flex-shrink: 0;
  align-self: flex-start;
  margin-top: 12px;
  padding: 8px 14px;
  font-size: 13px;
  font-family: inherit;
  color: var(--warn-ink);
  background: var(--warn-bg);
  border: 1px solid var(--warn);
  border-radius: 4px;
  cursor: pointer;
}

.btn-reset-code:hover {
  background: color-mix(in srgb, var(--warn) 24%, var(--bg-elevated));
}

.btn-delete-item { margin-inline-start:auto; display:inline-flex; align-items:center; gap:6px; padding:8px 14px; border:1px solid var(--danger); color:var(--danger); background:transparent; border-radius:5px; cursor:pointer; }
.btn-delete-item svg { width:16px; height:16px; }
.btn-delete-item:is(:hover, :focus-visible):not(:disabled) { background:var(--danger-bg); color:var(--danger-ink); }
.btn-delete-item:disabled { opacity:.5; cursor:default; }
.form-actions {
  display: flex;
  gap: 10px;
  /* Отступ сверху больше прежних 6px: кнопки стояли почти вплотную к полю
     количества и читались как его продолжение — часть того же поля, а не
     отдельные действия сохранения. */
  margin-top: 16px;
}

/*
 * Кнопка корректировки: спокойная, как второстепенное действие. Яркой остаётся
 * «Сохранить» — правка остатка не то же самое, что правка карточки, и путать
 * их не надо.
 */
/*
 * Поле количества и кнопка корректировки — одна группа.
 *
 * Кнопка примыкает к правому краю поля, как кнопки «−» и «+» у значений
 * свойств: та же группа, тот же стык без просвета, та же высота. Стояла она
 * раньше отдельной строкой под формой и была оторвана от количества, к
 * которому относится, — и одна эта строка вытягивала карточку на лишний
 * скролл.
 */
.quantity-row {
  display: flex;
  align-items: stretch;
  gap: 0;
}

.quantity-row__control {
  flex: 1;
  min-width: 0;
  border-top-right-radius: 0;
  border-bottom-right-radius: 0;
}

.quantity-row__btn {
  padding: 0 16px;
  font-size: 13px;
  font-family: inherit;
  white-space: nowrap;
  color: var(--text-secondary);
  background: var(--bg-elevated);
  border: 1px solid var(--border-strong);
  /* Левую грань кнопки рисуем сами: у поля и кнопки своя рамка, и без этого
     между ними была бы двойная линия, а со снятой — просвет. */
  border-left: none;
  border-radius: 0 4px 4px 0;
  cursor: pointer;
}

.quantity-row__btn:hover {
  background: var(--bg-hover);
  color: var(--accent-ink);
  border-color: var(--accent);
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

.btn-save:disabled {
  opacity: 0.5;
  cursor: default;
}

.btn-cancel,
.btn-copy {
  padding: 8px 16px;
  font-size: 14px;
  color: var(--text-muted);
  text-decoration: none;
  border: 1px dashed var(--border-strong);
  border-radius: 4px;
  display: inline-flex;
  align-items: center;
}

.btn-cancel:hover,
.btn-copy:hover {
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
