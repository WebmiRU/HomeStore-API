<template>
  <div class="mass-btn-wrap" ref="rootEl" @keydown.esc="closeFromKeyboard">
    <button v-if="totalCount > 0" type="button" class="mass-btn" :aria-expanded="open" :disabled="busy !== null" @click.stop="toggle">
      {{ t('label_lists.add_to_labels', { count: totalCount }) }}
    </button>

    <div v-if="open" class="mass-dropdown" @click.stop>
      <div v-if="loading" class="mass-loading">{{ t('form.loading') }}</div>
      <template v-else-if="lists.length === 0">
        <div class="mass-empty">{{ t('label_lists.no_lists') }}</div>
      </template>
      <template v-else>
        <button
          v-for="list in lists"
          :key="list.id"
          type="button"
          class="mass-item"
          :disabled="busy !== null"
          @click="addToList(list)"
        >
          <span class="mass-item-title">{{ list.title }}</span>
        </button>
      </template>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, computed, onMounted, onBeforeUnmount, watch } from 'vue'
import { formatApiError } from '~/composables/formatApiError'
import type { LabelListResponse } from '~/repository/modules/labelList'

const props = defineProps<{
  itemIds: number[]
  storeIds: number[]
}>()

const emit = defineEmits<{
  done: []
}>()

const { $api, $notify } = useNuxtApp()
const { t } = useI18n()
const { notifyLabelQueues } = useLabelQueueNotice()

const rootEl = ref<HTMLElement | null>(null)
const open = ref(false)
const loading = ref(true)
const lists = ref<LabelListResponse[]>([])
const busy = ref<number | null>(null)
let generation = 0
let alive = true
watch(() => [props.itemIds.join(','), props.storeIds.join(',')], () => { open.value = false; generation++ }, {flush:'sync'})

const totalCount = computed(() => props.itemIds.length + props.storeIds.length)

function closeFromKeyboard(event: KeyboardEvent) {
  if (!open.value) return
  event.preventDefault()
  event.stopPropagation()
  open.value = false
  rootEl.value?.querySelector('button')?.focus()
}

function toggle() {
  if (busy.value !== null) return
  if (open.value) {
    open.value = false
    return
  }
  open.value = true
  void loadLists()
}

async function loadLists() {
  const current = ++generation
  loading.value = true
  lists.value = []
  try {
    const result = await $api.labelList.all()
    if (alive && generation === current) lists.value = result
  } catch {
    $notify.add(t('label_lists.load_failed'), { type: 'error', timer: 5 })
  } finally {
    if (generation === current) loading.value = false
  }
}

async function addToList(list: LabelListResponse) {
  if (busy.value !== null || !open.value || loading.value || !totalCount.value) return
  const items = [...props.itemIds]
  const stores = [...props.storeIds]
  const current = generation
  busy.value = list.id

  try {
    await $api.labelList.attachBatch(list.id, items, stores)
    await notifyLabelQueues([list.id])
    open.value = false
    if (alive && generation === current) emit('done')
  } catch (err) {
    $notify.add(formatApiError(err, t('label_lists.add_failed')), { type: 'error', timer: 10 })
  } finally {
    busy.value = null
  }
}

function onClickOutside(e: MouseEvent) {
  if (rootEl.value && !rootEl.value.contains(e.target as Node)) {
    open.value = false
  }
}

onMounted(() => {
  document.addEventListener('click', onClickOutside)
})

onBeforeUnmount(() => {
  alive = false
  generation++
  document.removeEventListener('click', onClickOutside)
})
</script>

<style scoped>
.mass-btn-wrap {
  position: relative;
  display: inline-block;
}

.mass-btn {
  padding: 6px 16px;
  font-size: 14px;
  font-family: inherit;
  background: var(--success);
  color: var(--success-contrast);
  font-weight: 600;
  border: 1px solid var(--success);
  border-radius: 4px;
  cursor: pointer;
  white-space: nowrap;
}

.mass-btn:hover:not(:disabled),
.mass-btn:focus-visible {
  background: var(--success-hover);
  color: var(--success-contrast);
}
.mass-btn:disabled {
  opacity: .55;
  cursor: default;
}

.mass-dropdown {
  position: absolute;
  top: 100%;
  right: 0;
  margin-top: 4px;
  min-width: 220px;
  max-width: calc(100vw - 40px);
  max-height: 280px;
  overflow-y: auto;
  background: var(--bg);
  border: 1px solid var(--border-strong);
  border-radius: 6px;
  box-shadow: 0 8px 24px color-mix(in srgb, var(--bg-sunken) 50%, transparent);
  z-index: 100;
  padding: 4px 0;
}

.mass-loading,
.mass-empty {
  padding: 10px 14px;
  font-size: 13px;
  color: var(--text-dim);
}

.mass-item {
  width: 100%;
  border: 0;
  background: transparent;
  text-align: left;
  font-family: inherit;
  padding: 8px 14px;
  font-size: 13px;
  color: var(--text-secondary);
  cursor: pointer;
  transition: background 0.1s;
}

.mass-item:is(:hover, :focus-visible):not(:disabled) {
  background: var(--bg-elevated);
}

.mass-item:disabled {
  opacity: 0.5;
  cursor: wait;
}

.mass-item-title {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>
