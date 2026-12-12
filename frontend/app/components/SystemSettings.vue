<template>
  <section class="system-card">
    <p v-if="loading">{{ t('system.loading') }}</p>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <form v-if="config" @submit.prevent="save">
      <fieldset :disabled="busy" class="fields">
        <template v-if="section === 'user-mode'">
          <h4>{{ t('system.mode') }}</h4>
          <label
            ><input v-model="config.single_user_mode" type="checkbox" />
            {{ t('system.single_user_mode') }}</label
          >
          <p class="hint">{{
            t(config.single_user_mode ? 'system.single_user_hint' : 'system.multi_user_hint')
          }}</p>
          <p v-if="!config.single_user_mode && activeSingleUser" class="hint"
            >{{ t('system.set_password_hint') }}
            <NuxtLink :to="'/users/' + currentUserId">{{ t('common.profile') }}</NuxtLink></p
          >
          <p class="hint">{{ t('system.mode_restart') }}</p>
        </template>
        <template v-else-if="section === 'server'">
          <h4>{{ t('system.server') }}</h4>
          <label class="field">
            <span>{{ t('system.listen_ip') }}</span>
            <input value="127.0.0.1" readonly />
          </label>
          <p class="hint">{{ t('system.listen_ip_hint') }}</p>
          <label class="field"><span>{{t('system.network_mode')}}</span>
            <select :value="config.lan_ip===null?'local':'lan'" @change="changeNetwork">
              <option value="local">{{t('system.network_local')}}</option>
              <option value="lan">{{t('system.network_lan')}}</option>
            </select>
          </label>
          <label v-if="config.lan_ip!==null" class="field"><span>{{t('system.lan_ip')}}</span>
            <select v-model="config.lan_ip" required>
              <option v-if="config.lan_ip && !networkAddresses.includes(config.lan_ip)" :value="config.lan_ip">{{ config.lan_ip }}</option>
              <option v-for="ip in networkAddresses" :key="ip" :value="ip">{{ ip === '0.0.0.0' ? ip + ' — ' + t('system.lan_all') : ip }}</option>
            </select>
          </label>
          <p v-if="config.lan_ip!==null" class="hint">{{t('system.lan_warning')}}</p>
          <div class="field"><span>{{t('system.active_urls')}}</span><a v-for="url in activeUrls" :key="url" :href="url">{{url}}</a></div>
          <label class="field"
            ><span>{{ t('system.port') }}</span
            ><input v-model.number="port" type="number" min="1" max="65535" step="1" required
          /></label>
          <p class="hint">{{ t('system.listen') }}: {{ config.listen }}</p>
          <p
            v-if="config.single_user_mode && config.lan_ip!==null"
            class="error"
            >{{ t('system.network_warning') }}</p
          >
          <label
            ><input v-model="config.console_colors" type="checkbox" />
            {{ t('system.console_colors') }}</label
          >
        </template>
        <template v-else-if="section === 'database'">
          <h4>{{ t('system.database') }}</h4
          ><p class="hint">{{ t('system.active_driver') }}: {{ activeDriver }}</p>
          <label class="field"
            ><span>{{ t('system.driver') }}</span
            ><select v-model="config.database.driver"
              ><option value="sqlite">SQLite</option
              ><option value="postgres">PostgreSQL</option></select
            ></label
          >
          <template v-if="config.database.driver === 'sqlite'">
            <label class="field"
              ><span>{{ t('system.sqlite_path') }}</span
              ><input v-model="config.database.sqlite_path" required /></label
            ><p class="hint">{{ t('system.sqlite_hint') }}</p>
          </template>
          <div v-else class="grid">
            <label class="field"
              ><span>{{ t('system.pg_host') }}</span
              ><input v-model="config.database.postgres.host" required
            /></label>
            <label class="field"
              ><span>{{ t('system.pg_port') }}</span
              ><input
                v-model.number="config.database.postgres.port"
                type="number"
                min="1"
                max="65535"
                required
            /></label>
            <label class="field"
              ><span>{{ t('system.pg_database') }}</span
              ><input v-model="config.database.postgres.database" required
            /></label>
            <label class="field"
              ><span>{{ t('system.pg_user') }}</span
              ><input v-model="config.database.postgres.user" required
            /></label>
            <label class="field"
              ><span>{{ t('system.pg_password') }}</span
              ><input
                v-model="config.database.postgres.password"
                type="password"
                autocomplete="new-password"
                :placeholder="t('system.secret_hint')"
            /></label>
            <label class="field"
              ><span>{{ t('system.ssl_mode') }}</span
              ><select v-model="config.database.postgres.ssl_mode"
                ><option v-for="mode in sslModes" :key="mode">{{ mode }}</option></select
              ></label
            >
          </div>
          <template v-if="config.database.driver === 'postgres'">
            <p class="hint">{{ t('system.pg_preflight_hint') }}</p>
            <div class="head">
              <button type="button" class="btn-plain" :disabled="busy" @click="checkPostgres">{{ t('system.pg_check') }}</button>
              <button type="button" class="btn-plain" :disabled="busy" @click="savePostgres">{{ t('system.pg_save_profile') }}</button>
            </div>
            <div class="head">
              <button type="button" class="btn-plain" :disabled="busy || !pgProfileReady || activeDriver !== 'sqlite'" @click="copyPostgres">{{ t('system.pg_copy') }}</button>
              <button type="button" class="btn-plain" :disabled="busy || !pgProfileReady" @click="exportPostgres">{{ t('system.pg_export') }}</button>
            </div>
            <p class="hint">{{ t('system.pg_transfer_hint') }}</p>
            <p v-if="pgTransferMessage" class="notice" role="status">{{ pgTransferMessage }}</p>
            <p v-if="pgCheck" role="status" class="hint">
              PostgreSQL {{ pgCheck.version }} — {{ pgCheck.columns_match ? t('system.pg_columns_match') : t('system.pg_columns_differ') }}
            </p>
            <ul v-if="pgCheck && !pgCheck.columns_match">
              <li v-for="name in pgCheck.missing_tables" :key="'table-'+name">{{ t('system.pg_missing_table') }}: {{ name }}</li>
              <li v-for="name in pgCheck.missing_columns" :key="'column-'+name">{{ t('system.pg_missing_column') }}: {{ name }}</li>
              <li v-for="name in pgCheck.extra_columns" :key="'extra-'+name">{{ t('system.pg_extra_column') }}: {{ name }}</li>
            </ul>
          </template>
          <p class="hint">{{ t('system.db_hint') }}</p>
        </template>
        <template v-else-if="section === 's3'">
          <h4>{{ t('system.s3') }}</h4>
          <p class="hint">{{ t('system.s3_profiles_only') }}</p>
          <div v-for="(profile, i) in config.s3" :key="profile.id" class="profile">
            <div class="head"
              ><strong>{{ profile.name || 'S3' }}</strong
              ><button type="button" class="btn-plain" @click="config.s3.splice(i, 1)">{{
                t('system.remove')
              }}</button></div
            >
            <div class="grid">
              <label class="field"
                ><span>{{ t('system.name') }}</span
                ><input v-model="profile.name" required
              /></label>
              <label class="field"
                ><span>{{ t('system.endpoint') }}</span
                ><input v-model="profile.endpoint" type="url" required
              /></label>
              <label class="field"
                ><span>{{ t('system.region') }}</span
                ><input v-model="profile.region" required
              /></label>
              <label class="field"
                ><span>{{ t('system.bucket') }}</span
                ><input v-model="profile.bucket" required
              /></label>
              <label class="field"
                ><span>{{ t('system.access_key') }}</span
                ><input
                  v-model="profile.access_key"
                  type="password"
                  autocomplete="new-password"
                  :placeholder="t('system.secret_hint')"
              /></label>
              <label class="field"
                ><span>{{ t('system.secret_key') }}</span
                ><input
                  v-model="profile.secret_key"
                  type="password"
                  autocomplete="new-password"
                  :placeholder="t('system.secret_hint')"
              /></label>
            </div>
            <label
              ><input v-model="profile.path_style" type="checkbox" />
              {{ t('system.path_style') }}</label
            >
            <div class="head">
              <button type="button" class="btn-plain" :disabled="storedProfiles[profile.id] !== JSON.stringify(profile)" @click="checkS3(profile.id)">
                {{ t('system.s3_check') }}
              </button>
              <small v-if="checkedProfile === profile.id && checkMessage" role="status">{{ checkMessage }}</small>
              <small v-else-if="storedProfiles[profile.id] !== JSON.stringify(profile)" class="hint">{{ t('system.s3_save_first') }}</small>
            </div>
          </div>
          <button type="button" class="btn-plain" @click="addS3">{{ t('system.add_s3') }}</button>
        </template>
        <template v-else-if="section === 'images'">
          <h4>{{ t('system.images') }}</h4
          ><StorageLocationFields :location="config.images" :profiles="config.s3" /><p
            class="hint"
            >{{ t('system.image_hint') }}</p
          >
        </template>
        <template v-else-if="section === 'backup'">
          <h4>{{ t('system.configured_destination') }}</h4
          ><StorageLocationFields :location="config.backup" :profiles="config.s3" />
          <h4>{{ t('system.backup_defaults') }}</h4
          ><BackupOptionsFields :options="config.backup" :disabled="busy" /><NuxtLink
            to="/backups"
            >{{ t('nav.backups') }}</NuxtLink
          >
        </template>
        <p v-if="section !== 'backup' && section !== 'user-mode'" class="hint">{{
          t('system.restart')
        }}</p>
        <p v-if="restartRequired" class="notice">{{ t('system.restart_required') }}</p
        ><p v-else-if="saved" class="notice">{{ t('system.saved') }}</p>
        <button type="submit" class="btn-confirm save">{{
          busy ? t('system.busy') : t('system.save')
        }}</button>
      </fieldset>
    </form>
  </section>
</template>
<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { systemJSON, systemRequest, jsonBody, type SettingsResponse, type SystemConfig } from '~/utils/systemApi'
defineProps<{ section: string }>()
const { t } = useI18n()
const { currentUserId } = useCurrentUser()
const activeSingleUser = ref(false)
const config = ref<SystemConfig | null>(null)
const busy = ref(false),
  loading = ref(true),
  saved = ref(false),
  restartRequired = ref(false)
const error = ref(''),
  activeDriver = ref('')
const storedProfiles = ref<Record<string, string>>({})
const checkedProfile = ref('')
const checkMessage = ref('')
const pgCheck = ref<{ version: string; columns_match: boolean; missing_tables: string[]; missing_columns: string[]; extra_columns: string[] } | null>(null)
const storedPostgres = ref('')
const pgTransferMessage = ref('')
const pgProfileReady = computed(() => {
  const p = config.value?.database.postgres
  return !!p && !!p.host && !!p.database && !!p.user && JSON.stringify(p) === storedPostgres.value
})
const sslModes = ['disable', 'prefer', 'require', 'verify-full']
const activeUrls=ref<string[]>([])
const networkAddresses=ref<string[]>(['0.0.0.0'])
const storedLan=ref<string|null>(null)
const storedSingle=ref(true)
function changeNetwork(e:Event){
  if(config.value)config.value.lan_ip=(e.target as HTMLSelectElement).value==='lan'?(networkAddresses.value[0] ?? '0.0.0.0'):null
}
const port = computed({
  get: () => Number(config.value?.listen.split(':').at(-1) || 8081),
  set: (value: number) => {
    if (config.value)
      config.value.listen =
        config.value.listen.slice(0, config.value.listen.lastIndexOf(':') + 1) + String(value)
  },
})
function apply(response: SettingsResponse) {
  config.value = response.config
  activeUrls.value=response.active_urls??[]
  networkAddresses.value=[...new Set((response.network_addresses??[]).filter(ip=>ip!=='0.0.0.0')), '0.0.0.0']
  storedLan.value=response.config.lan_ip??null
  storedSingle.value=response.config.single_user_mode
  storedPostgres.value = JSON.stringify(response.config.database.postgres)
  pgCheck.value = null
  pgTransferMessage.value = ''
  storedProfiles.value = Object.fromEntries(response.config.s3.map(profile => [profile.id, JSON.stringify(profile)]))
  checkedProfile.value = ''
  checkMessage.value = ''
  restartRequired.value = response.restart_required
  activeDriver.value = response.active_driver
  activeSingleUser.value = response.active_single_user_mode
}
function addS3() {
  if (!config.value) return
  const id =
    globalThis.crypto?.randomUUID?.() ??
    's3-' + Date.now() + '-' + Math.random().toString(36).slice(2)
  config.value.s3.push({
    id,
    name: '',
    endpoint: 'https://',
    region: 'us-east-1',
    bucket: '',
    access_key: '',
    secret_key: '',
    path_style: true,
  })
}
async function checkS3(id: string) {
  busy.value = true
  error.value = ''
  checkedProfile.value = id
  checkMessage.value = ''
  try {
    await systemJSON<{ ok: boolean }>('s3/' + encodeURIComponent(id) + '/check', jsonBody('POST', {}))
    checkMessage.value = t('system.s3_check_ok')
  } catch (e) {
    error.value = e instanceof Error ? e.message : t('system.error')
  } finally {
    busy.value = false
  }
}
async function checkPostgres() {
  if (!config.value) return
  busy.value = true
  error.value = ''
  pgCheck.value = null
  try {
    pgCheck.value = await systemJSON<NonNullable<typeof pgCheck.value>>('postgres/check', jsonBody('POST', config.value.database.postgres))
  } catch (e) {
    error.value = e instanceof Error ? e.message : t('system.error')
  } finally { busy.value = false }
}
async function savePostgres() {
  if (!config.value) return
  busy.value = true
  error.value = ''
  saved.value = false
  try {
    apply(await systemJSON<SettingsResponse>('postgres/profile', jsonBody('POST', config.value.database.postgres)))
    // Stay on the profile editor; this is not a switch of the active database.
    if (config.value) config.value.database.driver = 'postgres'
    saved.value = true
  } catch (e) {
    error.value = e instanceof Error ? e.message : t('system.error')
  } finally { busy.value = false }
}
async function copyPostgres() {
  const p = config.value?.database.postgres
  if (!p || !pgProfileReady.value) return
  const destination = p.user + '@' + p.host + ':' + p.port + '/' + p.database
  if (!window.confirm(t('system.pg_copy_confirm') + '\n\n' + destination)) return
  busy.value = true
  error.value = ''
  pgTransferMessage.value = ''
  try {
    const result = await systemJSON<{ rows: number }>('postgres/copy', jsonBody('POST', { confirm: 'copy-to-empty', target: p }))
    pgTransferMessage.value = t('system.pg_copy_ok') + ': ' + result.rows
  } catch (e) {
    error.value = e instanceof Error ? e.message : t('system.error')
  } finally { busy.value = false }
}
async function exportPostgres() {
  const p = config.value?.database.postgres
  if (!p || !pgProfileReady.value) return
  busy.value = true
  error.value = ''
  pgTransferMessage.value = ''
  try {
    const response = await systemRequest('postgres/export', jsonBody('POST', { confirm: 'export-data', target: p }))
    const url = URL.createObjectURL(await response.blob())
    try {
      const a = document.createElement('a')
      a.href = url
      a.download = 'homestore-postgres-' + new Date().toISOString().replace(/[:.]/g, '-') + '.zip'
      document.body.appendChild(a)
      a.click()
      a.remove()
    } finally { setTimeout(() => URL.revokeObjectURL(url), 1000) }
    pgTransferMessage.value = t('system.pg_export_ok')
  } catch (e) {
    error.value = e instanceof Error ? e.message : t('system.error')
  } finally { busy.value = false }
}
async function load() {
  try {
    apply(await systemJSON<SettingsResponse>('settings'))
  } catch (e) {
    error.value = e instanceof Error ? e.message : t('system.denied')
  } finally {
    loading.value = false
  }
}
async function save() {
  if (!config.value) return
  if(config.value.lan_ip && config.value.lan_ip!==storedLan.value && !window.confirm(t('system.lan_warning')))return
  if(config.value.lan_ip && config.value.single_user_mode && (config.value.lan_ip!==storedLan.value || !storedSingle.value) && !window.confirm(t('system.network_warning')))return
  if (config.value.database.driver !== activeDriver.value && !window.confirm(t('system.db_switch_confirm'))) return
  busy.value = true
  error.value = ''
  saved.value = false
  try {
    apply(await systemJSON<SettingsResponse>('settings', jsonBody('PUT', config.value)))
    saved.value = true
  } catch (e) {
    error.value = e instanceof Error ? e.message : t('system.error')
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

.system-card,
.profile {
  min-width: 0;
  box-sizing: border-box;
  border: 1px solid var(--border);
  background: var(--bg-sunken);
  border-radius: 6px;
  padding: 18px;
}
.fields {
  border: 0;
  padding: 0;
  margin: 0;
  display: flex;
  flex-direction: column;
  gap: 16px;
  min-width: 0;
}
h4 {
  font-size: 16px;
  margin: 0;
  color: var(--text-secondary);
}
.field,
.profile {
  display: grid;
  gap: 8px;
  min-width: 0;
}
.field span,
.hint {
  color: var(--text-muted);
  font-size: 14px;
}
.hint {
  margin: 0;
}
input:not([type='checkbox']),
select {
  color: var(--text);
  background: var(--bg-elevated);
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  padding: 8px;
  font: inherit;
  width: 100%;
  box-sizing: border-box;
  min-width: 0;
}
.grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 210px), 1fr));
  gap: 14px;
}
.head {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  justify-content: space-between;
  align-items: center;
}
.head strong {
  min-width: 0;
  overflow-wrap: anywhere;
}
@media (max-width: 480px) {
  .system-card, .profile { padding: 12px; }
}
.save {
  align-self: flex-start;
}
.error {
  color: var(--danger);
}
.notice {
  color: var(--success);
}
</style>
