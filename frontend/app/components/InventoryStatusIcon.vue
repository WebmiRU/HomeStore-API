<template><svg class="inventory-icon" :class="'status-'+status" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
  <template v-if="status==='misplaced'"><path d="m3 8 9-5 9 5-9 5-9-5zM3 8v9l9 5 9-5V8M12 13v9"/><path d="M7 5.5 17 11"/></template>
  <template v-else-if="status==='unknown'"><path d="M4 5H2v4M20 5h2v4M4 19H2v-4M20 19h2v-4M6 7v10M10 7v10M14 7v10M18 7v10"/></template>
  <template v-else><circle cx="12" cy="12" r="9"/><path v-if="status==='found'" d="m8 12 3 3 5-6"/><path v-else-if="status==='missing'" d="m9 9 6 6m0-6-6 6"/><path v-else-if="status==='shortage'" d="M8 12h8"/><path v-else d="M8 12h8m-4-4v8"/></template>
</svg></template>
<script setup lang="ts">defineProps<{status:string}>()</script>
<style scoped>.inventory-icon{width:24px;height:24px;flex-shrink:0}.status-found{color:#2eab65}.status-missing{color:#df5959}.status-shortage,.status-extra,.status-misplaced{color:#d99a2c}.status-unknown{color:#8997a7}</style>
