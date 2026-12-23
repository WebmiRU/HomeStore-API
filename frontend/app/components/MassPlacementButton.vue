<template>
  <button type="button" class="placement-button" :disabled="disabled || !items.length" @click="open = true">
    {{ t('placement.open') }}
  </button>
  <MassPlacementDialog v-if="open" :items="items" @close="open = false" @done="completed" />
</template>
<script setup lang="ts">
defineProps<{ items: { item_id: number; count: number }[]; disabled?: boolean }>()
const emit = defineEmits<{ done: [ids: number[]]; opened: [open: boolean] }>()
const { t } = useI18n()
const open = ref(false)
watch(open, value => emit('opened', value))
function completed(ids: number[]) { open.value = false; emit('done', ids) }
</script>
<style scoped>
.placement-button { border: 1px solid var(--border-strong); border-radius: 6px; background: var(--bg-elevated); color: var(--text); padding: 8px 12px; font: inherit; cursor: pointer; }
.placement-button:disabled { opacity: .5; cursor: not-allowed; }
</style>
