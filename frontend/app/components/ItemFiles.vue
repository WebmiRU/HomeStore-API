<template>
  <div class="item-files">
    <div v-if="!readonly" class="file-toolbar">
      <label class="file-picker" :class="{ disabled: busy }">
        {{ t('files.add') }}
        <input type="file" multiple :disabled="busy" @change="pick" />
      </label>
      <span>{{ t('files.limit') }}</span>
    </div>
    <div v-if="!readonly" class="drop-area" @dragover.prevent @drop.prevent="drop">
      {{ t('files.drop') }}
    </div>
    <p v-if="error" role="alert" class="file-error">{{ error }}</p>
    <p v-if="notice" role="status">{{ notice }}</p>
    <p v-if="loading">{{ t('form.loading') }}</p>
    <p v-else-if="!rows.length">{{ t('files.empty') }}</p>
    <div v-for="file in rows" :key="file.id" class="file-row">
      <div class="file-info">
        <strong>{{ file.original_name }}</strong>
        <small>{{ sizeText(file.size) }}</small>
        <template v-if="editing === file.id">
          <input v-model="draft" maxlength="1000" :placeholder="t('files.description')" :disabled="busy" @keydown.enter.prevent="saveDescription(file)" />
          <div class="file-actions">
            <button type="button" :disabled="busy" @click="saveDescription(file)">{{ t('form.save') }}</button>
            <button type="button" :disabled="busy" @click="editing = null">{{ t('form.cancel') }}</button>
          </div>
        </template>
        <span v-else-if="file.description">{{ file.description }}</span>
      </div>
      <div class="file-actions">
        <button v-if="file.mime === 'application/pdf'" type="button" :disabled="busy" @click="preview(file)">{{ t('files.preview') }}</button>
        <button type="button" :disabled="busy" @click="download(file)">{{ t('files.download') }}</button>
        <button v-if="!readonly" type="button" :disabled="busy" @click="startEdit(file)">{{ t('files.description') }}</button>
        <button v-if="!readonly" type="button" :disabled="busy" @click="remove(file)">{{ t('common.delete') }}</button>
      </div>
    </div>
    <dialog ref="viewer" class="file-viewer" @close="closePreview">
      <div class="file-actions">
        <a v-if="previewUrl" :href="previewUrl" target="_blank" rel="noopener noreferrer">{{ t('files.open_tab') }}</a>
        <button type="button" @click="viewer?.close()">{{ t('files.close') }}</button>
      </div>
      <iframe v-if="previewUrl" :src="previewUrl" :title="t('files.preview')" sandbox="allow-scripts"></iframe>
    </dialog>
  </div>
</template>
<script setup lang="ts">
import type { ItemFile } from '~/repository/modules/itemFile'
const props = defineProps<{ itemId: number, readonly: boolean }>()
const { t } = useI18n()
const { $api } = useNuxtApp()
const rows = ref<ItemFile[]>([])
const loading = ref(true)
const busy = ref(false)
const error = ref('')
const notice = ref('')
const editing = ref<number | null>(null)
const draft = ref('')
const viewer = ref<HTMLDialogElement | null>(null)
const previewUrl = ref('')
function message(e: unknown): string {
  const x = e as { data?: { message?: string }, message?: string }
  return x?.data?.message || x?.message || t('files.error')
}
async function load() {
  loading.value = true
  try { rows.value = await $api.itemFile.list(props.itemId) }
  catch(e) { error.value = message(e) }
  finally { loading.value = false }
}
onMounted(load)
function sizeText(n: number) {
  return n < 1024 ? n + ' B' : n < 1048576 ? (n / 1024).toFixed(1) + ' KiB' : (n / 1048576).toFixed(1) + ' MiB'
}
async function add(files: File[]) {
  if (props.readonly || busy.value || !files.length) return
  busy.value = true; error.value = ''; notice.value = ''
  const errors: string[] = []
  let duplicates = 0
  for (const file of files) {
    try {
      if (!file.size || file.size > 20 * 1024 * 1024) throw new Error(t('files.limit'))
      const result = await $api.itemFile.upload(props.itemId, file)
      if (!result.attached) duplicates++
    } catch (e) { errors.push(file.name + ': ' + message(e)) }
  }
  await load()
  if (errors.length) error.value = errors.join('\n')
  if (duplicates) notice.value = t('files.duplicates') + ': ' + duplicates
  busy.value = false
}
function pick(event: Event) {
  const input = event.target as HTMLInputElement
  const files = Array.from(input.files || [])
  input.value = ''
  void add(files)
}
function drop(event: DragEvent) { void add(Array.from(event.dataTransfer?.files || [])) }
function startEdit(file: ItemFile) { editing.value = file.id; draft.value = file.description || '' }
async function saveDescription(file: ItemFile) {
  if (props.readonly || busy.value) return
  busy.value = true; error.value = ''
  try {
    const updated = await $api.itemFile.edit(props.itemId, file.id, draft.value || null)
    rows.value = rows.value.map(x => x.id === updated.id ? updated : x)
    editing.value = null
  } catch (e) { error.value = message(e) }
  finally { busy.value = false }
}
async function remove(file: ItemFile) {
  if (props.readonly || busy.value || !window.confirm(t('files.confirm_delete') + ' ' + file.original_name)) return
  busy.value = true; error.value = ''
  try {
    await $api.itemFile.remove(props.itemId, file.id)
    rows.value = rows.value.filter(x => x.id !== file.id)
  } catch (e) { error.value = message(e) }
  finally { busy.value = false }
}
async function download(file: ItemFile) {
  busy.value = true; error.value = ''
  try {
    const b = await $api.itemFile.download(props.itemId, file.id)
    const url = URL.createObjectURL(b)
    const a = document.createElement('a')
    a.href = url; a.download = file.original_name
    a.click()
    window.setTimeout(() => URL.revokeObjectURL(url), 30000)
  } catch (e) { error.value = message(e) }
  finally { busy.value = false }
}
async function preview(file: ItemFile) {
  busy.value = true; error.value = ''
  try {
    const b = await $api.itemFile.download(props.itemId, file.id)
    closePreview()
    previewUrl.value = URL.createObjectURL(new Blob([b], {type:'application/pdf'}))
    viewer.value?.showModal()
  } catch(e) { error.value = message(e) }
  finally { busy.value = false }
}
function closePreview() {
  if (previewUrl.value) URL.revokeObjectURL(previewUrl.value)
  previewUrl.value = ''
}
onBeforeUnmount(closePreview)
</script>
<style scoped>
.item-files{display:grid;gap:12px}
.file-toolbar,.file-actions{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.file-picker,.file-actions button{border:1px solid currentColor;border-radius:6px;padding:6px 12px;background:transparent;color:inherit;cursor:pointer;font:inherit}
.file-picker input{position:absolute;width:1px;height:1px;opacity:0}
.file-picker:focus-within{outline:2px solid currentColor}
.file-picker.disabled,.file-actions button:disabled{opacity:.5;cursor:default}
.drop-area{border:1px dashed currentColor;border-radius:8px;padding:18px;text-align:center;opacity:.8}
.file-row{display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:12px;padding:12px 0;border-bottom:1px solid color-mix(in srgb,currentColor 20%,transparent)}
.file-info{display:grid;gap:4px;overflow-wrap:anywhere;min-width:0;flex:1}
.file-info input{font:inherit;background:transparent;color:inherit;border:1px solid currentColor;border-radius:4px;padding:6px;max-width:100%}
.file-error{color:#d33;white-space:pre-wrap}
.file-viewer{width:min(90vw,1000px);height:85vh;padding:12px;border:1px solid currentColor;border-radius:8px;background:Canvas;color:CanvasText}
.file-viewer iframe{width:100%;height:calc(100% - 44px);border:0}
.file-viewer::backdrop{background:#0008}
</style>
