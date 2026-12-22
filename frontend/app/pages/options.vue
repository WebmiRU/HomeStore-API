<template>
  <div class="options-page">
    <div class="page-header">
      <h3 class="page-title">{{ t('options_page.title') }}</h3>
      <div v-if="!systemTab" class="page-header-actions">
        <button type="button" class="btn-plain" :disabled="saving" @click="fillDefaults">
          {{ t('options_page.restore') }}
        </button>
        <button type="button" class="btn-confirm" :disabled="saving || !dirty" @click="saveAll">
          {{ saving ? t('options_page.saving') : t('options_page.save') }}
        </button>
      </div>
    </div>

    <TabBar :tabs="tabs" wrap class="options-tabs" />

    <p v-if="!systemTab" class="options-hint">
      {{ t('options_page.hint') }}
    </p>

    <!--
      Вкладки, а не одна длинная страница: у настроек три независимых сюжета,
      и в одной куче список меню отодвигал всё остальное за пределы экрана.
      Ключ вкладки живёт в адресе — на вкладку можно вернуться кнопкой «назад».
    -->
    <section v-if="activeTab === 'updates'" class="options-card">
      <h4 class="options-card__title">{{ t('updates.title') }}</h4>
      <p class="update-muted">{{ t('updates.hint') }}</p>
      <fieldset v-if="updatePreferences" class="update-preferences" :disabled="savingUpdatePreferences">
        <label class="update-confirm"><input v-model="updatePreferences.enabled" type="checkbox" /> {{ t('updates.auto_check') }}</label>
        <label>{{ t('updates.interval') }}
          <select v-model.number="updatePreferences.interval_days" :disabled="!updatePreferences.enabled">
            <option v-for="days in [1,3,7,30]" :key="days" :value="days">{{ t('updates.interval_'+days as TranslationKey) }}</option>
          </select>
        </label>
        <button type="button" class="btn-confirm" @click="saveUpdatePreferences">{{ t('updates.save_preferences') }}</button>
      </fieldset>
      <p v-if="updatePreferencesError" role="alert">{{ t('updates.preferences_error') }}</p>
      <div v-if="installedVersion" class="update-version"><span>{{ t('updates.current') }}</span><strong>v{{ installedVersion }}</strong></div>
      <button type="button" class="btn-confirm" :disabled="checkingUpdate || installing" @click="checkUpdate">{{ t('updates.check') }}</button>
      <p v-if="checkingUpdate" role="status">{{ t('updates.checking') }}</p>
      <p v-if="updateError" role="alert">{{ t('updates.error') }}</p>
      <div v-if="updateResult" role="status" class="update-block" :class="updateResult.available?'update-accent':''">
        <div v-if="updateResult.latest" class="update-version"><span>{{ t('updates.latest') }}</span><strong>v{{ updateResult.latest }}</strong></div>
        <p class="update-status">{{ updateResult.available ? '↑' : '✓' }} {{ t(updateResult.available ? 'updates.available' : updateResult.latest ? 'updates.current_latest' : 'updates.no_release') }}</p>
        <div v-if="updateResult.available" class="update-details">
          <div v-if="updateResult.metadata" class="update-schema">
            <span>SQLite <strong>{{ updateResult.metadata.target_schema_sqlite }}</strong></span>
            <span>PostgreSQL <strong>{{ updateResult.metadata.target_schema_postgres }}</strong></span>
          </div>
          <details v-if="updateResult.metadata?.release_notes || updateResult.release_notes">
            <summary>{{ t('updates.release_notes') }}</summary>
            <pre>{{ updateResult.metadata?.release_notes || updateResult.release_notes }}</pre>
          </details>
        </div>
        <div v-if="updateResult.available" class="update-actions">
          <button v-if="installInfo?.available" type="button" class="btn-confirm" :disabled="downloadBusy || downloadActive || installing || (downloadJob?.status==='ready' && downloadJob.version===updateResult.latest)" @click="startDownload">{{ t('updates.prepare') }}</button>
          <a v-if="updateResult.url" :href="updateResult.url" target="_blank" rel="noopener noreferrer">{{ t('updates.download') }}</a>
        </div>
        <p v-if="updateResult.available && installInfo && !installInfo.available" class="update-warning">{{ t(manualUpdateHint) }}</p>
      </div>
      <div v-if="downloadJob && installInfo?.available" role="status" aria-live="polite" class="update-block" :class="downloadJob.status==='ready'?'update-accent':downloadJob.status==='failed'?'update-danger':''">
        <p class="update-status">{{ downloadJob.status==='ready'?'✓ ':'' }}v{{ downloadJob.version }} — {{ t(downloadLabels[downloadJob.status] || 'updates.error') }}</p>
        <progress v-if="downloadActive && downloadJob.total && downloadJob.status==='downloading'" :value="downloadJob.received" :max="downloadJob.total" />
        <progress v-else-if="downloadActive" />
        <p v-if="downloadJob.total && downloadJob.status==='downloading'">{{ Math.floor(downloadJob.received*100/downloadJob.total) }}%</p>
        <button v-if="downloadActive && downloadJob.status!=='cancelling'" type="button" :disabled="downloadBusy" @click="cancelDownload">{{ t('updates.cancel') }}</button>
        <p v-if="downloadJob.path" class="update-path">{{ t('updates.staged_path') }}: <code>{{ downloadJob.path }}</code></p>
        <div v-if="downloadJob.status==='ready' && !installing">
          <template v-if="installInfo?.available">
            <div v-if="downloadJob.metadata" class="update-schema">
              <span>{{ t('updates.schema_targets') }}</span>
              <strong>SQLite {{ downloadJob.metadata.target_schema_sqlite }} · PostgreSQL {{ downloadJob.metadata.target_schema_postgres }}</strong>
            </div>
            <p v-if="requiresImages" class="update-warning">⚠ {{ t('updates.sensitive_unknown') }}</p>
            <UpdateBackupPanel :key="downloadJob.version" :version="downloadJob.version" :requires-images="requiresImages" :metadata="downloadJob.metadata" :current-sqlite="updatePreferences?.current_schema_sqlite" :current-postgres="updatePreferences?.current_schema_postgres" :current-version="installedVersion" :disabled="installing" @ready="setBackupReady" />
            <p class="update-warning">⚠ {{ t('updates.install_warning') }}</p>
            <div class="update-actions">
              <label class="update-confirm"><input v-model="installConfirmed" type="checkbox" /> {{ t('updates.install_confirm') }}</label>
              <button type="button" class="btn-confirm" :disabled="!backupReady || !installConfirmed || downloadBusy || checkingUpdate" @click="installUpdate">{{ t('updates.install') }}</button>
            </div>
          </template>
          <p v-else>{{ t('updates.manual_only') }}</p>
        </div>
      </div>
      <div v-if="installing" role="status" aria-live="polite" class="update-block update-accent">
        <p>{{ t('updates.restarting') }}</p>
        <progress />
        <p>{{ t('updates.restarting_hint') }}</p>
      </div>
      <div v-if="installInfo?.last" role="status" class="update-block" :class="installInfo.last.status==='complete'?'update-accent':['failed','failed_start'].includes(installInfo.last.status)?'update-danger':''">
        <p class="update-status">{{ installInfo.last.status==='complete'?'✓ ':'' }}{{ t('updates.last_install') }}: {{ installInfo.last.version }} — {{ t(installLabels[installInfo.last.status] || 'updates.error') }}</p>
        <p v-if="installInfo.last.status==='failed_start'">{{ t('updates.start_failed_hint') }}</p>
        <p v-if="installInfo.last.log">{{ t('updates.log') }}: <code>{{ installInfo.last.log }}</code></p>
      </div>
      <p v-if="installError" role="alert">{{ t('updates.install_error') }}</p>
      <p v-if="downloadError && !installing" role="alert">{{ t('updates.error') }}</p>
    </section>
    <SystemSettings v-else-if="systemTab" :section="activeTab" />
    <section v-else-if="activeTab === 'menu'" class="options-card">
      <h4 class="options-card__title">{{ t('options_page.menu_title') }}</h4>
      <p class="options-card__hint">
        {{ t('options_page.menu_hint') }}
      </p>

      <ul class="menu-list">
        <li v-for="entry in topEntries" :key="entry.key" class="menu-row-wrap">
          <div class="menu-row" :class="{ 'menu-row--off': !shown.has(entry.key) }">
            <label class="menu-row__check">
              <input
                type="checkbox"
                :checked="shown.has(entry.key)"
                :aria-label="t('options_page.show_item', { label: t(entry.labelKey) })"
                @change="toggleShown(entry.key)"
              />
              <span class="menu-row__label">{{ t(entry.labelKey) }}</span>
            </label>

            <span class="menu-row__move">
              <button
                type="button"
                class="menu-move"
                :disabled="isFirst(topOrder, entry.key)"
                :aria-label="t('options_page.up', { label: t(entry.labelKey) })"
                @click="move(entry.key, -1, topOrder)"
              >
                ↑
              </button>
              <button
                type="button"
                class="menu-move"
                :disabled="isLast(topOrder, entry.key)"
                :aria-label="t('options_page.down', { label: t(entry.labelKey) })"
                @click="move(entry.key, 1, topOrder)"
              >
                ↓
              </button>
            </span>
          </div>

          <!--
            Вложенные пункты показываются всегда: разворачивать их было нечем
            — список и без того состоит из пятнадцати строк, и половина из них
            была бы под обрешёнными группами.
          -->
          <ul v-if="isNavGroup(entry)" class="menu-list menu-list--nested">
            <li v-for="item in groupEntries(entry)" :key="item.key" class="menu-row-wrap">
              <div class="menu-row" :class="{ 'menu-row--off': !shown.has(item.key) }">
                <label class="menu-row__check">
                  <input
                    type="checkbox"
                    :checked="shown.has(item.key)"
                    :aria-label="t('options_page.show_item', { label: t(item.labelKey) })"
                    @change="toggleShown(item.key)"
                  />
                  <span class="menu-row__label">{{ t(item.labelKey) }}</span>
                </label>

                <span class="menu-row__move">
                  <button
                    type="button"
                    class="menu-move"
                    :disabled="isFirst(groupOrder(entry), item.key)"
                    :aria-label="t('options_page.up', { label: t(item.labelKey) })"
                    @click="move(item.key, -1, groupOrder(entry))"
                  >
                    ↑
                  </button>
                  <button
                    type="button"
                    class="menu-move"
                    :disabled="isLast(groupOrder(entry), item.key)"
                    :aria-label="t('options_page.down', { label: t(item.labelKey) })"
                    @click="move(item.key, 1, groupOrder(entry))"
                  >
                    ↓
                  </button>
                </span>
              </div>
            </li>
          </ul>
        </li>
      </ul>
    </section>

    <section v-else-if="activeTab === 'mode'" class="options-card">
      <h4 class="options-card__title">{{ t('options_page.mode_title') }}</h4>
      <p class="options-card__hint">
        {{ t('options_page.mode_hint') }}
      </p>

      <div class="mode-row">
        <label
          v-for="mode in modes"
          :key="mode.value"
          class="mode-choice"
          :class="{ 'mode-choice--on': operationMode === mode.value }"
        >
          <input
            type="radio"
            name="operation-mode"
            :value="mode.value"
            :checked="operationMode === mode.value"
            @change="operationMode = mode.value"
          />
          <span>{{ t(mode.labelKey) }}</span>
        </label>
      </div>

      <div class="options-divider" />

      <!--
        Что делает клик по названию объекта в списке предметов.
      -->
      <span class="field-label">{{ t('options_page.link_click_title') }}</span>
      <div class="mode-row">
        <label
          v-for="linkClickOption in linkClickOptions"
          :key="linkClickOption.value"
          class="mode-choice"
          :class="{ 'mode-choice--on': linkClick === linkClickOption.value }"
        >
          <input
            type="radio"
            name="link-click"
            :value="linkClickOption.value"
            :checked="linkClick === linkClickOption.value"
            @change="linkClick = linkClickOption.value"
          />
          <span>{{ t(linkClickOption.labelKey) }}</span>
        </label>
      </div>
      <p class="options-card__hint">
        {{ t('options_page.link_click_hint') }}
      </p>

      <div class="options-divider" />

      <label class="menu-row menu-row--plain">
        <span class="menu-row__check">
          <input
            type="checkbox"
            :checked="rememberOperationMode"
            @change="rememberOperationMode = !rememberOperationMode"
          />
          <span class="menu-row__label">{{ t('options_page.remember_mode') }}</span>
        </span>
      </label>
      <p class="options-card__hint">
        {{ t('options_page.remember_mode_hint') }}
      </p>
    </section>

    <section v-else-if="activeTab === 'interface'" class="options-card">
      <h4 class="options-card__title">{{ t('options_page.interface_title') }}</h4>

      <label class="mode-choice">
        <input type="checkbox" v-model="showFavorites" />
        <span>{{ t('favorites.show_on_home') }}</span>
      </label>

      <h5 class="options-card__subtitle">{{ t('options_page.theme_title') }}</h5>
      <ThemePicker v-model="themeChoice" :accent="accentChoice" />
      <p class="options-card__hint">{{ t('options_page.theme_hint') }}</p>

      <h5 class="options-card__subtitle">{{ t('options_page.accent_title') }}</h5>
      <AccentPicker v-model="accentChoice" :theme="themePreview" />
      <!--
        Отступ сверху у этой подсказки: она идёт сразу за образцами цветов, и
        без воздуха прилипала к нижнему ряду кнопок — читалась как продолжение
        списка, а не как пояснение к нему. У остальных подсказок отступ снизу,
        им он и нужен.
      -->
      <p class="options-card__hint accent-hint">{{ t('options_page.accent_hint') }}</p>
    </section>

    <section v-else class="options-card">
      <h4 class="options-card__title">{{ t('options_page.language_title') }}</h4>
      <p class="options-card__hint">
        {{ t('options_page.language_hint') }}
      </p>

      <div class="mode-row">
        <label
          v-for="item in languages"
          :key="item.value"
          class="mode-choice"
          :class="{ 'mode-choice--on': localeChoice === item.value }"
        >
          <input
            type="radio"
            name="language"
            :value="item.value"
            :checked="localeChoice === item.value"
            @change="switchLanguage(item.value)"
          />
          <span>{{ item.label }}</span>
        </label>
      </div>
    </section>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch, onMounted, onBeforeUnmount } from 'vue'
import { isNavGroup, navTree, sortNavKeys, type NavGroup, type NavItem } from '~/utils/navigation'
import type { Accent, LinkClick, Locale, OperationMode, Theme } from '~/repository/modules/option'
import type { TranslationKey } from '~/i18n/ru'
import { formatApiError } from '~/composables/formatApiError'
import { systemJSON, jsonBody } from '~/utils/systemApi'

const route = useRoute()
const { $notify } = useNuxtApp()
const { options, load, save } = useOptions()
const { t, locale, setLocale, languages: availableLanguages } = useI18n()
const { allowed: systemAllowed, refresh: refreshSystemAccess } = useSystemAccess()
const singleUserMode = useState<boolean>('single-user-mode', () => false)
const systemSections = ['user-mode', 'server', 'database', 's3', 'images', 'backup', 'updates']

// computed, а не обычный массив: язык приезжает из настроек после монтирования,
// и собранный при setup список вкладок остался бы на старом языке.
const tabs = computed(() => [
  { key: 'menu', label: t('options_page.tab_menu') },
  { key: 'mode', label: t('options_page.tab_mode') },
  { key: 'interface', label: t('options_page.tab_interface') },
  { key: 'language', label: t('options_page.tab_language') },
  ...(systemAllowed.value
    ? [
        { key: 'user-mode', label: t('system.mode') },
        { key: 'server', label: t('system.server') },
        { key: 'database', label: t('system.database') },
        { key: 's3', label: t('system.s3') },
        { key: 'images', label: t('system.images') },
        { key: 'backup', label: t('nav.backups') },
        { key: 'updates', label: t('updates.title') },
      ]
    : []),
])

const activeTab = computed(() => {
  const q = route.query.tab
  return typeof q === 'string' && tabs.value.some((tab) => tab.key === q) ? q : tabs.value[0]!.key
})

const systemTab = computed(() => systemSections.includes(activeTab.value))

type UpdateMetadata={target_schema_sqlite:number;target_schema_postgres:number;requires_backup:boolean;release_notes:string;sensitive_changes:null|{since:string|null;config:boolean|null;storage:boolean|null;user_data:boolean|null}}
type ReleaseResult={current:string;latest:string|null;available:boolean;url:string|null;metadata?:UpdateMetadata|null;release_notes?:string|null;current_schema_sqlite?:number;current_schema_postgres?:number}
type DownloadJob={version:string;status:string;received:number;total:number;path:string|null;error:string|null;metadata?:UpdateMetadata|null}
const downloadJob=ref<DownloadJob|null>(null)
const downloadBusy=ref(false)
const downloadError=ref(false)
const downloadLabels:Record<string,TranslationKey>={preparing:'updates.preparing',downloading:'updates.downloading',verifying:'updates.verifying',ready:'updates.ready',failed:'updates.failed',cancelled:'updates.cancelled',cancelling:'updates.cancelling',installing:'updates.installing'}
const downloadActive=computed(()=>!!downloadJob.value && ['preparing','downloading','verifying','cancelling'].includes(downloadJob.value.status))
let downloadTimer:ReturnType<typeof setTimeout>|null=null
let disposed=false
async function downloadRequest(method='GET',version?:string){
  const token=localStorage.getItem('home-store-token')
  const headers=new Headers()
  if(token)headers.set('Authorization','Bearer '+token)
  if(version)headers.set('Content-Type','application/json')
  const r=await fetch('/api/system/update/download',{method,headers,cache:'no-store',body:version?JSON.stringify({version}):undefined})
  if(!r.ok)throw new Error('HTTP '+r.status)
  downloadJob.value=await r.json()
}
function scheduleDownloadPoll(){
  if(downloadTimer)clearTimeout(downloadTimer)
  if(!disposed && downloadActive.value)downloadTimer=setTimeout(()=>void pollDownload(),700)
}
async function pollDownload(){
  try{await downloadRequest();downloadError.value=false}
  catch{downloadError.value=true}
  finally{scheduleDownloadPoll()}
}
async function startDownload(){
  const version=updateResult.value?.latest
  if(!version||downloadBusy.value||!installInfo.value?.available)return
  downloadBusy.value=true;downloadError.value=false
  try{await downloadRequest('POST',version)}catch{downloadError.value=true}
  finally{downloadBusy.value=false;scheduleDownloadPoll()}
}
async function cancelDownload(){
  downloadBusy.value=true
  try{await downloadRequest('DELETE')}catch{downloadError.value=true}
  finally{downloadBusy.value=false;scheduleDownloadPoll()}
}
type InstallInfo={available:boolean;distribution?:string;reason?:string|null;last:null|{version:string;status:string;log:string;message:string|null}}
const installInfo=ref<InstallInfo|null>(null)
const manualUpdateHint=computed<TranslationKey>(()=>{
  const kind=installInfo.value?.reason||installInfo.value?.distribution
  const hints:Record<string,TranslationKey>={deb:'updates.managed_deb',rpm:'updates.managed_rpm',flatpak:'updates.managed_flatpak',docker:'updates.managed_docker',service:'updates.managed_service'}
  return hints[kind||'']||'updates.manual_only'
})
const installConfirmed=ref(false)
const backupReady=ref(false)
const preparedBackupId=ref<string|null>(null)
function setBackupReady(ready:boolean,id:string|null){backupReady.value=ready;preparedBackupId.value=id;if(!ready)installConfirmed.value=false}
const installing=ref(false)
const installError=ref(false)
const installLabels:Record<string,TranslationKey>={waiting:'updates.waiting',backup:'updates.backup',installing:'updates.installing',starting:'updates.starting',complete:'updates.complete',failed:'updates.install_failed',failed_start:'updates.start_failed'}
let restartTimer:ReturnType<typeof setTimeout>|null=null
let expectedVersion=''
function installHeaders(json=false){
  const token=localStorage.getItem('home-store-token')
  const headers=new Headers()
  if(token)headers.set('Authorization','Bearer '+token)
  if(json)headers.set('Content-Type','application/json')
  return headers
}
async function refreshInstallInfo(){
  const response=await fetch('/api/system/update/install',{cache:'no-store',headers:installHeaders(),signal:AbortSignal.timeout(6000)})
  if(!response.ok)throw new Error('HTTP '+response.status)
  installInfo.value=await response.json()
}
function scheduleRestartPoll(){
  if(restartTimer)clearTimeout(restartTimer)
  if(!disposed&&installing.value)restartTimer=setTimeout(()=>void pollRestart(),2500)
}
async function pollRestart(){
  try{
    const response=await fetch('/api/health',{cache:'no-store',signal:AbortSignal.timeout(6000)})
    if(response.ok){
      const health=await response.json()
      if(health.status==='ok'&&health.version===expectedVersion){
        installing.value=false
        window.location.reload()
        return
      }
      await refreshInstallInfo()
      const last=installInfo.value?.last
      if(last?.version===expectedVersion&&['failed','failed_start'].includes(last.status)){
        installing.value=false;installError.value=true
        await pollDownload()
      }
    }
  }catch{/* The old listener is intentionally unavailable during backup and replacement. */}
  finally{scheduleRestartPoll()}
}
async function installUpdate(){
  const job=downloadJob.value
  if(!job||job.status!=='ready'||!installInfo.value?.available||!backupReady.value||!installConfirmed.value||installing.value)return
  const skipBackup=preparedBackupId.value===null
  if(skipBackup&&!window.confirm(t('updates.confirm_without_backup')))return
  expectedVersion=job.version;installConfirmed.value=false;installing.value=true;installError.value=false
  try{
    const response=await fetch('/api/system/update/install',{method:'POST',headers:installHeaders(true),cache:'no-store',
      body:JSON.stringify({version:job.version,confirm:'install',backup_id:preparedBackupId.value,skip_backup:skipBackup}),signal:AbortSignal.timeout(30000)})
    if(!response.ok){
      installing.value=false;installError.value=true
      await refreshInstallInfo().catch(()=>{})
      return
    }
  }catch{
    // The shutdown may have accepted the request before the response reached
    // this browser. Never submit the installation a second time automatically.
  }finally{scheduleRestartPoll()}
}
watch([systemAllowed,activeTab],([allowed,tab])=>{
  if(allowed&&tab==='updates'){
    void pollDownload()
    void refreshInstallInfo().catch(()=>{})
  }
},{immediate:true})
watch(()=>downloadJob.value?.version,()=>{installConfirmed.value=false;backupReady.value=false;preparedBackupId.value=null})
onBeforeUnmount(()=>{disposed=true;if(downloadTimer)clearTimeout(downloadTimer);if(restartTimer)clearTimeout(restartTimer)})
type UpdatePreferences = ReleaseResult & {enabled:boolean;interval_days:number}
const updatePreferences = ref<UpdatePreferences|null>(null)
const savingUpdatePreferences = ref(false)
const updatePreferencesError = ref(false)
async function loadUpdatePreferences(){
  try{
    const v=await systemJSON<UpdatePreferences>('update/preferences')
    updatePreferences.value=v
    updatePreferencesError.value=false
    installedVersion.value=v.current
    if(v.latest&&!updateResult.value)updateResult.value=v
  }catch{updatePreferencesError.value=true}
}
async function saveUpdatePreferences(){
  const prefs=updatePreferences.value
  if(!prefs||savingUpdatePreferences.value)return
  savingUpdatePreferences.value=true;updatePreferencesError.value=false
  try{
    updatePreferences.value=await systemJSON<UpdatePreferences>('update/preferences',jsonBody('PUT',{enabled:prefs.enabled,interval_days:prefs.interval_days}))
    window.dispatchEvent(new CustomEvent('homestore-update-settings',{detail:updatePreferences.value.enabled}))
    try{localStorage.setItem("homestore-update-settings",String(updatePreferences.value.enabled)+":"+Date.now())}catch{}
  }catch{updatePreferencesError.value=true}
  finally{savingUpdatePreferences.value=false}
}
const installedVersion = ref('')
const checkingUpdate = ref(false)
const updateError = ref(false)
const updateResult = ref<ReleaseResult|null>(null)
const requiresImages=computed(()=>{const p=downloadJob.value?.metadata?.sensitive_changes;return !p||p.since!==installedVersion.value||p.storage!==false||p.user_data!==false})
watch([systemAllowed,activeTab],([allowed,tab])=>{if(allowed&&tab==='updates')void loadUpdatePreferences()},{immediate:true})
onMounted(async()=>{
  try {
    const response=await fetch('/api/health',{cache:'no-store'})
    if(response.ok)installedVersion.value=(await response.json()).version
  } catch {}
})
async function checkUpdate(){
  checkingUpdate.value=true;updateError.value=false;updateResult.value=null
  try{
    const token=localStorage.getItem('home-store-token')
    const response=await fetch('/api/system/update',{cache:'no-store',headers:token?{Authorization:'Bearer '+token}:{}})
    if(!response.ok)throw new Error('HTTP '+response.status)
    updateResult.value=await response.json()
    if(updateResult.value)installedVersion.value=updateResult.value.current
    window.dispatchEvent(new Event("homestore-update-settings"))
  }catch{updateError.value=true}
  finally{checkingUpdate.value=false}
}

const languages = computed(() => availableLanguages.value)

const modes: { value: OperationMode; labelKey: TranslationKey }[] = [
  { value: 'search', labelKey: 'options_page.mode_search' },
  { value: 'replenish', labelKey: 'options_page.mode_replenish' },
  { value: 'writeoff', labelKey: 'options_page.mode_writeoff' },
]

/**
 * Форма живёт отдельно от настроек: править их и сохранять можно не сразу, а
 * настройки приезжают с сервера и не должны перерисовываться под руками.
 */
const order = ref<string[]>([])
const hidden = ref<Set<string>>(new Set())
const operationMode = ref<OperationMode>('search')
/**
 * Что делает клик по ссылке на объект: переход на его страницу или отбор в
 * фильтре списка.
 *
 * Список: по умолчанию ведёт на страницу объекта — так это было, и человек
 * знает, чего ждёт. В режиме отбора клик по хранилищу, категории или
 * производителю оставляет человека в списке и добавляет объект в фильтр:
 * посмотреть, что лежит в этом хранилище, не выходя из списка.
 */
const linkClick = ref<LinkClick>('navigate')

const linkClickOptions = computed<{ value: LinkClick; labelKey: string }[]>(() => [
  { value: 'navigate', labelKey: 'options_page.link_click_navigate' },
  { value: 'filter', labelKey: 'options_page.link_click_filter' },
])

const rememberOperationMode = ref(true)
const showFavorites = ref(true)
/** Язык в форме: он же и то, что сейчас показано на экране. */
const localeChoice = ref<Locale>('ru')
const saving = ref(false)

/**
 * Верхний уровень целиком, группы включительно: группа в списке настроек —
 * такой же пункт меню, её можно и спрятать, и переставить. Отдельный список
 * «только ссылок» тут означал бы, что группами нельзя управлять вовсе.
 */
const topKeys = computed(() =>
  navTree
    .filter((entry) => (entry.key !== 'backups' || systemAllowed.value) && (entry.key !== 'team' || !singleUserMode.value))
    .map((entry) => entry.key),
)

const shown = computed(() => new Set(navKeys().filter((key) => !hidden.value.has(key))))

const topEntries = computed(() =>
  sortNavKeys(topKeys.value, order.value).map((key) => navTree.find((entry) => entry.key === key)!),
)

/**
 * Все ключи меню в порядке по умолчанию: верхний уровень, затем вложенные.
 *
 * Именно по умолчанию, а не по текущей расстановке формы: этим списком
 * пользуется и сравнение «что изменилось», иначе форма сравнивалась бы сама с
 * собой и «Сохранить» у человека без настроек было бы активно сразу.
 */
function navKeys(): string[] {
  return topKeys.value.concat(navTree.filter(isNavGroup).flatMap((group) => groupKeys(group)))
}

/**
 * Ключи уровня в том виде, как их видит человек, — по текущей расстановке.
 *
 * Раньше сюда подставлялся порядок по умолчанию, и после перестановки
 * получалось расхождение: список показывался новый, а «крайние» строки
 * вычислялись по старому, и у нижнего пункта оставалась включённая стрелка
 * вниз.
 */
const topOrder = computed(() => topEntries.value.map((entry) => entry.key))

function groupKeys(group: NavGroup): string[] {
  return group.items.map((item) => item.key)
}

function groupOrder(group: NavGroup): string[] {
  return groupEntries(group).map((item) => item.key)
}

function groupEntries(group: NavGroup): NavItem[] {
  return sortNavKeys(groupKeys(group), order.value)
    .map((key) => group.items.find((item) => item.key === key))
    .filter((item): item is NavItem => item !== undefined)
}

const isFirst = (keys: string[], key: string): boolean => keys.indexOf(key) <= 0
const isLast = (keys: string[], key: string): boolean => keys.indexOf(key) === keys.length - 1

/**
 * Поднимает или опускает пункт на одну строку.
 *
 * Меняются местами позиции ключей в общем плоском списке: уровни в нём
 * перемешаны, и важно лишь, кто раньше кого внутри своего уровня.
 */
function move(key: string, direction: -1 | 1, keys: string[]): void {
  const neighbour = keys[keys.indexOf(key) + direction]
  if (neighbour === undefined) return

  const from = order.value.indexOf(key)
  const to = order.value.indexOf(neighbour)
  if (from === -1 || to === -1) return

  const next = [...order.value]
  next[from] = neighbour
  next[to] = key
  order.value = next
}

/**
 * Язык применяется сразу, чтобы результат был виден тут же, но сохраняется
 * вместе с остальными настройками — как любая другая настройка, с той же
 * кнопкой. Cookie обновляется сразу: следующая загрузка не должна ждать ответа
 * сервера, чтобы показать нужный язык.
 */
function switchLanguage(next: Locale): void {
  localeChoice.value = next
  setLocale(next)
}

function toggleShown(key: string): void {
  const next = new Set(hidden.value)

  if (next.has(key)) {
    next.delete(key)
  } else {
    next.add(key)
  }

  hidden.value = next
}

/** Переносит настройки из ответа сервера в форму. */
function fillFromOptions(): void {
  order.value = sortNavKeys(navKeys(), options.value.menu_order)
  hidden.value = new Set(options.value.menu_hidden)
  operationMode.value = options.value.operation_mode
  rememberOperationMode.value = options.value.remember_operation_mode
  showFavorites.value = options.value.show_favorites
  linkClick.value = options.value.link_click
  localeChoice.value = options.value.locale
}

/** К умолчаниям: пустой порядок и пустой список скрытых — это «как в приложении». */
function fillDefaults(): void {
  order.value = navKeys()
  hidden.value = new Set()
  operationMode.value = 'search'
  rememberOperationMode.value = true
  showFavorites.value = true
  linkClick.value = 'navigate'
  localeChoice.value = 'ru'
}

/**
 * Оформление показывается сразу, а сохраняется — этой же кнопкой.
 *
 * Тему и акцент выбирают, чтобы посмотреть на результат, но отправляет всё
 * одна кнопка, как язык и порядок меню: иначе на странице настроек было бы
 * два разных способа сохранить, и «Сохранить» не срабатывал бы, пока
 * оформление не поменяли.
 */
const { mode, resolved, accent, preview } = useTheme()

const themeChoice = ref<Theme>(mode.value)
const accentChoice = ref<Accent>(accent.value)

/** Для превью акцентов: «как в системе» — это уже разрешённая тема. */
const themePreview = computed(() => resolved.value)

// Предпросмотр без сохранения: значение применяется к странице и в cookie,
// но в настройки аккаунта уходит только с кнопкой.
watch(themeChoice, (value) => preview({ theme: value }))
watch(accentChoice, (value) => preview({ accent: value }))

// Ответ сервера — источник истины: он заполняет форму, в том числе после
// сохранения остальных настроек.
watch([mode, accent], ([theme, value]) => {
  themeChoice.value = theme
  accentChoice.value = value
})

/** Ключи в том виде, в каком их видит человек с учётом сохранённого порядка. */
const storedOrder = computed(() => [
  ...sortNavKeys(topKeys.value, options.value.menu_order),
  ...navTree
    .filter(isNavGroup)
    .flatMap((group) => sortNavKeys(groupKeys(group), options.value.menu_order)),
])

const dirty = computed(
  () =>
    order.value.join() !== storedOrder.value.join() ||
    [...hidden.value].sort().join() !== [...options.value.menu_hidden].sort().join() ||
    operationMode.value !== options.value.operation_mode ||
    rememberOperationMode.value !== options.value.remember_operation_mode ||
    showFavorites.value !== options.value.show_favorites ||
    linkClick.value !== options.value.link_click ||
    localeChoice.value !== options.value.locale ||
    themeChoice.value !== options.value.theme ||
    accentChoice.value !== options.value.accent,
)

async function saveAll(): Promise<void> {
  saving.value = true

  try {
    // Порядок сохраняем целиком, вместе со скрытыми: пустой список означал бы
    // «как в приложении», а спрятанные пункты в нём остались бы видимыми.
    await save({
      menu_order: order.value,
      menu_hidden: [...hidden.value],
      operation_mode: operationMode.value,
      remember_operation_mode: rememberOperationMode.value,
      show_favorites: showFavorites.value,
      link_click: linkClick.value,
      locale: localeChoice.value,
      theme: themeChoice.value,
      accent: accentChoice.value,
    })

    $notify.add(t('options_page.saved'), { type: 'success', timer: 4 })
  } catch (err: unknown) {
    $notify.add(formatApiError(err, t('options_page.save_failed')), { type: 'error', timer: 10 })
  } finally {
    saving.value = false
  }
}

onMounted(async () => {
  await refreshSystemAccess()
  await load()
  fillFromOptions()
})

// Настройки могли прийти после первого отрисовки — тогда форму надо заполнить.
watch(options, fillFromOptions)
watch(systemAllowed, fillFromOptions)
</script>

<style scoped>
.options-page {
  display: flex;
  flex-direction: column;
  gap: 14px;
  width: 100%;
  min-width: 0;
  box-sizing: border-box;
}

.page-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 8px;
  margin-bottom: 0;
}

.page-title {
  margin: 0;
  font-size: 18px;
  color: var(--text-secondary);
}

.page-header-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
}

.options-tabs {
  min-width: 0;
  margin-bottom: 0;
}

.options-hint {
  margin: 0;
  font-size: 13px;
  color: var(--text-muted);
}

.options-card {
  min-width: 0;
  box-sizing: border-box;
  padding: 16px;
  background: var(--bg-sunken);
  border: 1px solid var(--border);
  border-radius: 6px;
}

.options-card__title {
  margin: 0 0 4px;
  font-size: 15px;
  color: var(--text);
}

.update-muted{color:var(--text-muted);line-height:1.55}
.update-block{border:1px solid var(--border);border-left:3px solid var(--border-strong);border-radius:6px;padding:14px;margin:12px 0;background:var(--bg-elevated);min-width:0;overflow-wrap:anywhere}
.update-accent{border-left-color:var(--accent)}
.update-accent>.update-status{color:var(--link)}
.update-status{font-size:15px;font-weight:600;margin:0 0 8px}
.update-version{display:flex;align-items:center;gap:12px;margin:8px 0;color:var(--text-secondary)}
.update-version strong{font-size:19px;color:var(--text);font-variant-numeric:tabular-nums}
.update-accent .update-version strong{color:var(--link)}
.update-schema{display:flex;flex-wrap:wrap;gap:12px;color:var(--text-secondary);margin:8px 0}
.update-schema strong{color:var(--link)}
.update-details details{margin:8px 0}.update-details summary{cursor:pointer;color:var(--link)}
.update-details pre{white-space:pre-wrap;overflow-wrap:anywhere;max-height:220px;overflow:auto;font:inherit;color:var(--text-secondary)}
.update-path code{display:block;color:var(--text);background:var(--bg-sunken);border-radius:4px;padding:8px;margin-top:5px;overflow-wrap:anywhere;white-space:pre-wrap}
.update-warning{padding:10px 12px;border-left:3px solid #d79542;background:color-mix(in srgb,#d79542 12%,transparent);color:var(--text)}
.update-danger{border-left-color:#d65c68}
.update-danger>.update-status,[role="alert"]{color:#d65c68}
.update-block progress{width:100%;accent-color:var(--accent)}
.update-preferences {
  display:flex;
  flex-wrap:wrap;
  align-items:center;
  gap:12px;
  border:0;
  padding:0;
  margin:12px 0;
}
.update-preferences select { margin-left:8px; }
.update-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  margin: 12px 0;
}

.update-confirm {
  display: flex;
  align-items: center;
  gap: 8px;
}

.accent-hint {
  margin: 12px 0 0;
}

.options-card__hint {
  margin: 0 0 12px;
  font-size: 12px;
  color: var(--text-muted);
}

/* Подзаголовок внутри карточки настроек: у «Интерфейса» внутри три смысловые
   части — оформление и блок «Код» — и без него они сливаются в один список. */
.options-card__subtitle {
  margin: 0 0 8px;
  font-size: 14px;
  font-weight: normal;
  color: var(--text-secondary);
}

.options-divider {
  height: 1px;
  margin: 16px 0 12px;
  background: var(--bg-hover);
}

.menu-list {
  margin: 0;
  padding: 0;
  list-style: none;
}

.menu-list--nested {
  margin: 0 0 0 26px;
}

.menu-row-wrap {
  border-top: 1px solid var(--border);
}

.menu-list > .menu-row-wrap:first-child,
.menu-list--nested > .menu-row-wrap:first-child {
  border-top: none;
}

.menu-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 6px 0;
}

.menu-row--plain {
  justify-content: flex-start;
  padding: 0 0 4px;
}

/* Спрятанный пункт остаётся в списке и гаснет: иначе его нечем будет
   вернуть, кроме как сбросом всех настроек. */
.menu-row--off .menu-row__label {
  color: var(--text-dim);
  text-decoration: line-through;
}

.menu-row__check {
  display: flex;
  align-items: center;
  gap: 10px;
  cursor: pointer;
}

.menu-row__label {
  font-size: 14px;
  color: var(--text-secondary);
}

.menu-row__move {
  display: flex;
  gap: 4px;
}

.menu-move {
  width: 28px;
  height: 26px;
  font-size: 14px;
  line-height: 1;
  color: var(--text-secondary);
  background: var(--bg-elevated);
  border: 1px solid var(--border);
  border-radius: 4px;
  cursor: pointer;
}

.menu-move:hover:not(:disabled) {
  color: var(--text);
  background: var(--bg-hover);
}

.menu-move:disabled {
  opacity: 0.35;
  cursor: default;
}

.mode-row {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}

.mode-choice {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 7px 14px;
  font-size: 14px;
  color: var(--text-secondary);
  background: var(--bg-elevated);
  border: 1px solid var(--border);
  border-radius: 6px;
  cursor: pointer;
}

.mode-choice--on {
  color: var(--link);
  background: var(--accent-bg);
  border-color: var(--accent);
}
</style>
