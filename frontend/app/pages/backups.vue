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
        <BackupOptionsFields :options="options" :disabled="blocked" /><button
          class="btn-confirm"
          :disabled="blocked"
          @click="create"
          >{{ blocked ? t('system.busy') : t('system.create') }}</button
        >
        <h4>{{ t('system.backup_jobs') }}</h4>
        <p v-if="!jobs.length" class="hint">{{ t('system.backup_no_jobs') }}</p>
        <div class="job-list">
          <button v-for="job in visibleJobs" :key="job.id" type="button" class="btn-plain job-row"
            :aria-pressed="selected === job.id" @click="selected = job.id">
            <span>{{ new Date(job.created_at).toLocaleString() }}</span>
            <strong>{{ t('system.backup_job_' + job.status) }}</strong>
            <small v-if="job.update" class="update-job-tag">{{ t('updates.before_update') }}: {{ job.source_version }} → {{ job.update.version }}</small>
            <small v-if="job.name">{{ job.name }}</small>
          </button>
        </div>
        <TablePagination selectable-size :page="jobsPage" :last-page="jobsLast" :size="jobsSize" @go="goJobs" @size="resizeJobs" />
        <div v-if="selectedJob" class="head">
          <span>{{ t('system.backup_job_' + selectedJob.status) }}</span>
          <button v-if="selectedJob.can_cancel" class="btn-plain" :disabled="busy" @click="jobAction('cancel')">{{ t('system.backup_cancel') }}</button>
          <button v-if="retryable.includes(selectedJob.status)" class="btn-plain" :disabled="blocked" @click="jobAction('retry')">{{ t('system.backup_retry') }}</button>
        </div>
        <BackupArchiveReceipt v-if="selectedJob?.update && selectedJob.receipt" :job="selectedJob" />
        <p v-if="selectedJob?.error" class="error">{{ selectedJob.error }}</p>
        <p v-if="retryable.includes(selectedJob?.status ?? '')" class="hint">{{ t('system.backup_retry_hint') }}</p>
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
          <progress v-if="currentStage && hasActive && progress[currentStage]?.total === 1 && progress[currentStage]?.done === 0" :aria-label="t('system.backup_stage_' + currentStage)" />
        </div>
      </section>
      <section>
        <div class="head"
          ><h4>{{ t('system.archive_list') }}</h4
          ><button class="btn-plain" :disabled="blocked" @click="reload">{{
            t('system.refresh')
          }}</button></div
        >
        <p v-if="!entries.length" class="hint">{{ t('system.no_backups') }}</p>
        <div v-for="entry in visibleEntries" :key="entry.name" class="archive"
          ><div
            ><strong>{{ entry.name }}</strong
            ><p class="hint"
              >{{ new Date(entry.modified).toLocaleString() }} · {{ size(entry.size) }}</p
            ></div
          ><button class="btn-plain" :disabled="blocked" @click="download(entry)">{{
            t('system.download')
          }}</button></div
        >
        <TablePagination selectable-size :page="entriesPage" :last-page="entriesLast" :size="entriesSize" @go="goEntries" @size="resizeEntries" />
      </section>
      <section>
        <h4>{{ t('system.restore') }}</h4
        ><p class="warning">{{ t('system.restore_warning') }}</p>
        <label class="field"
          ><span>{{ t('system.file') }}</span
          ><input type="file" accept=".zip,application/zip" :disabled="blocked" @change="chooseFile"
        /></label>
        <label
          ><input v-model="restoreConfig" :disabled="blocked" type="checkbox" />
          {{ t('system.restore_config') }}</label
        >
        <p v-if="restoreConfig" class="hint">{{ t('system.config_restore_hint') }}</p>
        <label
          ><input v-model="confirmed" :disabled="blocked" type="checkbox" />
          {{ t('system.confirm_checked') }}</label
        >
        <button class="btn-confirm" :disabled="blocked || !file || !confirmed" @click="restore">{{
          t('system.restore_button')
        }}</button>
      </section>
    </template>
  </main>
</template>
<script setup lang="ts">
import { computed, onMounted, onUnmounted, reactive, ref } from 'vue'
import {
  systemJSON,
  systemRequest,
  jsonBody,
  type BackupOptions,
  type BackupEntry,
  type BackupJob,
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
const jobs = ref<BackupJob[]>([])
const {size:jobsSize,last:jobsLast,page:jobsPage,visible:visibleJobs,go:goJobs,resize:resizeJobs}=useLocalPagination(jobs)
const {size:entriesSize,last:entriesLast,page:entriesPage,visible:visibleEntries,go:goEntries,resize:resizeEntries}=useLocalPagination(entries)
const selected = ref<string | null>(null)
const active = ['queued', 'running', 'cancelling']
const retryable = ['cancelled', 'failed', 'interrupted']
const selectedJob = computed(() => jobs.value.find(job => job.id === selected.value))
const hasActive = computed(() => jobs.value.some(job => active.includes(job.status)))
const blocked = computed(() => busy.value || hasActive.value)
const progress = computed(() => selectedJob.value?.progress ?? {})
const currentStage = computed(() => selectedJob.value?.stage ?? null)
const progressVisible = computed(() => !!selectedJob.value)
const progressFailed = computed(() => retryable.includes(selectedJob.value?.status ?? ''))
let timer: ReturnType<typeof setInterval> | undefined
let polling = false
let disposed = false
let jobGeneration = 0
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
  const generation = jobGeneration
  const next = await systemJSON<BackupEntry[]>('backups')
  if (!disposed && generation === jobGeneration) entries.value = next
}
async function reload() {
  if (blocked.value || disposed) return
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
    await pollJobs()
    if (!hasActive.value) await list()
  } catch (e) {
    showError(e)
  } finally {
    loading.value = false
  }
}
async function pollJobs() {
  if (polling || disposed || busy.value) return
  const generation = jobGeneration
  polling = true
  try {
    const wasActive = hasActive.value
    const next = await systemJSON<BackupJob[]>('backups/jobs')
    if (disposed || generation !== jobGeneration || busy.value) return
    jobs.value = next
    if (!next.some(job => job.id === selected.value)) {
      selected.value = next.find(job => active.includes(job.status))?.id ?? next[0]?.id ?? null
    }
    if (wasActive && !hasActive.value) await list()
  } catch (e) {
    if (!disposed && generation === jobGeneration && !busy.value) showError(e)
  } finally {
    polling = false
  }
}
function selectJob(job: BackupJob) {
  if (disposed) return
  jobGeneration++
  jobs.value = [job, ...jobs.value.filter(old => old.id !== job.id)]
  selected.value = job.id
}
async function create() {
  if (blocked.value || disposed) return
  jobGeneration++
  busy.value = true
  error.value = ''
  message.value = ''
  try {
    selectJob(await systemJSON<BackupJob>('backups/jobs', jsonBody('POST', { ...options })))
  } catch (e) {
    showError(e)
  } finally {
    busy.value = false
    await pollJobs()
  }
}
async function jobAction(action: 'cancel' | 'retry') {
  const job = selectedJob.value
  if (!job || busy.value || disposed || (action === 'cancel' ? !job.can_cancel : !retryable.includes(job.status) || hasActive.value)) return
  jobGeneration++
  busy.value = true
  error.value = ''
  try {
    selectJob(await systemJSON<BackupJob>('backups/jobs/' + encodeURIComponent(job.id) + '/' + action, { method: 'POST' }))
  } catch (e) {
    showError(e)
  } finally {
    busy.value = false
    await pollJobs()
  }
}
async function download(entry: BackupEntry) {
  if (blocked.value || disposed) return
  busy.value = true
  error.value = ''
  try {
    const r = await systemRequest('backups/' + encodeURIComponent(entry.name))
    const blob = await r.blob()
    if (disposed) return
    const url = URL.createObjectURL(blob)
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
  if (blocked.value || disposed || !file.value || !confirmed.value || !window.confirm(t('system.confirm_restore'))) return
  const archive = file.value
  const config = restoreConfig.value
  // Never reuse a previous confirmation after an uncertain restore result.
  confirmed.value = false
  jobGeneration++
  busy.value = true
  error.value = ''
  message.value = ''
  try {
    const r = await systemJSON<{
      data_restored: boolean
      config_saved: boolean
      reauthenticate: boolean
    }>('backups/restore?confirm=replace&restore_config=' + config, {
      method: 'POST',
      headers: { 'Content-Type': 'application/zip' },
      body: archive,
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
onMounted(async () => {
  await load()
  if (!disposed && settings.value) timer = setInterval(pollJobs, 1000)
})
onUnmounted(() => {
  disposed = true
  if (timer !== undefined) clearInterval(timer)
})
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
.job-list { display: grid; gap: 5px; max-height: 250px; overflow: auto; }
.job-row { display: flex; flex-wrap: wrap; gap: 8px; width: 100%; text-align: left; }
.job-row[aria-pressed="true"] { border-color: var(--accent); }
.job-row small { overflow-wrap: anywhere; }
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
