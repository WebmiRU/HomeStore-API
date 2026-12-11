<template>
  <main class="backups-page">
    <div class="head"
      ><h3>{{ t('nav.backups') }}</h3
      ><NuxtLink to="/options?tab=backup">{{ t('system.open_settings') }}</NuxtLink></div
    >
    <p v-if="error" class="error" role="alert">{{ error }}</p
    ><p v-if="message" class="notice" role="status">{{ message }}</p>
    <p v-if="loading">{{ t('system.loading') }}</p
    ><p v-else-if="!settings">{{ t('system.denied') }}</p>
    <template v-else>
      <section>
        <h4>{{ t('system.create') }}</h4
        ><p class="hint">{{ t('system.configured_destination') }}: {{ destination }}</p>
        <BackupOptionsFields :options="options" :disabled="busy" /><button
          class="btn-confirm"
          :disabled="busy"
          @click="create"
          >{{ busy ? t('system.busy') : t('system.create') }}</button
        >
        <div v-if="progressVisible" class="backup-progress" role="status" aria-live="polite">
          <div class="head">
            <strong>{{ t('system.backup_progress') }}</strong>
            <span>{{ completedSteps }} / {{ stages.length }}</span>
          </div>
          <progress :value="completedSteps" :max="stages.length" :aria-label="t('system.backup_progress')" />
          <ol class="backup-stages">
            <li v-for="stage in stages" :key="stage" :class="{ active: stage === currentStage, failed: stage === currentStage && progressFailed }">
              <span class="stage-status" aria-hidden="true">{{ stageMark(stage) }}</span>
              <span>{{ t('system.backup_stage_' + stage) }}</span>
              <small v-if="progress[stage] && progress[stage]!.total > 1">{{ progress[stage]!.done }} / {{ progress[stage]!.total }}</small>
              <small v-else-if="progress[stage]?.total === 0">{{ t('system.backup_skipped') }}</small>
            </li>
          </ol>
          <progress v-if="currentStage && busy && progress[currentStage]?.total === 1 && progress[currentStage]?.done === 0" :aria-label="t('system.backup_stage_' + currentStage)" />
        </div>
      </section>
      <section>
        <div class="head"
          ><h4>{{ t('system.archive_list') }}</h4
          ><button class="btn-plain" :disabled="busy" @click="reload">{{
            t('system.refresh')
          }}</button></div
        >
        <p v-if="!entries.length" class="hint">{{ t('system.no_backups') }}</p>
        <div v-for="entry in entries" :key="entry.name" class="archive"
          ><div
            ><strong>{{ entry.name }}</strong
            ><p class="hint"
              >{{ new Date(entry.modified).toLocaleString() }} · {{ size(entry.size) }}</p
            ></div
          ><button class="btn-plain" :disabled="busy" @click="download(entry)">{{
            t('system.download')
          }}</button></div
        >
      </section>
      <section>
        <h4>{{ t('system.restore') }}</h4
        ><p class="warning">{{ t('system.restore_warning') }}</p>
        <label class="field"
          ><span>{{ t('system.file') }}</span
          ><input type="file" accept=".zip,application/zip" :disabled="busy" @change="chooseFile"
        /></label>
        <label
          ><input v-model="restoreConfig" :disabled="busy" type="checkbox" />
          {{ t('system.restore_config') }}</label
        >
        <p v-if="restoreConfig" class="hint">{{ t('system.config_restore_hint') }}</p>
        <label
          ><input v-model="confirmed" :disabled="busy" type="checkbox" />
          {{ t('system.confirm_checked') }}</label
        >
        <button class="btn-confirm" :disabled="busy || !file || !confirmed" @click="restore">{{
          t('system.restore_button')
        }}</button>
      </section>
    </template>
  </main>
</template>
<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue'
import {
  systemJSON,
  systemRequest,
  jsonBody,
  type BackupOptions,
  type BackupEntry,
  type SettingsResponse,
} from '~/utils/systemApi'
const { t } = useI18n()
const settings = ref<SettingsResponse | null>(null),
  entries = ref<BackupEntry[]>([]),
  file = ref<File | null>(null)
const loading = ref(true),
  busy = ref(false),
  confirmed = ref(false),
  restoreConfig = ref(false)
const error = ref(''),
  message = ref('')
const options = reactive<BackupOptions>({
  include_images: true,
  include_config: true,
  include_db_credentials: false,
  include_s3_credentials: false,
})
const stages = ['prepare', 'database', 'images', 'config', 'archive', 'publish'] as const
type Stage = (typeof stages)[number]
type Progress = { done: number; total: number }
const progress = ref<Partial<Record<Stage, Progress>>>({})
const currentStage = ref<Stage | null>(null)
const progressVisible = ref(false)
const progressFailed = ref(false)
const completedSteps = computed(() => stages.filter((s) => {
  const p = progress.value[s]
  return p !== undefined && p.done >= p.total
}).length)
function stageMark(s: Stage) {
  const p = progress.value[s]
  if (s === currentStage.value && progressFailed.value) return '×'
  if (p && p.done >= p.total) return p.total === 0 ? '–' : '✓'
  return s === currentStage.value ? '●' : '○'
}
const destination = computed(() => {
  const c = settings.value?.config
  return c?.backup.type === 's3'
    ? (c.s3.find((p) => p.id === c.backup.s3_id)?.name ?? 'S3')
    : (c?.backup.path ?? '')
})
function size(n: number) {
  return n < 1024
    ? n + ' B'
    : n < 1048576
      ? (n / 1024).toFixed(1) + ' KB'
      : (n / 1048576).toFixed(1) + ' MB'
}
function showError(e: unknown) {
  error.value = e instanceof Error ? e.message : t('system.error')
}
async function list() {
  entries.value = await systemJSON<BackupEntry[]>('backups')
}
async function reload() {
  busy.value = true
  error.value = ''
  try {
    await list()
  } catch (e) {
    showError(e)
  } finally {
    busy.value = false
  }
}
async function load() {
  try {
    settings.value = await systemJSON<SettingsResponse>('settings')
    const b = settings.value.config.backup
    options.include_images = b.include_images
    options.include_config = b.include_config
    options.include_db_credentials = b.include_db_credentials
    options.include_s3_credentials = b.include_s3_credentials
    await list()
  } catch (e) {
    showError(e)
  } finally {
    loading.value = false
  }
}
async function create() {
  busy.value = true
  error.value = ''
  message.value = ''
  progress.value = {}
  currentStage.value = null
  progressFailed.value = false
  progressVisible.value = true
  let reader: ReadableStreamDefaultReader<Uint8Array> | undefined
  try {
    const response = await systemRequest('backups/progress', jsonBody('POST', { ...options }))
    if (!response.body) throw new Error(t('system.backup_stream_lost'))
    reader = response.body.getReader()
    const decoder = new TextDecoder()
    let pending = ''
    let name = ''
    const process = (line: string) => {
      if (!line.trim()) return
      const event = JSON.parse(line)
      if (event.type === 'error') throw new Error(event.message || t('system.error'))
      if (event.type === 'result' && typeof event.name === 'string') name = event.name
      if (event.type === 'progress' && stages.includes(event.stage)) {
        const stage = event.stage as Stage
        progress.value[stage] = { done: event.done, total: event.total }
        currentStage.value = stage
      }
    }
    while (true) {
      const { done, value } = await reader.read()
      pending += decoder.decode(value, { stream: !done })
      const lines = pending.split('\n')
      pending = lines.pop() ?? ''
      for (const line of lines) process(line)
      if (pending.length > 65536) throw new Error(t('system.backup_stream_lost'))
      if (done) break
    }
    process(pending)
    if (!name) throw new Error(t('system.backup_stream_lost'))
    currentStage.value = null
    message.value = t('system.backup_created') + ': ' + name
    await list()
  } catch (e) {
    progressFailed.value = true
    showError(e)
  } finally {
    if (reader) {
      await reader.cancel().catch(() => {})
      reader.releaseLock()
    }
    busy.value = false
  }
}
async function download(entry: BackupEntry) {
  busy.value = true
  error.value = ''
  try {
    const r = await systemRequest('backups/' + encodeURIComponent(entry.name))
    const url = URL.createObjectURL(await r.blob())
    const a = document.createElement('a')
    a.href = url
    a.download = entry.name
    document.body.appendChild(a)
    a.click()
    a.remove()
    setTimeout(() => URL.revokeObjectURL(url), 1000)
  } catch (e) {
    showError(e)
  } finally {
    busy.value = false
  }
}
function chooseFile(e: Event) {
  file.value = (e.target as HTMLInputElement).files?.[0] ?? null
  confirmed.value = false
}
async function restore() {
  if (!file.value || !confirmed.value || !window.confirm(t('system.confirm_restore'))) return
  busy.value = true
  error.value = ''
  message.value = ''
  try {
    const r = await systemJSON<{
      data_restored: boolean
      config_saved: boolean
      reauthenticate: boolean
    }>('backups/restore?confirm=replace&restore_config=' + restoreConfig.value, {
      method: 'POST',
      headers: { 'Content-Type': 'application/zip' },
      body: file.value,
    })
    if (r.data_restored) {
      window.alert(
        t(
          r.config_saved
            ? r.reauthenticate
              ? 'system.restored'
              : 'system.local_restored'
            : 'system.config_not_saved',
        ),
      )
      localStorage.removeItem('home-store-token')
      localStorage.removeItem('home-store-user-id')
      window.location.assign(r.reauthenticate ? '/login' : '/')
    }
  } catch (e) {
    showError(e)
  } finally {
    busy.value = false
  }
}
onMounted(load)
</script>
<style scoped>
label:has(> input[type='checkbox']) {
  display: flex;
  align-items: center;
  gap: 10px;
}

.backups-page {
  max-width: 900px;
  display: grid;
  gap: 16px;
}
section {
  border: 1px solid var(--border);
  border-radius: 6px;
  background: var(--bg-sunken);
  padding: 18px;
  display: grid;
  gap: 14px;
}
h3,
h4,
p {
  margin: 0;
}
.head,
.archive {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}
.archive {
  border-top: 1px solid var(--border);
  padding-top: 12px;
  overflow-wrap: anywhere;
}
.field {
  display: grid;
  gap: 5px;
}
.hint {
  color: var(--text-muted);
  font-size: 14px;
}
.error,
.warning {
  color: var(--danger);
}
.notice {
  color: var(--success);
}
button {
  justify-self: start;
}
.backup-progress {
  display: grid;
  gap: 8px;
  padding: 12px;
  border: 1px solid var(--border);
  border-radius: 6px;
}
.backup-progress progress {
  width: 100%;
  accent-color: var(--accent);
}
.backup-stages {
  list-style: none;
  padding: 0;
  margin: 0;
  display: grid;
  gap: 6px;
}
.backup-stages li {
  display: flex;
  gap: 8px;
  align-items: baseline;
}
.backup-stages li small {
  margin-left: auto;
  color: var(--text-muted);
}
.stage-status { width: 20px; text-align: center; }
.backup-stages .active { font-weight: 600; }
.backup-stages .active .stage-status { color: var(--accent); }
.backup-stages .failed .stage-status { color: var(--danger); }
</style>
