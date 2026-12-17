<template>
  <span class="collision-badge" :class="value===true?'collision-yes':value===false?'collision-no':'collision-unknown'">
    <svg v-if="value!==undefined" viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path v-if="value" d="M10 4v7m0 4h.01"/><path v-else d="m5 10 3 3 7-7"/>
    </svg>
    {{value===true?t('codes.collision_yes'):value===false?t('codes.collision_no'):'—'}}
  </span>
</template>
<script setup lang="ts">defineProps<{value?:boolean}>();const {t}=useI18n()</script>
<style scoped>
.collision-badge{display:inline-flex;align-items:center;justify-content:center;gap:3px;min-width:58px;padding:4px 9px;border-radius:999px;font-size:12px;font-weight:700;line-height:1.2;white-space:nowrap;box-sizing:border-box}
.collision-badge svg{width:15px;height:15px}
.collision-yes{background:var(--danger);color:var(--danger-contrast);box-shadow:inset 0 0 0 1px var(--danger-hover)}
.collision-no{background:var(--success);color:var(--success-contrast);box-shadow:inset 0 0 0 1px var(--success-hover)}
.collision-unknown{color:var(--text-muted);border:1px solid var(--border)}
</style>
