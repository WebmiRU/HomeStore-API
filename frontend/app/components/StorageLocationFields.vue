<template>
  <div class="storage-fields">
    <label class="field"
      ><span>{{ t('system.storage_type') }}</span
      ><select v-model="location.type"
        ><option value="local">{{ t('system.local') }}</option
        ><option value="s3">S3</option></select
      ></label
    >
    <label v-if="location.type === 'local'" class="field"
      ><span>{{ t('system.path') }}</span
      ><input v-model="location.path" required
    /></label>
    <label v-else class="field"
      ><span>{{ t('system.s3_profile') }}</span
      ><select v-model="location.s3_id" required
        ><option disabled value="">{{ t('system.choose_s3') }}</option
        ><option v-for="profile in profiles" :key="profile.id" :value="profile.id"
          >{{ profile.name }} — {{ profile.bucket }}</option
        ></select
      ><small v-if="!profiles.length">{{ t('system.no_s3') }}</small></label
    >
  </div>
</template>
<script setup lang="ts">
import type { StorageLocation, S3Profile } from '~/utils/systemApi'
defineProps<{ location: StorageLocation; profiles: S3Profile[] }>()
const { t } = useI18n()
</script>
<style scoped>
.storage-fields,
.field {
  display: grid;
  gap: 8px;
}
.field span,
small {
  color: var(--text-muted);
}
input,
select {
  color: var(--text);
  background: var(--bg-elevated);
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  padding: 8px;
  font: inherit;
}
</style>
