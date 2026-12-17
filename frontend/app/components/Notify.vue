<template>
  <Transition name="notify">
    <div v-if="visible" :class="`notification--${type}`" class="notification" :role="type === 'print-ready' ? 'status' : undefined">
      <button class="delete" :aria-label="t('common.close')" @click="close"></button>
      <div v-if="heading" class="notification__heading">
        <svg v-if="type === 'print-ready'" aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <path d="M6 9V2h12v7M6 18H4a2 2 0 0 1-2-2v-5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2v5a2 2 0 0 1-2 2h-2" />
          <path d="M6 14h12v8H6zM17 12h2" />
        </svg>
        <strong>{{ heading }}</strong>
      </div>
      <span v-for="(line, idx) in messageLines" :key="idx">{{ line }}</span>
      <NuxtLink
        v-for="(link, idx) in links"
        :key="`l${idx}`"
        :to="link.to"
        class="notification__link"
        @click="close"
        >{{ link.label }}</NuxtLink
      >
      <span v-if="more" class="notification__more">{{ more }}</span>
      <div v-if="timer" class="progress" :style="{ animationDuration: timer + 's' }"></div>
    </div>
  </Transition>
</template>

<script setup lang="ts">
const props = defineProps({
  id: {
    type: Number,
    required: true,
  },
  message: {
    type: String,
    default: '',
  },
  heading: {
    type: String,
    default: '',
  },
  type: {
    type: String,
    default: 'success',
  },
  timer: {
    type: Number,
    default: 5,
  },
  /**
   * Ссылки под текстом. Нужны уведомлениям, в которых перечисляют предметы:
   * названия без возможности на них перейти пришлось бы искать вручную.
   */
  links: {
    type: Array as PropType<Array<{ label: string; to: string }>>,
    default: () => [],
  },
  /** Подпись про то, что список не показан целиком, например «…». */
  more: {
    type: String,
    default: '',
  },
})

const emit = defineEmits(['close'])
const { t } = useI18n()
const visible = ref(true)
const messageLines = computed(() => props.message.split('\n').filter(Boolean))
let timerHandle: ReturnType<typeof setTimeout> | undefined
let closeHandle: ReturnType<typeof setTimeout> | undefined

function close() {
  if (!visible.value) return
  visible.value = false
  if (timerHandle) clearTimeout(timerHandle)
  closeHandle = setTimeout(() => {
    emit('close', props.id)
  }, 300)
}

onMounted(() => {
  if (props.timer > 0) {
    timerHandle = setTimeout(() => {
      close()
    }, props.timer * 1000)
  }
})

onBeforeUnmount(() => {
  if (timerHandle) clearTimeout(timerHandle)
  if (closeHandle) clearTimeout(closeHandle)
})
</script>

<style scoped>
.notify-enter-active,
.notify-leave-active {
  transition: all 0.3s ease;
}
.notify-enter-from {
  opacity: 0;
  transform: translateY(-10px);
}
.notify-leave-to {
  opacity: 0;
  transform: translateY(-10px);
}
</style>
