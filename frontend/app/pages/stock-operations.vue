<template>
  <div class="mv-page">
    <div class="page-header">
      <h3 class="page-title">{{ t('movements.title') }}</h3>
    </div>

    <div class="mv-controls">
      <div class="preset-row">
        <PeriodPicker v-model:range="dateRange" />
      </div>

      <div class="preset-row">
        <div class="control-group">
          <span class="control-label">{{ t('movements.direction') }}</span>
          <select v-model="direction" class="ctl-select" @change="applyFilters">
            <option value="">{{ t('common.all') }}</option>
            <option value="replenish">{{ t('movements.replenish') }}</option>
            <option value="writeoff">{{ t('movements.writeoff') }}</option>
          </select>
        </div>

        <div class="control-group">
          <span class="control-label">{{ t('movements.state') }}</span>
          <button
            type="button"
            class="ctl-btn"
            :class="{ active: !onlyActive && !onlyReversed && !onlyReversals }"
            @click="setState('all')"
          >
            {{ t('common.all') }}
          </button>
          <button
            type="button"
            class="ctl-btn"
            :class="{ active: onlyActive }"
            @click="setState('active')"
          >
            {{ t('movements.state_plain') }}
          </button>
          <button
            type="button"
            class="ctl-btn"
            :class="{ active: onlyReversed }"
            @click="setState('reversed')"
          >
            {{ t('movements.state_reversed') }}
          </button>
          <button
            type="button"
            class="ctl-btn"
            :class="{ active: onlyReversals }"
            @click="setState('reversals')"
          >
            {{ t('movements.state_returns') }}
          </button>
        </div>

        <div class="control-group control-group--grow">
          <input
            v-model.trim="comment"
            type="search"
            class="ctl-input ctl-input--search"
            :placeholder="t('movements.search_comment')"
            @keyup.enter="applyFilters"
          />
          <button type="button" class="ctl-btn" @click="applyFilters">{{
            t('common.search')
          }}</button>
          <button
            v-if="hasCustomFilters"
            type="button"
            class="ctl-btn ctl-btn--reset"
            @click="resetFilters"
          >
            {{ t('common.reset') }}
          </button>
        </div>
      </div>
    </div>

    <div class="mv-summary">
      <div class="sum-card sum-card--writeoff">
        <div class="sum-card__label">{{ t('main.done_writeoff') }}</div>
        <div class="sum-card__units">{{ summary?.writeoff.units ?? 0 }} {{ t('units.pcs') }}</div>
        <div class="sum-card__ops"
          >{{ summary?.writeoff.operations ?? 0 }} {{ t('movements.operations_word') }}</div
        >
      </div>
      <div class="sum-card sum-card--replenish">
        <div class="sum-card__label">{{ t('main.done_replenish') }}</div>
        <div class="sum-card__units">{{ summary?.replenish.units ?? 0 }} {{ t('units.pcs') }}</div>
        <div class="sum-card__ops"
          >{{ summary?.replenish.operations ?? 0 }} {{ t('movements.operations_word') }}</div
        >
      </div>
      <div class="sum-card">
        <div class="sum-card__label">{{ t('movements.reversals') }}</div>
        <div class="sum-card__units">{{ summary?.reversed ?? 0 }}</div>
        <div class="sum-card__ops">{{
          t('movements.reversals_count', { count: summary?.reversals ?? 0 })
        }}</div>
      </div>
    </div>

    <div v-if="loading" class="loading">{{ t('form.loading') }}</div>
    <div v-else-if="error" class="error">{{ error }}</div>
    <div v-else-if="!operations.length" class="empty">{{ t('movements.no_operations') }}</div>

    <div v-else class="mv-list">
      <article
        v-for="op in operations"
        :key="op.id"
        class="mv-card"
        :class="[
          `mv-card--${op.direction}`,
          op.is_reversal ? 'mv-card--return' : '',
          op.is_reversed ? 'mv-card--reversed' : '',
        ]"
      >
        <header class="mv-card__head">
          <span class="mv-card__sign">{{ stockOperationIsMixed(op) ? "±" : signOf(op.direction) }}</span>
          <span class="mv-card__title">{{ stockOperationIsMixed(op) ? t("movements.mixed") : op.direction_label }}</span>
          <span class="mv-card__num">№{{ op.id }}</span>

          <span v-if="op.is_reversal" class="mv-badge mv-badge--return">
            {{ t('movements.reverse_of', { id: op.reversed_operation_id }) }}
          </span>
          <span v-else-if="op.is_reversed" class="mv-badge mv-badge--reversed">{{
            t('movements.reversed')
          }}</span>

          <span class="mv-card__spacer" />

          <span class="mv-card__author">
            <UserLink :user="op.author" />
          </span>
          <time class="mv-card__time">{{ formatDate(op.created_at) }}</time>
        </header>

        <p v-if="op.comment" class="mv-card__comment">{{ op.comment }}</p>
        <p v-else class="mv-card__comment mv-card__comment--empty">{{
          t('movements.no_comment')
        }}</p>

        <table class="mv-rows">
          <tbody>
            <tr v-for="row in op.rows" :key="row.id" class="mv-row">
              <td class="mv-row__title">
                <NuxtLink v-if="row.item_id" :to="`/items/${row.item_id}`" class="mv-row__link">
                  {{ row.item_title }}
                </NuxtLink>
                <span v-else class="mv-row__plain">{{ row.item_title }}</span>
                <span v-if="!row.item_id" class="mv-row__gone">{{ t('movements.item_gone') }}</span>
                <span v-if="row.released_code" class="mv-row__code-released">
                  {{ t('movements.code_released', { code: row.released_code }) }}
                </span>
                <!--
                  Расход по свойству — под названием предмета. Без подписи
                  строка выглядела бы как обычное списание, у которого штуки
                  не изменились, и человек не понял бы, куда делось содержимое.
                -->
                <span v-if="row.is_partial" class="mv-row__partial">
                  {{ row.property_title }}:
                  {{
                    t('movements.partial_of', {
                      amount: row.amount,
                      total: row.property_before ?? row.amount,
                    })
                  }}
                </span>
              </td>
              <td class="mv-row__qty">
                <span v-if="row.is_partial" class="mv-row__delta"
                  >{{ signOf(stockRowDirection(row, op.direction)) }}{{ row.amount }}</span
                >
                <span v-else class="mv-row__delta"
                  >{{ signOf(stockRowDirection(row, op.direction)) }}{{ row.quantity }}</span
                >
              </td>
              <td class="mv-row__balance">
                <!--
                  У строки расхода показываем остаток по свойству, а не по
                  штукам: штуки могли и не измениться, а человек интересует,
                  сколько именно расхода ушло.
                -->
                <span v-if="row.is_partial && row.property_before != null">
                  {{
                    t('movements.partial_of', {
                      amount: row.property_after ?? 0,
                      total: row.property_before,
                    })
                  }}
                </span>
                <span v-else-if="row.before != null">{{ row.before }} → {{ row.after }}</span>
                <span v-else>—</span>
              </td>
              <td class="mv-row__returned">
                <span v-if="row.is_partial && row.is_returned" class="mv-row__return-note">
                  {{
                    t('movements.partial_of', { amount: row.reversed_amount, total: row.amount })
                  }}
                </span>
                <span v-else-if="row.is_returned" class="mv-row__return-note">
                  {{
                    t('movements.returned_of', {
                      returned: row.reversed_quantity,
                      total: row.quantity,
                    })
                  }}
                </span>
              </td>
            </tr>
          </tbody>
        </table>

        <footer v-if="canReverse(op)" class="mv-card__foot">
          <button type="button" class="mv-reverse-btn" @click="openReverse(op)">
            {{ t('movements.reverse') }}
          </button>
          <span v-if="op.rows.some(row => row.is_returned)" class="mv-card__foot-hint">
            {{ t('movements.partial_reversal_rows', { count: op.rows.filter(row => row.is_returned).length, total: op.rows.length }) }}
          </span>
        </footer>
      </article>
    </div>

    <TablePagination v-if="!loading && !error" selectable-size :page="meta.current_page || 1" :last-page="meta.last_page" @go="goToPage" />

    <!-- Форма отката: выборочный, по строкам и по количеству -->
    <div v-if="reversing" class="modal-backdrop" @click.self="closeReverse">
      <div class="modal">
        <div class="modal__head">
          <span class="modal__title">{{ t('movements.reverse_title', { id: reversing.id }) }}</span>
          <button
            type="button"
            class="modal__close"
            :aria-label="t('common.close')"
            @click="closeReverse"
            >×</button
          >
        </div>

        <p class="modal__lead">
          {{
            t('movements.reverse_rows_count', { count: reversibleRows.length })
          }}
          {{ reverseEffect }}
        </p>

        <table class="modal__rows">
          <tbody>
            <tr v-for="row in reversibleRows" :key="row.id" class="modal__row">
              <td class="modal__row-check">
                <input
                  v-model="selection[row.id].on"
                  type="checkbox"
                  :aria-label="t('movements.reverse_item', { title: row.item_title })"
                />
              </td>
              <td class="modal__row-title">
                {{ row.item_title }}
                <span>({{ signOf(stockRowDirection(row, reversing.direction) === 'writeoff' ? 'replenish' : 'writeoff') }})</span>
              </td>
              <td class="modal__row-qty">
                <label :for="`rev-${row.id}`" class="modal__row-label">
                  <!--
                    У строки расхода возвращается доля свойства, и она дробная:
                    вернуть 100 мл из списанных 300 законно. Поэтому подпись и
                    границы поля у неё свои.
                  -->
                  <template v-if="row.is_partial">
                    {{ row.property_title }} —
                    {{ t('movements.partial_of', { amount: row.remaining, total: row.amount }) }}
                  </template>
                  <template v-else>
                    {{
                      t('movements.remaining_of', { remaining: row.remaining, total: row.quantity })
                    }}
                  </template>
                </label>
                <input
                  :id="`rev-${row.id}`"
                  v-model.number="selection[row.id].quantity"
                  type="number"
                  :min="row.is_partial ? 0 : 1"
                  :step="row.is_partial ? 'any' : 1"
                  :max="row.remaining"
                  class="modal__row-input"
                  :disabled="!selection[row.id].on"
                />
              </td>
            </tr>
          </tbody>
        </table>

        <div class="modal__field">
          <label class="modal__label" for="rev-comment">{{ t('movements.comment') }}</label>
          <input
            id="rev-comment"
            v-model.trim="reverseComment"
            type="text"
            class="modal__input"
            :placeholder="reverseCommentPlaceholder"
          />
        </div>

        <p v-if="reverseError" class="modal__error">{{ reverseError }}</p>

        <div class="modal__actions">
          <button type="button" class="btn-plain" :disabled="reversingBusy" @click="closeReverse">
            {{ t('common.cancel') }}
          </button>
          <button
            type="button"
            class="btn-confirm"
            :disabled="reversingBusy || selectedCount === 0"
            @click="confirmReverse"
          >
            {{ reversingBusy ? t('movements.reversing') : t('movements.reverse') }}
            <template v-if="selectedCount"> ({{ selectedCount }})</template>
          </button>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { formatApiError } from '~/composables/formatApiError'
import { stockRowDirection, stockOperationIsMixed } from '~/repository/modules/stockOperation'
import type {
  StockDirectionValue,
  StockOperation,
  StockOperationSummary,
} from '~/repository/modules/stockOperation'

const { $api, $notify } = useNuxtApp()
const { t } = useI18n()
const route = useRoute()
const router = useRouter()
const {perPage}=usePageSize()
let loadGeneration=0

const operations = ref<StockOperation[]>([])
const summary = ref<StockOperationSummary | null>(null)
const loading = ref(true)
const error = ref<string | null>(null)
const meta = ref<{ current_page: number; last_page: number }>({ current_page: 0, last_page: 0 })

/*
 * Период — пара дат либо null на «всё время».
 *
 * Раньше здесь был свой набор из четырёх заготовок и два отдельных поля ввода
 * даты вместо календаря: те же периоды, что и в журнале, назывались и
 * выглядели по-разному, а свои даты набирались руками в двух полях.
 */
const dateRange = ref<[string, string] | null>(null)
const direction = ref<StockDirectionValue | ''>('')
const comment = ref('')
const onlyActive = ref(false)
const onlyReversed = ref(false)
const onlyReversals = ref(false)

const hasCustomFilters = computed(
  () =>
    dateRange.value !== null ||
    direction.value !== '' ||
    comment.value !== '' ||
    onlyActive.value ||
    onlyReversed.value ||
    onlyReversals.value,
)

function currentFilters() {
  return {
    // Сервер ждёт period и границы дат. Период у нас уже посчитан, поэтому
    // уходит 'custom' с конкретными датами — иначе пришлось бы держать
    // второй источник правды в виде строкового кода заготовки.
    period: dateRange.value ? ('custom' as never) : ('' as never),
    date_from: dateRange.value?.[0] || undefined,
    date_to: dateRange.value?.[1] || undefined,
    direction: direction.value || undefined,
    comment: comment.value || undefined,
    only_active: onlyActive.value || undefined,
    only_reversed: onlyReversed.value || undefined,
    only_reversals: onlyReversals.value || undefined,
  }
}

async function load(page?: number) {
  const request=++loadGeneration
  loading.value = true
  error.value = null
  try {
    const filters = currentFilters()
    const result = await $api.stockOperation.list({ ...filters, page, per_page: perPage.value })
    if(request!==loadGeneration)return
    operations.value = result.data
    meta.value = { current_page: result.meta.current_page, last_page: result.meta.last_page }
    // Сводка с теми же фильтрами, но без страницы: иначе в шапке считались бы
    // только операции текущей страницы.
    const nextSummary=await $api.stockOperation.summary(filters)
    if(request===loadGeneration)summary.value=nextSummary
  } catch (err: any) {
    if(request===loadGeneration)error.value = formatApiError(err, t('movements.load_failed'))
  } finally {
    if(request===loadGeneration)loading.value = false
  }
}

function syncQuery() {
  const query: Record<string, string> = perPage.value===10?{}:{per_page:String(perPage.value)}
  if (dateRange.value) {
    query.period = 'custom'
    query.date_from = dateRange.value[0]
    query.date_to = dateRange.value[1]
  }
  if (direction.value) query.direction = direction.value
  if (comment.value) query.comment = comment.value
  if (onlyActive.value) query.only_active = '1'
  if (onlyReversed.value) query.only_reversed = '1'
  if (onlyReversals.value) query.only_reversals = '1'
  router.push({ query })
}

/**
 * Фильтры в адрес, загрузка — из него.
 *
 * Раньше здесь стоял ещё и load(1), и период менял адрес, и страница
 * перечитывалась дважды: на каждый выбор уходило по два одинаковых запроса
 * списка и два запроса сводки. Адрес — единственный источник правды, и он же
 * триггер перезагрузки.
 */
function applyFilters() {
  syncQuery()
}

/** Период приходит из PeriodPicker: фильтры применяются на его смену. */
watch(dateRange, () => {
  if ((dateRange.value?.[0] ?? undefined) !== route.query.date_from || (dateRange.value?.[1] ?? undefined) !== route.query.date_to) applyFilters()
})

function setState(state: 'all' | 'active' | 'reversed' | 'reversals') {
  onlyActive.value = state === 'active'
  onlyReversed.value = state === 'reversed'
  onlyReversals.value = state === 'reversals'
  applyFilters()
}

function resetFilters() {
  dateRange.value = null
  direction.value = ''
  comment.value = ''
  onlyActive.value = false
  onlyReversed.value = false
  onlyReversals.value = false
  applyFilters()
}

function goToPage(page: number) {
  router.push({ query: { ...route.query, page } })
}

function signOf(dir: StockDirectionValue): string {
  return dir === 'replenish' ? '+' : '−'
}

/** Do not add quantities and property amounts expressed in different units. */
function canReverse(op: StockOperation): boolean {
  return !op.is_reversal && op.rows.some(row => row.remaining > 0 && row.item_id !== null && row.can_return !== false)
}

const reversibleRows = computed(() =>
  reversing.value ? reversing.value.rows.filter((row) => row.remaining > 0 && row.item_id !== null && row.can_return !== false) : [],
)

// ── Форма отката ───────────────────────────────────────────────────────────
const reversing = ref<StockOperation | null>(null)
const reversingBusy = ref(false)
const reverseError = ref<string | null>(null)
const reverseComment = ref('')
const selection = reactive<Record<number, { on: boolean; quantity: number }>>({})

const selectedCount = computed(
  () => reversibleRows.value.filter((row) => selection[row.id]?.on).length,
)

const reverseDirections = computed(() => new Set(
  reversibleRows.value.filter(row => selection[row.id]?.on).map(
    row => stockRowDirection(row, reversing.value?.direction ?? 'writeoff'),
  ),
))
const reverseCommentPlaceholder = computed(() =>
  reverseDirections.value.size !== 1 ? t('movements.comment')
    : reverseDirections.value.has('writeoff')
      ? t('movements.reverse_hint_replenish')
      : t('movements.reverse_hint_writeoff'),
)

// Что произойдёт с остатком. Откат меняет направление на противоположное:
// откат списания возвращает товар, откат пополнения — забирает его.
// Раньше здесь стоял один текст на оба случая, и для пополнения он врал.
const reverseEffect = computed(() =>
  reverseDirections.value.size !== 1 ? t('movements.reverse_effect_mixed')
    : reverseDirections.value.has('writeoff')
      ? t('movements.reverse_effect_replenish')
      : t('movements.reverse_effect_writeoff'),
)

function openReverse(op: StockOperation) {
  reversing.value = op
  reverseError.value = null
  reverseComment.value = ''
  // По умолчанию отмечены все строки целиком: чаще всего возвращают именно
  // так, а лишние галочки снимаются за секунду — обратное (пустая форма)
  // заставляет кликать по каждой строке.
  for (const row of op.rows) {
    selection[row.id] = { on: row.remaining > 0 && row.item_id !== null && row.can_return !== false, quantity: row.remaining }
  }
}

function closeReverse() {
  if (reversingBusy.value) return
  reversing.value = null
  reverseError.value = null
}

async function confirmReverse() {
  const op = reversing.value
  if (!op) return

  // У строки частичного расхода возвращается amount, а не количество штук:
  // количество у неё равно нулю, и отправлять его было бы «вернуть ноль».
  const rows = reversibleRows.value
    .filter((row) => selection[row.id]?.on)
    .map((row) =>
      row.is_partial
        ? { row_id: row.id, quantity: 1, amount: Number(selection[row.id].quantity) }
        : { row_id: row.id, quantity: Number(selection[row.id].quantity) },
    )

  if (rows.length === 0) return
  const invalid = reversibleRows.value.some(row => {
    if (!selection[row.id]?.on) return false
    const n = Number(selection[row.id].quantity)
    return !Number.isFinite(n) || n <= 0 || n > row.remaining || (!row.is_partial && !Number.isInteger(n))
  })
  if (invalid) {
    reverseError.value = t('movements.reverse_invalid_amount')
    return
  }

  reversingBusy.value = true
  reverseError.value = null
  try {
    const result = await $api.stockOperation.reverse(op.id, {
      rows,
      comment: reverseComment.value || null,
    })
    $notify.add(
      t('movements.reverse_done', {
        direction: result.direction_label,
        id: op.id,
        rows: rows.length,
      }),
      { type: 'success', timer: 6 },
    )
    reversing.value = null
    await load(meta.value.current_page)
  } catch (err: any) {
    reverseError.value = formatApiError(err, t('movements.reverse_failed'))
  } finally {
    reversingBusy.value = false
  }
}

// Фильтры живут в адресе: ссылкой на журнал можно поделиться, и кнопка
// «назад» возвращает к прошлым фильтрам, а не к пустому журналу.
watch(
  () => route.query,
  () => {
    const from = route.query.date_from as string | undefined
    const to = route.query.date_to as string | undefined
    // Период в адресе хранится двумя датами: заготовки «Сегодня» и «Неделя»
    // меняются день ото дня, и код в адресе устаревал бы, показывая период,
    // которого уже нет.
    const nextRange: [string,string] | null = from && to ? [from,to] : null
    if (dateRange.value?.[0] !== nextRange?.[0] || dateRange.value?.[1] !== nextRange?.[1]) dateRange.value = nextRange
    direction.value = (route.query.direction as StockDirectionValue) ?? ''
    comment.value = (route.query.comment as string) ?? ''
    onlyActive.value = route.query.only_active === '1'
    onlyReversed.value = route.query.only_reversed === '1'
    onlyReversals.value = route.query.only_reversals === '1'
    load(Number(route.query.page) || 1)
  },
  { immediate: true, deep: true },
)
</script>

<style scoped>
.page-header {
  margin-bottom: 14px;
}

.page-title {
  margin: 0;
  font-size: 18px;
  color: var(--text-secondary);
}

.mv-controls {
  display: flex;
  flex-direction: column;
  gap: 10px;
  margin-bottom: 16px;
}

.preset-row {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px 10px;
}

.control-group {
  display: flex;
  align-items: center;
  gap: 6px;
}

.control-group--grow {
  flex: 1;
  min-width: 260px;
}

.control-label {
  font-size: 13px;
  color: var(--text-dim);
}

.ctl-btn {
  padding: 5px 12px;
  font-size: 13px;
  background: var(--bg-elevated);
  color: var(--text-muted);
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  cursor: pointer;
}

.ctl-btn:hover {
  background: color-mix(in srgb, var(--bg-hover) 70%, var(--text));
  color: var(--text);
}

.ctl-btn.active {
  background: var(--accent-bg);
  color: var(--link);
  border-color: var(--accent);
}

.ctl-btn--reset {
  color: var(--note-muted);
  border-color: var(--danger);
}

.ctl-select,
.ctl-input {
  padding: 5px 10px;
  font-size: 13px;
  font-family: inherit;
  background: var(--bg-elevated);
  color: var(--text);
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  outline: none;
}

.ctl-input--search {
  flex: 1;
  min-width: 0;
}

.mv-summary {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(160px, 1fr));
  gap: 10px;
  margin-bottom: 16px;
}

.sum-card {
  padding: 12px 14px;
  background: var(--bg);
  border: 1px solid var(--border);
  border-radius: 10px;
}

.sum-card--writeoff {
  border-left: 3px solid var(--warn);
}

.sum-card--replenish {
  border-left: 3px solid var(--success);
}

.sum-card__label {
  font-size: 12px;
  color: var(--text-muted);
  text-transform: uppercase;
  letter-spacing: 0.6px;
}

.sum-card__units {
  font-size: 22px;
  font-weight: 700;
  color: var(--text);
  margin-top: 4px;
}

.sum-card__ops {
  font-size: 12px;
  color: var(--text-dim);
  margin-top: 2px;
}

.mv-list {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.mv-card {
  background: var(--bg);
  border: 1px solid var(--border);
  border-radius: 10px;
  padding: 12px 14px;
}

.mv-card--reversed {
  opacity: 0.72;
}

.mv-card__head {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
}

.mv-card__spacer {
  flex: 1;
}

.mv-card__sign {
  font-size: 16px;
  font-weight: 700;
  width: 18px;
  text-align: center;
}

.mv-card--replenish .mv-card__sign {
  color: var(--success);
}

.mv-card--writeoff .mv-card__sign {
  color: var(--warn);
}

.mv-card__title {
  font-size: 15px;
  font-weight: 600;
  color: var(--text);
}

.mv-card__num,
.mv-card__author,
.mv-card__time {
  font-size: 12px;
  color: var(--text-dim);
}

.mv-badge {
  font-size: 12px;
  padding: 2px 8px;
  border-radius: 10px;
  border: 1px solid;
}

.mv-badge--return {
  color: var(--info-ink);
  background: var(--info-bg);
  border-color: var(--info-bg);
}

.mv-badge--reversed {
  color: var(--text-secondary);
  background: var(--bg-elevated);
  border-color: var(--border);
}

.mv-card__comment {
  margin: 8px 0;
  font-size: 14px;
  color: var(--text-secondary);
}

.mv-card__comment--empty {
  color: var(--border-strong);
  font-style: italic;
}

.mv-rows {
  width: 100%;
  border-collapse: collapse;
}

.mv-row td {
  padding: 5px 8px 5px 0;
  font-size: 14px;
  border-top: 1px solid var(--border);
  vertical-align: top;
}

.mv-row__title {
  color: var(--text-secondary);
}

.mv-row__link {
  color: var(--link);
  text-decoration: none;
}

.mv-row__link:hover {
  text-decoration: underline;
}

.mv-row__plain {
  color: var(--text-muted);
}

.mv-row__gone {
  font-size: 12px;
  color: var(--text-faint);
  margin-left: 6px;
}

/* Код, высвобождённый списанием по коду: заметка к строке, а не отдельное
   действие, поэтому выглядит как примечание, а не как кнопка. */
.mv-row__code-released {
  display: block;
  font-size: 12px;
  color: var(--text-muted);
}

/*
 * Подпись расхода по свойству — с блоком, как у кода: она относится к тому же
 * предмету, а не к следующей строке, и отдельным блоком её видно сразу, без
 * чтения колонок. Свой шрифт и приглушённый цвет — подпись, а не само
 * значение расхода.
 */
.mv-row__partial {
  display: block;
  font-size: 12px;
  color: var(--text-muted);
}

.mv-row__qty {
  width: 90px;
  text-align: right;
  font-weight: 600;
}

.mv-row__balance {
  width: 120px;
  text-align: right;
  color: var(--text-muted);
  font-size: 13px;
  font-variant-numeric: tabular-nums;
}

.mv-row__return-note {
  font-size: 12px;
  color: var(--info-ink);
}

.mv-card__foot {
  display: flex;
  align-items: center;
  gap: 12px;
  margin-top: 10px;
  padding-top: 10px;
  border-top: 1px solid var(--border);
}

.mv-reverse-btn {
  padding: 6px 16px;
  font-size: 13px;
  font-family: inherit;
  color: var(--info-ink);
  background: var(--info-bg);
  border: 1px solid var(--info-bg);
  border-radius: 4px;
  cursor: pointer;
}

.mv-reverse-btn:hover {
  background: color-mix(in srgb, var(--info) 24%, var(--bg-elevated));
}

.mv-card__foot-hint {
  font-size: 12px;
  color: var(--text-dim);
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

.pagination {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 16px;
  margin-top: 20px;
}

.page-btn {
  padding: 6px 14px;
  font-size: 13px;
  background: var(--bg-hover);
  color: var(--text-secondary);
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  cursor: pointer;
}

.page-btn:hover:not(:disabled) {
  background: color-mix(in srgb, var(--bg-hover) 70%, var(--text));
}

.page-btn:disabled {
  opacity: 0.4;
  cursor: default;
}

.page-info {
  font-size: 13px;
  color: var(--text-muted);
}
</style>
