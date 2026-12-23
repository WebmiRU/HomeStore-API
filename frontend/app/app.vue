<template>
  <div class="page">
    <div class="notify-pool">
      <Notify
        v-for="item in items"
        :key="item.id"
        :id="item.id"
        :message="item.message"
        :heading="item.heading"
        :type="item.type"
        :timer="item.timer"
        :links="item.links"
        :more="item.more"
        @close="removeNotify"
      />
    </div>

    <AppHeader @search="doSearch" />

    <hr class="page-divider" />

    <NuxtPage />
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { systemJSON } from '~/utils/systemApi'
import { formatApiError } from '~/composables/formatApiError'
import { keyToLatin } from '~/utils/scanKey'
import { ScanBuffer, scanActor, enqueueScan, type QueuedScan } from '~/utils/scanBuffer'

const { $api, $notify } = useNuxtApp()
const { items, remove: removeNotify } = $notify
const router = useRouter()
const { options, load: loadOptions } = useOptions()
const { t, locale } = useI18n()
const { allowed: updateAdmin, refresh: refreshUpdateAdmin } = useSystemAccess()
let updateToast: number | null = null
let updatePoll: ReturnType<typeof setInterval> | undefined
let updateBusy = false
let updateDisposed = false
let updateRevision = 0
let updatePending = false
function clearUpdateToast() {
  if(updateToast !== null) removeNotify(updateToast)
  updateToast = null
}
async function pollUpdateNotice() {
  if(updateDisposed || updateBusy || document.visibilityState !== 'visible') return
  updateBusy = true
  const revision=updateRevision
  try {
    if(!updateAdmin.value && !(await refreshUpdateAdmin())) { clearUpdateToast(); return }
    const result = await systemJSON<{enabled:boolean;notify:boolean;latest:string|null}>('update/notice',{method:'POST',signal:AbortSignal.timeout(20000)})
    if(updateDisposed||revision!==updateRevision||!updateAdmin.value) return
    if(!result.enabled) { clearUpdateToast(); return }
    if(result.notify && result.latest) {
      clearUpdateToast()
      updateToast = $notify.add(t('updates.toast_available',{version:result.latest}),{type:'info',timer:60,links:[{label:t('updates.toast_open'),to:'/options?tab=updates'}]})
    }
  } catch { /* An automatic check is silent on failure. */ }
  finally {
    updateBusy = false
    if(updatePending){updatePending=false;void pollUpdateNotice()}
  }
}
function refreshUpdateNotice(enabled?:boolean){
  if(enabled===false){updateRevision++;clearUpdateToast()}
  if(updateBusy){updatePending=true;return}
  void pollUpdateNotice()
}
function updateSettingsChanged(event: Event) {refreshUpdateNotice((event as CustomEvent<boolean>).detail)}
function updateSettingsStorage(event:StorageEvent){
  if(event.key==="homestore-update-settings"&&event.newValue){refreshUpdateNotice(event.newValue.startsWith("true:"))}
}
watch(updateAdmin,allowed=>{if(allowed)void pollUpdateNotice();else{updateRevision++;clearUpdateToast()}})


/**
 * Оформление — атрибуты на <html>, а не классы на теле: значения выбираются
 * при отрисовке на сервере, иначе первый экран успевает показаться в одной
 * теме и перекраситься в другой. Через useHead атрибуты попадают и в
 * серверный HTML, и в клиентский, поэтому расхождения при гидрации не бывает.
 */
const { resolved: theme, accent, watchSystem: watchSystemTheme } = useTheme()

// Ask the running executable rather than the static frontend bundle:
 // the latter may have been rebuilt independently of the server.
const version = ref('')
async function loadBuildVersion() {
  try {
    const response = await fetch('/api/version', { cache: 'no-store', signal: AbortSignal.timeout(6000) })
    if (!response.ok) return
    const info = await response.json()
    if (typeof info.version === 'string' && info.version) version.value = info.version
  } catch { /* Leave the plain product name if the server is unreachable. */ }
}
useHead({
  title: computed(() => version.value ? 'HomeStore v' + version.value : 'HomeStore'),
  htmlAttrs: {
    lang: locale,
    'data-theme': theme,
    'data-accent': accent,
  },
})

// Прячется по настройке, а настройки приезжают после монтирования: до ответа
// блок виден, как и раньше, и исчезает сам. Прыгать им на сервере нельзя —
// настройки читаются с токеном, который живёт в localStorage.

const { next: triggerSearch } = useSearchTrigger()

// Клавиатурный буфер-сканер, работающий на любой странице: отсканированный
// код «эмулирует» переход на главную с ?scan=<code>, где его обрабатывает
// главная страница (в сохранённом режиме сессии).
const buffer = new ScanBuffer()
let scanTimer: ReturnType<typeof setTimeout> | null = null
const scanQueue = useState<QueuedScan[]>('hardware-scan-queue', () => [])
let openingScanner = false
const SCAN_DEBOUNCE_MS = 100

function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false
  const tag = target.tagName.toLowerCase()
  return tag === 'input' || tag === 'textarea' || tag === 'select' || target.isContentEditable
}

function finishScan() {
  if (scanTimer) clearTimeout(scanTimer)
  scanTimer = null
  const result = buffer.finish()
  if (result.overflow) {
    $notify.add(t('main.scan_too_long'), { type: 'error', timer: 8 })
  } else if (result.code) {
    void submitScan(result.code)
  }
}

function onKeydown(e: KeyboardEvent) {
  if (isEditableTarget(e.target) || e.ctrlKey || e.metaKey || e.altKey || e.isComposing) {
    if (buffer.pending) {
      buffer.finish()
      if (scanTimer) clearTimeout(scanTimer)
      scanTimer = null
    }
    return
  }
  if (e.repeat || router.currentRoute.value.path === '/login') return
  if (e.key === 'Enter' || e.key === 'Tab') {
    if (buffer.pending) {
      e.preventDefault()
      finishScan()
    }
    return
  }
  const key = keyToLatin(e)
  if (!key) return
  buffer.append(key)
  if (scanTimer) clearTimeout(scanTimer)
  scanTimer = setTimeout(finishScan, SCAN_DEBOUNCE_MS)
}

async function submitScan(code: string) {
  // A FIFO independent of navigation preserves consecutive identical scans.
  // Route changes are only for opening the page, not for transporting events.
  if (router.currentRoute.value.path === '/login') return
  if (!window.dispatchEvent(new CustomEvent('homestore-placement-scan', { detail: code, cancelable: true }))) return
  if (router.currentRoute.value.path.replace(/\/$/, '') === '/inventory/session') {
    if (window.dispatchEvent(new CustomEvent('homestore-inventory-scan', { detail: code, cancelable: true }))) {
      $notify.add(t('inventory.not_ready'), { type: 'error', timer: 5 })
    }
    return
  }
  if (!enqueueScan(scanQueue.value, { code, actor: scanActor() })) {
    $notify.add(t('main.scan_queue_full'), { type: 'error', timer: 10 })
    return
  }
  if (router.currentRoute.value.path === '/' || openingScanner) return
  openingScanner = true
  try {
    await router.push({ path: '/' })
  } catch (err) {
    $notify.add(formatApiError(err, t('notify.search_failed')), { type: 'error', timer: 10 })
  } finally {
    openingScanner = false
  }
}

onMounted(() => {
  void loadBuildVersion()
  void pollUpdateNotice()
  updatePoll=setInterval(()=>void pollUpdateNotice(),60000)
  document.addEventListener("visibilitychange",pollUpdateNotice)
  window.addEventListener("homestore-update-settings",updateSettingsChanged)
  window.addEventListener("storage",updateSettingsStorage)
  window.addEventListener('keydown', onKeydown)
  // Настройки нужны в двух местах приложения: в шапке (меню) и здесь (блок
  // «Код»). Грузим из корня один раз — оба берут одно и то же состояние.
  loadOptions()
  // Системную тему знает только браузер: на сервере prefers-color-scheme нет.
  watchSystemTheme()
})

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKeydown)
  updateDisposed=true
  if(updatePoll)clearInterval(updatePoll)
  document.removeEventListener('visibilitychange',pollUpdateNotice)
  window.removeEventListener('homestore-update-settings',updateSettingsChanged)
  window.removeEventListener('storage',updateSettingsStorage)
  if (scanTimer) clearTimeout(scanTimer)
})

async function doSearch(q: string) {
  try {
    // Навигация сразу: страница поиска сама покажет спиннер и сделает запрос.
    await router.push({ path: '/search', query: { q } })
    // Если уже на /search с тем же q — route.query не изменится и watch не
    // сработает; форсируем повторный поиск меткой-триггером.
    triggerSearch()
  } catch (err: any) {
    $notify.add(formatApiError(err, t('notify.search_failed')), { type: 'error', timer: 10 })
  }
}
</script>

<style>
body {
  /*
   * Поля браузера по умолчанию (8px) не сброшены, и страница становилась на
   * 16px выше окна: 8px сверху и 8px снизу. На ноутбуке с высотой 965px из-за
   * этих шестнадцати пикселей появлялся вертикальный скролл там, где весь
   * список с кнопками пагинации и так помещался — и страница казалась
   * «длиннее», чем она есть.
   */
  margin: 0;
  background: var(--bg);
  color: var(--text-secondary);
  font-family: 'Ubuntu Condensed', sans-serif;
}

@keyframes progress {
  0% {
    transform: scaleX(0);
  }
  100% {
    transform: scaleX(1);
  }
}

.notify-pool {
  position: fixed;
  right: 20px;
  bottom: 20px;
  display: flex;
  flex-direction: column;
  gap: 10px;
  width: 100%;
  max-width: 400px;
  /*
    Ограничение высоты появилось из-за мультизагрузки: уведомление получает
    каждый файл, и пачка из пятнадцати снимков расталкивала бы столбик за
    верхний край экрана. Теперь столбик растёт вверх до 80% высоты окна и
    дальше прокручивается.
  */
  max-height: 80vh;
  overflow-y: auto;
  z-index: 999;
}

.notification {
  position: relative;
  overflow: hidden;
  min-height: 52px;
  padding: 15px 48px 15px 18px;
  border: 1px solid var(--border);
  border-left: 4px solid var(--text-muted);
  border-radius: 6px;
  background-color: var(--bg-elevated);
  box-shadow: 0 8px 24px color-mix(in srgb, var(--info-bg) 45%, transparent);
  color: var(--text);
  font-size: 13px;
  line-height: 1.5;
}

.notification > span {
  display: block;
}

.notification > span + span {
  margin-top: 6px;
}

.notification__heading {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-bottom: 6px;
  font-size: 15px;
}

.notification__heading svg {
  width: 22px;
  height: 22px;
  flex: none;
}

/*
 * Ссылки внутри уведомления. Уведомление может перечислять предметы — с
 * коллизиями по кодам, — и без перехода по ссылке название пришлось бы искать
 * в списке вручную. Отступ как у строк текста, иначе список прилипает к
 * заголовку.
 */
.notification__link {
  display: block;
  margin-top: 4px;
  color: var(--info-hover);
  font-size: 13px;
  line-height: 1.4;
  text-decoration: none;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.notification__link:hover {
  color: var(--link-hover);
  text-decoration: underline;
}

.notification__more {
  margin-top: 4px;
  color: var(--text-muted);
  font-size: 12px;
}

.notification--success {
  border-left-color: var(--success);
}
.notification--success .progress {
  background-color: var(--success);
}

.notification--print-ready {
  border: 2px solid var(--success);
  border-left-width: 6px;
  background-color: var(--success-bg);
  color: var(--success-ink);
}
.notification--print-ready .progress {
  background-color: var(--success);
}
.notification--print-ready .notification__link {
  display: inline-flex;
  margin-top: 10px;
  padding: 6px 12px;
  border-radius: 5px;
  background-color: var(--success);
  color: var(--success-contrast);
  font-weight: 600;
}
.notification--print-ready .notification__link:hover {
  background-color: var(--success-hover);
  color: var(--success-contrast);
  text-decoration: none;
}

.notification--error,
.notification--danger {
  border-left-color: var(--danger);
}
.notification--error .progress,
.notification--danger .progress {
  background-color: var(--danger);
}

.notification--warning {
  border-left-color: var(--warn);
}
.notification--warning .progress {
  background-color: var(--warn);
}

.notification--info {
  border-left-color: var(--info);
}
.notification--info .progress {
  background-color: var(--info);
}

.notification .delete {
  position: absolute;
  top: 10px;
  right: 10px;
  width: 28px;
  height: 28px;
  border: 0;
  border-radius: 5px;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  transition:
    color 0.15s ease,
    background-color 0.15s ease;
}

.notification .delete::before,
.notification .delete::after {
  content: '';
  position: absolute;
  top: 13px;
  left: 7px;
  width: 14px;
  height: 2px;
  border-radius: 1px;
  background-color: currentColor;
}

.notification .delete::before {
  transform: rotate(45deg);
}

.notification .delete::after {
  transform: rotate(-45deg);
}

.notification .delete:hover {
  background-color: var(--bg-elevated);
  color: var(--text);
}

.notification .progress {
  height: 3px;
  width: 100%;
  position: absolute;
  left: 0;
  right: 0;
  bottom: 0;
  transform-origin: left;
  background-color: var(--text-muted);
  opacity: 0.8;
  animation: progress linear;
  animation-direction: reverse;
  animation-fill-mode: forwards;
}

@media (max-width: 768px) {
  .page {
    padding: 12px !important;
  }

  input,
  select,
  textarea {
    font-size: 16px !important;
  }
}
</style>

<style scoped>
.page {
  min-height: 100vh;
  padding: 24px 20px;
  max-width: 1200px;
  width: 100%;
  margin: 0 auto;
  display: flex;
  flex-direction: column;
  box-sizing: border-box;
}

.page-divider {
  border: none;
  height: 1px;
  /*
   * Отступ от меню до линии — половина прежнего. Меню занимает три строки на
   * узком экране, и на высоком окне пустое поле съедало место, из-за чего
   * кнопки пагинации в списке предметов уезжали за нижний край: список
   * показан, а «вперёд/назад» — нет, и страница выглядит короткой, хотя
   * записей много.
   */
  margin: 9px 0 8px;
  background: linear-gradient(to right, var(--bg-hover), var(--bg-elevated) 30%, var(--bg-hover));
}
</style>
