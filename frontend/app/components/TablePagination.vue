<template>
  <div class="pagination" v-if="lastPage > 1 || selectableSize">
    <div v-if="lastPage > 1" class="page-nav">
    <button :disabled="disabled || page <= 1" @click="$emit('go', page - 1)" class="page-btn">
      ← {{ t('common.back') }}
    </button>
    <span class="page-info">{{ page }} / {{ lastPage }}</span>
    <button :disabled="disabled || page >= lastPage" @click="$emit('go', page + 1)" class="page-btn">
      {{ t('common.forward') }} →
    </button>
    </div>
    <div v-else class="page-nav"><span class="page-info">{{ page }} / {{ Math.max(1,lastPage) }}</span></div>
    <label v-if="selectableSize" class="page-size">
      <span>{{ t('list_common.per_page') }}</span>
      <select :value="size ?? perPage" :disabled="disabled" @change="changeSize(Number(($event.target as HTMLSelectElement).value))">
        <option v-for="size in PAGE_SIZES" :key="size" :value="size">{{size}}</option>
      </select>
    </label>
  </div>
</template>

<script setup lang="ts">
// Пагинация индексных таблиц.
//
// Раньше разметка и стили этой полосы жили в странице предметов, а список
// хранилищ и поиск обходились без постраничного вывода. Три копии одного и
// того же разъезжались: добавили в одну — забыли про другую. Здесь она одна.

import { PAGE_SIZES } from '~/utils/pageSize'
const { t } = useI18n()
const { perPage, setPerPage } = usePageSize()

const props = withDefaults(
  defineProps<{
    page: number
    lastPage: number
    selectableSize?: boolean
    size?: number
    disabled?: boolean
  }>(),
  {
    page: 1,
    lastPage: 1,
    selectableSize: false,
  },
)

const emit = defineEmits<{ go: [page: number]; size: [size: number] }>()
function changeSize(value: number) {
  if (props.size !== undefined) emit('size', value)
  else void setPerPage(value)
}
</script>

<style scoped>
.pagination {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 16px;
  margin-top: 20px;
}

.page-nav{display:flex;align-items:center;gap:12px;flex-wrap:wrap}
.page-size{display:flex;align-items:center;gap:8px;margin-inline-start:auto;font-size:13px;color:var(--text-secondary)}
.page-size select{min-width:76px;padding:6px 10px;border:1px solid var(--border-strong);border-radius:4px;background:var(--bg-elevated);color:var(--text);font:inherit;cursor:pointer}
.page-btn {
  padding: 6px 14px;
  font-size: 13px;
  background: var(--bg-hover);
  color: var(--text-secondary);
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  cursor: pointer;
}

.page-btn:hover:not(:disabled) {
  background: color-mix(in srgb, var(--bg-hover) 70%, var(--text));
}

.page-btn:disabled {
  opacity: 0.4;
  cursor: default;
}

.page-info {
  font-size: 13px;
  color: var(--text-muted);
}
</style>
