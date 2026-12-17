<template>
  <div class="label-membership" :aria-busy="loading || busy">
    <p class="hint">{{ t(target ? 'label_lists.membership_immediate' : 'label_lists.membership_create') }}</p>
    <p v-if="readonly" class="hint">{{ t('label_lists.membership_owner') }}</p>
    <template v-else>
      <p v-if="loading">{{ t('form.loading') }}</p>
      <div v-else-if="error" role="alert">
        <p>{{ error }}</p>
        <button type="button" class="retry" @click="load">{{ t('label_lists.membership_refresh') }}</button>
      </div>
      <template v-else>
        <p v-if="!choices.length">{{ t('label_lists.no_lists') }}</p>
        <label v-for="row in choices" :key="row.id" class="membership-row">
          <input type="checkbox" :checked="selected(row)" :disabled="busy || disabled"
            @change="toggle(row, $event)" />
          <span>{{ row.title }}</span>
          <NuxtLink v-if="target" :to="'/label-lists/' + row.id" @click.stop>{{ t('label_lists.membership_open') }}</NuxtLink>
        </label>
        <NuxtLink to="/label-lists">{{ t('label_lists.membership_manage') }}</NuxtLink>
      </template>
    </template>
  </div>
</template>

<script setup lang="ts">
import { ref, watch, onBeforeUnmount } from 'vue'
import type { LabelListChoice } from '~/repository/modules/labelList'

const props = withDefaults(defineProps<{
  kind: 'item' | 'store'
  target?: number
  modelValue?: number[]
  readonly?: boolean
  disabled?: boolean
}>(), { modelValue: () => [], readonly: false, disabled: false })
const emit = defineEmits<{ 'update:modelValue': [number[]] }>()
const { $api, $notify } = useNuxtApp()
const { t } = useI18n()
const { notifyLabelQueues } = useLabelQueueNotice()
const choices = ref<LabelListChoice[]>([])
const loading = ref(false)
const busy = ref(false)
const error = ref('')
let generation = 0

function selected(row: LabelListChoice) {
  return props.target ? row.selected : props.modelValue.includes(row.id)
}
async function load() {
  const request = ++generation
  choices.value = []
  error.value = ''
  if (props.readonly) { loading.value = false; return }
  loading.value = true
  try {
    const rows = await $api.labelList.choices(props.kind, props.target)
    if (request === generation) choices.value = rows
  } catch (e) {
    if (request === generation) error.value = formatApiError(e, t('label_lists.load_failed'))
  } finally {
    if (request === generation) loading.value = false
  }
}
async function toggle(row: LabelListChoice, event: Event) {
  const input = event.target as HTMLInputElement
  const checked = input.checked
  if (busy.value || props.disabled || props.readonly || loading.value) { input.checked = selected(row); return }
  if (!props.target) {
    emit('update:modelValue', checked ? [...new Set([...props.modelValue, row.id])] : props.modelValue.filter(id => id !== row.id))
    return
  }
  const request = generation
  const target = props.target
  const kind = props.kind
  busy.value = true
  try {
    if (kind === 'store') {
      if (checked) await $api.labelList.attachStore(row.id, target)
      else await $api.labelList.detachStore(row.id, target)
    } else {
      if (checked) await $api.labelList.attachItem(row.id, target)
      else await $api.labelList.detachItem(row.id, target)
    }
    if (request === generation) row.selected = checked
    if (checked) await notifyLabelQueues([row.id])
  } catch (e) {
    if (request === generation) {
      input.checked = row.selected
      $notify.add(formatApiError(e, t('form.save_failed')), { type: 'error', timer: 10 })
      await load()
    }
  } finally { busy.value = false }
}
watch(() => [props.kind, props.target, props.readonly], load, { immediate: true })
onBeforeUnmount(() => { generation++ })
</script>

<style scoped>
.label-membership { display: flex; flex-direction: column; gap: 12px; }
.hint { color: var(--text-muted); font-size: 13px; margin: 0; }
.membership-row { display: flex; align-items: center; gap: 12px; padding: 10px 0; border-bottom: 1px solid var(--border); cursor: pointer; }
.membership-row input { accent-color: var(--accent); width: 18px; height: 18px; flex-shrink: 0; }
.membership-row span { flex: 1; overflow-wrap: anywhere; }
.membership-row a { font-size: 13px; }
.retry { color: var(--text); background: var(--bg-elevated); border: 1px solid var(--border-strong); padding: 6px 12px; border-radius: 4px; cursor: pointer; }
</style>
