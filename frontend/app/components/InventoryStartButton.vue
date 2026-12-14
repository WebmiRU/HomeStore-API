<template>
  <NuxtLink
    :to="{ path: '/inventory/session', query: { kind, root } }"
    class="inventory-start-button"
  >
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <rect x="8" y="3" width="8" height="4" rx="1.5" />
      <path d="M16 5h2a2 2 0 0 1 2 2v13a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2h2" />
      <path d="m8 12 1.5 1.5L12 11M14 12h3M8 17l1.5 1.5L12 16M14 17h3" />
    </svg>
    <span>{{ t('inventory.start') }}</span>
  </NuxtLink>
</template>

<script setup lang="ts">
defineProps<{ kind: 'store' | 'warehouse'; root: number | string }>()
const { t } = useI18n()
</script>

<style scoped>
.inventory-start-button {
  display: inline-flex;
  box-sizing: border-box;
  align-items: center;
  justify-content: center;
  gap: 8px;
  min-height: 40px;
  max-width: 100%;
  padding: 8px 16px;
  border: 1px solid var(--border);
  border-radius: 6px;
  background: var(--bg-elevated);
  color: var(--text);
  font: inherit;
  font-size: 14px;
  font-weight: 600;
  line-height: 1.35;
  text-decoration: none;
  cursor: pointer;
  transition: background-color .15s, border-color .15s, color .15s;
}
.inventory-start-button:hover {
  background: var(--info-bg);
  border-color: var(--info);
  color: var(--info-ink);
  text-decoration: none;
}
.inventory-start-button:focus-visible {
  outline: 2px solid var(--info);
  outline-offset: 3px;
}
.inventory-start-button svg {
  width: 19px;
  height: 19px;
  flex: 0 0 19px;
}
</style>
