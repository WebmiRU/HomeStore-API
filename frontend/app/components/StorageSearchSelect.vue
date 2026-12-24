<template>
  <div ref="root" class="storage-search" @focusout="onFocusOut">
    <span :id="labelId">{{ label }}</span>
    <button ref="trigger" class="storage-trigger" type="button" :disabled="disabled"
      :aria-expanded="open" :aria-controls="panelId" :aria-labelledby="labelId + ' ' + valueId"
      @click="toggle" @keydown.down.prevent="show" @keydown.escape="onTriggerEscape">
      <span :id="valueId" :class="{ placeholder: !selected }">{{ selected?.path ?? t('placement.choose') }}</span>
      <span aria-hidden="true" class="chevron" :class="{ expanded: open }"></span>
    </button>
    <div v-if="open" :id="panelId" class="storage-panel">
      <input ref="searchInput" v-model="query" type="search" role="combobox"
        :aria-label="t('placement.filter')" :placeholder="t('placement.filter')"
        aria-autocomplete="list" aria-expanded="true" :aria-controls="listId"
        :aria-activedescendant="activeId === null ? undefined : optionId(activeId)"
        autocomplete="off" @keydown.down.prevent="step(1)" @keydown.up.prevent="step(-1)"
        @keydown.enter.prevent.stop="chooseActive" @keydown.escape.prevent.stop="hide(true)" />
      <small role="status" aria-live="polite">{{ t('main.found', { count: matches.length }) }}</small>
      <div :id="listId" class="storage-results" role="listbox" :aria-labelledby="labelId">
        <div v-for="option in matches" :id="optionId(option.id)" :key="option.id"
          role="option" :aria-selected="model === option.id" class="storage-option"
          :class="{ active: activeId === option.id, selected: model === option.id }"
          @mousedown.prevent @click="choose(option.id)">
          <div class="option-text">
            <strong>{{ option.title }}</strong>
            <small v-if="option.path !== option.title">{{ option.path }}</small>
          </div>
          <span v-if="model === option.id" aria-hidden="true" class="selection-mark">✓</span>
        </div>
        <p v-if="!matches.length" class="empty">{{ t('common.not_found') }}</p>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { useId } from 'vue'
type Option = { id: number; title: string; path: string }
const props = defineProps<{ options: Option[]; label: string; disabled?: boolean }>()
const model = defineModel<number | null>({ required: true })
const { t } = useI18n()
const id = useId()
const labelId = id + '-label', valueId = id + '-value', panelId = id + '-panel', listId = id + '-list'
const optionId = (idValue: number) => id + '-option-' + idValue
const root = ref<HTMLElement>()
const trigger = ref<HTMLButtonElement>()
const searchInput = ref<HTMLInputElement>()
const open = ref(false)
const query = ref('')
const activeId = ref<number | null>(null)
const selected = computed(() => props.options.find(option => option.id === model.value))
const sorted = computed(() => [...props.options].sort((a, b) => a.path.localeCompare(b.path, undefined, { numeric: true })))
const matches = computed(() => {
  const words = query.value.toLocaleLowerCase().trim().split(/\s+/).filter(Boolean)
  return sorted.value.filter(option => words.every(word => (option.title + ' ' + option.path).toLocaleLowerCase().includes(word)))
})

function scrollActive() {
  nextTick(() => {
    if (!open.value || activeId.value === null) return
    document.getElementById(optionId(activeId.value))?.scrollIntoView({ block: 'nearest' })
  })
}
function show() {
  if (props.disabled || open.value) return
  query.value = ''
  activeId.value = selected.value?.id ?? matches.value[0]?.id ?? null
  open.value = true
  nextTick(() => searchInput.value?.focus())
  scrollActive()
}
function hide(restoreFocus = false) {
  if (!open.value) return
  open.value = false
  if (restoreFocus) nextTick(() => trigger.value?.focus())
}
function toggle() { if (open.value) hide(true); else show() }
function onTriggerEscape(event: KeyboardEvent) {
  if (!open.value) return
  event.preventDefault(); event.stopPropagation(); hide(true)
}
function onFocusOut(event: FocusEvent) {
  if (event.relatedTarget instanceof Node && root.value?.contains(event.relatedTarget)) return
  hide()
}
function choose(idValue: number) {
  if (props.disabled || !matches.value.some(option => option.id === idValue)) return
  model.value = idValue
  hide(true)
}
function chooseActive() { if (activeId.value !== null) choose(activeId.value) }
function step(delta: number) {
  if (!matches.value.length) return
  const index = matches.value.findIndex(option => option.id === activeId.value)
  const next = index < 0 ? (delta > 0 ? 0 : matches.value.length - 1) : Math.max(0, Math.min(matches.value.length - 1, index + delta))
  activeId.value = matches.value[next]?.id ?? null
  scrollActive()
}
watch(query, () => { activeId.value = matches.value[0]?.id ?? null; scrollActive() })
watch(matches, options => {
  if (!options.some(option => option.id === activeId.value)) activeId.value = options[0]?.id ?? null
})
watch(() => props.disabled, disabled => { if (disabled) hide() })
</script>

<style scoped>
.storage-search { display: grid; gap: 8px; min-width: 0; }
.storage-trigger, .storage-panel input {
  width: 100%; min-width: 0; box-sizing: border-box; padding: 8px;
  font: inherit; color: var(--text); background: var(--bg-elevated);
  border: 1px solid var(--border-strong); border-radius: 5px;
}
.storage-trigger { display: flex; align-items: center; justify-content: space-between; gap: 12px; text-align: left; cursor: pointer; }
.storage-trigger > span:first-child { overflow-wrap: anywhere; }
.storage-trigger:disabled { opacity: .5; cursor: not-allowed; }
.storage-trigger:focus-visible, .storage-panel input:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
.placeholder, small { color: var(--text-muted); }
.chevron { width: 8px; height: 8px; flex: 0 0 8px; border-right: 2px solid currentColor; border-bottom: 2px solid currentColor; transform: rotate(45deg); margin-right: 3px; }
.chevron.expanded { transform: rotate(225deg); }
.storage-panel { display: grid; gap: 8px; border: 1px solid var(--border-strong); border-radius: 6px; padding: 8px; min-width: 0; background: var(--bg); }
.storage-results { max-height: min(250px, 34dvh); overflow-y: auto; overscroll-behavior: contain; border: 1px solid var(--border-strong); border-radius: 4px; }
.storage-option { display: flex; gap: 8px; align-items: center; justify-content: space-between; padding: 8px; cursor: pointer; border-bottom: 1px solid var(--border-strong); border-left: 3px solid transparent; }
.storage-option:last-child { border-bottom: 0; }
.storage-option.active, .storage-option:hover { background: var(--bg-hover); }
.storage-option.active { border-left-color: var(--accent); }
.storage-option.selected { background: var(--accent-bg); color: var(--accent-ink); }
.option-text { min-width: 0; overflow-wrap: anywhere; }
.option-text small { display: block; margin-top: 2px; }
.selection-mark { flex-shrink: 0; font-weight: bold; color: var(--accent-ink); }
.empty { padding: 12px 8px; margin: 0; color: var(--text-muted); }
</style>
