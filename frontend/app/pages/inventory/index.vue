<template>
  <main class="inventory-history"><h3>{{t('inventory.history')}}</h3>
    <p v-if="loading">{{t('inventory.loading')}}</p><p v-else-if="error" role="alert">{{error}} <button @click="load">{{t('inventory.retry')}}</button></p>
    <p v-else-if="!rows.length">{{t('inventory.empty')}}</p>
    <div v-else class="table-wrap"><table><thead><tr><th>{{t('inventory.date')}}</th><th>{{t('inventory.location')}}</th><th>{{t('inventory.status')}}</th><th>{{t('inventory.method')}}</th><th>{{t('inventory.missing')}}</th><th>{{t('inventory.additional')}}</th></tr></thead>
    <tbody><tr v-for="r in rows" :key="r.id"><td>{{r.created_at}}</td><td><NuxtLink :to="{path:'/inventory/session',query:{id:r.id}}">{{r.title}}</NuxtLink></td><td>{{t(r.finished_at?'inventory.finished':'inventory.active')}}</td><td>{{t(r.mode==='mixed'?'inventory.mixed':r.mode==='quantity'?'inventory.quantity':'inventory.presence')}}</td><td>{{r.missing}}</td><td>{{r.extra}}</td></tr></tbody></table></div>
  </main>
</template>
<script setup lang="ts">
import {inventoryApi} from '~/utils/inventory'
const {t}=useI18n()
type History={id:number;title:string;created_at:string;finished_at:string|null;mode:string;missing:number;extra:number}
const rows=ref<History[]>([]),loading=ref(true),error=ref('')
async function load(){loading.value=true;error.value='';try{rows.value=(await inventoryApi<{data:History[]}>('')).data}catch(e){error.value=e instanceof Error?e.message:t('inventory.error')}finally{loading.value=false}}
onMounted(load)
</script>
<style scoped>.inventory-history{padding:1rem}.table-wrap{overflow:auto}table{width:100%;border-collapse:collapse;text-align:left}th,td{padding:.75rem;border-bottom:1px solid #8884}td a{font-weight:600}</style>
