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
        <p v-if="remoteImages" class="warning">{{ t('system.s3_image_backup_pending') }}</p>
        <BackupOptionsFields :options="options" :disabled="busy" /><button
          class="btn-confirm"
          :disabled="busy || (remoteImages && options.include_images)"
          @click="create"
          >{{ busy ? t('system.busy') : t('system.create') }}</button
        >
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
const remoteImages = computed(() => settings.value?.config.images.type === 's3')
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
  try {
    const r = await systemJSON<{ name: string }>('backups', jsonBody('POST', { ...options }))
    message.value = t('system.backup_created') + ': ' + r.name
    await list()
  } catch (e) {
    showError(e)
  } finally {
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
</style>
