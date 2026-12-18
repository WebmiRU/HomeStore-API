<template>
  <div class="edit-page">
    <h3 class="page-title">{{ t('label_presets.edit_title', { id }) }}</h3>

    <div v-if="loading" class="loading">{{ t('form.loading') }}</div>
    <div v-else-if="loadError" class="error">{{ loadError }}</div>

    <template v-else>
      <TabBar :tabs="tabs" class="edit-tabs" />

      <div v-if="readonly" class="readonly-notice">
        {{ t('label_presets.system_card_hint') }}
      </div>

      <form @submit.prevent="save" class="edit-form">
        <section v-if="activeTab === 'main'" class="tab-section">
          <fieldset :disabled="saving" class="fieldset-plain">
            <label v-if="readonly && canEditGlobal && !singleUserMode" class="field">
              <span class="field-label">{{ t('label_presets.style_scope') }}</span>
              <select v-model="styleScope" @change="applyStyleScope" class="field-select">
                <option value="personal">{{ t('label_presets.style_personal') }}</option>
                <option value="global">{{ t('label_presets.style_global') }}</option>
              </select>
            </label>
            <!-- Основное -->
            <fieldset :disabled="readonly" class="fieldset">
              <legend class="legend">{{ t('label_presets.legend_main') }}</legend>
              <label class="field">
                <span class="field-label">{{ t('form.title') }}</span>
                <input
                  v-model="form.title"
                  type="text"
                  class="field-input"
                  maxlength="500"
                  required
                />
              </label>
            </fieldset>

            <!-- Страница -->
            <fieldset :disabled="readonly" class="fieldset">
              <legend class="legend">{{ t('label_presets.legend_page') }}</legend>
              <div class="field-row">
                <label class="field field-half">
                  <span class="field-label">{{ t('label_presets.width') }}</span>
                  <input
                    v-model.number="form.page_width"
                    type="number"
                    class="field-input"
                    min="1"
                    step="0.1"
                    required
                  />
                </label>
                <label class="field field-half">
                  <span class="field-label">{{ t('label_presets.height') }}</span>
                  <input
                    v-model.number="form.page_height"
                    type="number"
                    class="field-input"
                    min="1"
                    step="0.1"
                    required
                  />
                </label>
              </div>
              <div class="field-row">
                <label class="field field-half">
                  <span class="field-label">{{ t('label_presets.margin_top') }}</span>
                  <input
                    v-model.number="form.page_margin_top"
                    type="number"
                    class="field-input"
                    min="0"
                    step="0.1"
                    required
                  />
                </label>
                <label class="field field-half">
                  <span class="field-label">{{ t('label_presets.margin_right') }}</span>
                  <input
                    v-model.number="form.page_margin_right"
                    type="number"
                    class="field-input"
                    min="0"
                    step="0.1"
                    required
                  />
                </label>
              </div>
              <div class="field-row">
                <label class="field field-half">
                  <span class="field-label">{{ t('label_presets.margin_bottom') }}</span>
                  <input
                    v-model.number="form.page_margin_bottom"
                    type="number"
                    class="field-input"
                    min="0"
                    step="0.1"
                    required
                  />
                </label>
                <label class="field field-half">
                  <span class="field-label">{{ t('label_presets.margin_left') }}</span>
                  <input
                    v-model.number="form.page_margin_left"
                    type="number"
                    class="field-input"
                    min="0"
                    step="0.1"
                    required
                  />
                </label>
              </div>
            </fieldset>

            <!-- Ячейка -->
            <fieldset :disabled="readonly" class="fieldset">
              <legend class="legend">{{ t('label_presets.legend_cell') }}</legend>
              <div class="field-row">
                <label class="field field-half">
                  <span class="field-label">{{ t('label_presets.width') }}</span>
                  <input
                    v-model.number="form.cell_width"
                    type="number"
                    class="field-input"
                    min="1"
                    step="0.1"
                    required
                  />
                </label>
                <label class="field field-half">
                  <span class="field-label">{{ t('label_presets.height') }}</span>
                  <input
                    v-model.number="form.cell_height"
                    type="number"
                    class="field-input"
                    min="1"
                    step="0.1"
                    required
                  />
                </label>
              </div>
              <div class="field-row">
                <label class="field field-half">
                  <span class="field-label">{{ t('label_presets.margin_top') }}</span>
                  <input
                    v-model.number="form.cell_pad_top"
                    type="number"
                    class="field-input"
                    min="0"
                    step="0.1"
                    required
                  />
                </label>
                <label class="field field-half">
                  <span class="field-label">{{ t('label_presets.margin_right') }}</span>
                  <input
                    v-model.number="form.cell_pad_right"
                    type="number"
                    class="field-input"
                    min="0"
                    step="0.1"
                    required
                  />
                </label>
              </div>
              <div class="field-row">
                <label class="field field-half">
                  <span class="field-label">{{ t('label_presets.margin_bottom') }}</span>
                  <input
                    v-model.number="form.cell_pad_bottom"
                    type="number"
                    class="field-input"
                    min="0"
                    step="0.1"
                    required
                  />
                </label>
                <label class="field field-half">
                  <span class="field-label">{{ t('label_presets.margin_left') }}</span>
                  <input
                    v-model.number="form.cell_pad_left"
                    type="number"
                    class="field-input"
                    min="0"
                    step="0.1"
                    required
                  />
                </label>
              </div>
            </fieldset>

            <!-- Штрих-код -->
            <fieldset class="fieldset">
              <legend class="legend">{{ t('label_presets.legend_barcode') }}</legend>
              <label class="field">
                <span class="field-label">{{ t('label_presets.position') }}</span>
                <select v-model="form.barcode_position" class="field-select" required>
                  <option value="left">{{ t('label_presets.pos_left') }}</option>
                  <option value="right">{{ t('label_presets.pos_right') }}</option>
                  <option value="top">{{ t('label_presets.pos_top') }}</option>
                  <option value="bottom">{{ t('label_presets.pos_bottom') }}</option>
                </select>
              </label>
              <div class="field-row">
                <label class="field field-half">
                  <span class="field-label">{{ t('label_presets.text_offset') }}</span>
                  <input
                    v-model.number="form.barcode_text_gap"
                    type="number"
                    class="field-input"
                    min="0"
                    step="0.1"
                    required
                  />
                </label>
                <label class="field field-half">
                  <span class="field-label">{{ t('label_presets.size') }}</span>
                  <input
                    v-model.number="form.barcode_size"
                    type="number"
                    class="field-input"
                    min="1"
                    step="0.1"
                    required
                  />
                </label>
              </div>
              <label class="field field-check">
                <input v-model="form.show_text" type="checkbox" class="field-checkbox" />
                <span class="field-label">{{ t('label_presets.print_label') }}</span>
              </label>
              <label class="field field-check">
                <input v-model="form.show_borders" type="checkbox" class="field-checkbox" />
                <span class="field-label">{{ t('label_presets.show_borders') }}</span>
              </label>
            </fieldset>

            <!-- Шрифт -->
            <fieldset class="fieldset">
              <legend class="legend">{{ t('label_presets.legend_font') }}</legend>
              <label class="field">
                <span class="field-label">{{ t('label_presets.font') }}</span>
                <select v-model="form.font_id" class="field-select">
                  <option :value="null">{{ t('label_presets.style_default_font') }}</option>
                  <option v-for="font in fonts" :key="font.id" :value="font.id">{{ font.name }}</option>
                </select>
              </label>
              <div class="field-row">
                <label class="field field-half">
                  <span class="field-label">{{ t('label_presets.font_min') }}</span>
                  <input
                    v-model.number="form.font_size_min"
                    type="number"
                    class="field-input"
                    min="1"
                    step="0.1"
                    required
                  />
                </label>
                <label class="field field-half">
                  <span class="field-label">{{ t('label_presets.font_max') }}</span>
                  <input
                    v-model.number="form.font_size_max"
                    type="number"
                    class="field-input"
                    min="1"
                    step="0.1"
                    required
                  />
                </label>
              </div>
              <div class="field-row">
                <label class="field field-half">
                  <span class="field-label">{{ t('label_presets.font_step') }}</span>
                  <input
                    v-model.number="form.font_size_step"
                    type="number"
                    class="field-input"
                    min="0.1"
                    step="0.1"
                    required
                  />
                </label>
                <label class="field field-half">
                  <span class="field-label">{{ t('label_presets.line_height') }}</span>
                  <input
                    v-model.number="form.line_height_factor"
                    type="number"
                    class="field-input"
                    min="0.5"
                    step="0.1"
                    required
                  />
                </label>
              </div>
            </fieldset>
          </fieldset>
        </section>

        <section v-if="activeTab === 'stats'" class="tab-section">
          <EntityAuditStats entity-type="label_preset" :entity-id="Number(id)" />
        </section>

        <div class="form-actions">
          <button v-if="activeTab === 'main'" type="submit" class="btn-save" :disabled="saving">{{
            t('form.save')
          }}</button>
          <button v-if="readonly && activeTab === 'main'" type="button" class="btn-cancel" :disabled="saving || !hasStyleOverride" @click="resetStyle">
            {{ t(styleScope === 'global' ? 'label_presets.style_reset_global' : 'label_presets.style_reset_personal') }}
          </button>
          <NuxtLink to="/label-presets" class="btn-cancel">
            {{ readonly ? t('common.back') : t('form.cancel') }}
          </NuxtLink>
        </div>
      </form>
    </template>
  </div>
</template>

<script setup lang="ts">
import { ref, reactive, computed, onMounted } from 'vue'
import { formatApiError } from '~/composables/formatApiError'
import type { LabelPresetResponse } from '~/repository/modules/labelPreset'

const { $api, $notify } = useNuxtApp()
const { t } = useI18n()
const route = useRoute()

const id = route.params.id as string

const tabs = computed(() => [
  { key: 'main', label: t('label_presets.main_tab') },
  { key: 'stats', label: t('form.stats_tab') },
])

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
const readonly = ref(false)
const singleUserMode = useState<boolean>('single-user-mode', () => false)
const canEditGlobal = ref(false)
const styleScope = ref<'personal' | 'global'>('personal')
const fonts = ref<Array<{ id: number; name: string; key: string }>>([])
const presetData = ref<LabelPresetResponse | null>(null)
const styleKeys = ['barcode_position', 'barcode_text_gap', 'barcode_size', 'show_text', 'show_borders', 'font_id', 'font_size_min', 'font_size_max', 'font_size_step', 'line_height_factor'] as const
const styleBaseline = ref<Record<string, unknown>>({})
const hasStyleOverride = computed(() => Object.keys((styleScope.value === 'global' ? presetData.value?.style_global : presetData.value?.style_personal) ?? {}).length > 0)

const form = reactive({
  title: '',
  page_width: 0,
  page_height: 0,
  page_margin_top: 0,
  page_margin_right: 0,
  page_margin_bottom: 0,
  page_margin_left: 0,
  cell_width: 0,
  cell_height: 0,
  cell_pad_top: 0,
  cell_pad_right: 0,
  cell_pad_bottom: 0,
  cell_pad_left: 0,
  barcode_position: 'left' as 'left' | 'right' | 'top' | 'bottom',
  barcode_text_gap: 0,
  barcode_size: 0,
  show_text: true,
  show_borders: true,
  font_id: null as number | null,
  font_size_min: 0,
  font_size_max: 0,
  font_size_step: 0,
  line_height_factor: 0,
})

function applyStyleScope() {
  const preset = presetData.value
  if (!preset || !readonly.value) return
  const values = {
    ...Object.fromEntries(styleKeys.map((key) => [key, preset[key]])),
    ...preset.style_factory,
    ...preset.style_global,
    ...(styleScope.value === 'personal' ? preset.style_personal : {}),
  }
  Object.assign(form, values)
  styleBaseline.value = Object.fromEntries(styleKeys.map((key) => [key, form[key]]))
}

async function load() {
  loading.value = true
  loadError.value = null
  try {
    const [preset, availableFonts] = await Promise.all([$api.labelPreset.get(Number(id)), $api.labelPreset.fonts()])
    presetData.value = preset
    fonts.value = availableFonts
    canEditGlobal.value = !!preset.style_can_edit_global
    readonly.value = !!preset.is_system
    if (!canEditGlobal.value || singleUserMode.value) styleScope.value = 'personal'
    form.title = preset.title
    form.page_width = preset.page_width
    form.page_height = preset.page_height
    form.page_margin_top = preset.page_margin_top
    form.page_margin_right = preset.page_margin_right
    form.page_margin_bottom = preset.page_margin_bottom
    form.page_margin_left = preset.page_margin_left
    form.cell_width = preset.cell_width
    form.cell_height = preset.cell_height
    form.cell_pad_top = preset.cell_pad_top
    form.cell_pad_right = preset.cell_pad_right
    form.cell_pad_bottom = preset.cell_pad_bottom
    form.cell_pad_left = preset.cell_pad_left
    form.barcode_position = preset.barcode_position
    form.barcode_text_gap = preset.barcode_text_gap
    form.barcode_size = preset.barcode_size
    form.show_text = preset.show_text !== false
    form.show_borders = preset.show_borders !== false
    form.font_id = preset.font_id
    form.font_size_min = preset.font_size_min
    form.font_size_max = preset.font_size_max
    form.font_size_step = preset.font_size_step
    form.line_height_factor = preset.line_height_factor
    applyStyleScope()
  } catch (err: any) {
    loadError.value = err?.data?.error || err?.message || String(err)
  } finally {
    loading.value = false
  }
}

async function save() {
  saving.value = true
  try {
    if (readonly.value) {
      const changes = Object.fromEntries(styleKeys.filter((key) => form[key] !== styleBaseline.value[key]).map((key) => [key, form[key]]))
      if (Object.keys(changes).length) await $api.labelPreset.updateStyle(Number(id), styleScope.value, changes)
      await load()
    } else {
      await $api.labelPreset.update(Number(id), { ...form })
    }
    $notify.add(t('form.saved', { title: t('label_presets.one') }), { type: 'success' })
  } catch (err: any) {
    $notify.add(formatApiError(err, t('form.save_failed')), { type: 'error', timer: 10 })
  } finally {
    saving.value = false
  }
}

async function resetStyle() {
  if (!readonly.value || !hasStyleOverride.value) return
  saving.value = true
  try {
    await $api.labelPreset.updateStyle(Number(id), styleScope.value, null)
    await load()
    $notify.add(t('form.saved', { title: t('label_presets.one') }), { type: 'success' })
  } catch (err: any) {
    $notify.add(formatApiError(err, t('form.save_failed')), { type: 'error', timer: 10 })
  } finally {
    saving.value = false
  }
}

onMounted(load)
</script>

<style scoped>
.page-title {
  margin: 0 0 20px;
  font-size: 18px;
  color: var(--text-secondary);
}

.loading,
.error {
  color: var(--text-muted);
  padding: 12px 0;
}

.error {
  color: var(--danger);
}

.edit-form {
  width: 100%;
}

.edit-tabs {
  margin: 14px 0 20px;
}

.readonly-notice {
  margin-bottom: 6px;
  padding: 10px 14px;
  font-size: 13px;
  color: var(--note-ink);
  background: var(--note-bg);
  border: 1px solid var(--note);
  border-radius: 6px;
}

/* Обёртка только ради disabled: рамки и отступы задаёт вложенный
   .fieldset, свой border/padding сбросили бы. */
.fieldset-plain {
  border: 0;
  padding: 0;
  margin: 0;
  min-width: 0;
}

.fieldset {
  border: 1px solid var(--border);
  border-radius: 4px;
  padding: 12px 16px;
  margin-bottom: 16px;
}

.legend {
  font-size: 13px;
  color: var(--text-muted);
  padding: 0 6px;
}

.field {
  display: block;
  margin-bottom: 10px;
}

.field-half {
  flex: 1;
}

.field-row {
  display: flex;
  gap: 10px;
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

.field-input:disabled,
.field-select:disabled {
  opacity: 0.55;
  cursor: default;
}

.field-check {
  display: flex;
  align-items: center;
  gap: 8px;
}

.field-check .field-label {
  margin-bottom: 0;
}

.field-checkbox {
  width: 18px;
  height: 18px;
  flex-shrink: 0;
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

.btn-save:disabled {
  opacity: 0.5;
  cursor: default;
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
  .field-row {
    flex-wrap: wrap;
  }

  .field-half {
    flex: 1 1 100%;
  }

  .form-actions {
    flex-wrap: wrap;
  }
}
</style>
