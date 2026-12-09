<template>
  <fieldset class="backup-fields" :disabled="disabled">
    <label
      ><input v-model="options.include_images" type="checkbox" />
      {{ t('system.include_images') }}</label
    >
    <label
      ><input v-model="options.include_config" type="checkbox" />
      {{ t('system.include_config') }}</label
    >
    <div class="suboptions">
      <label
        ><input
          v-model="options.include_db_credentials"
          :disabled="!options.include_config"
          type="checkbox"
        />
        {{ t('system.include_db_credentials') }}</label
      >
      <label
        ><input
          v-model="options.include_s3_credentials"
          :disabled="!options.include_config"
          type="checkbox"
        />
        {{ t('system.include_s3_credentials') }}</label
      >
    </div>
    <small
      v-if="
        options.include_config && (options.include_db_credentials || options.include_s3_credentials)
      "
      >{{ t('system.secrets_warning') }}</small
    >
  </fieldset>
</template>
<script setup lang="ts">
import type { BackupOptions } from '~/utils/systemApi'
defineProps<{ options: BackupOptions; disabled?: boolean }>()
const { t } = useI18n()
</script>
<style scoped>
.backup-fields {
  display: flex;
  flex-direction: column;
  gap: 12px;
  border: 0;
  padding: 0;
  margin: 0;
}
.backup-fields label {
  display: flex;
  gap: 8px;
  align-items: center;
}
.suboptions {
  padding-left: 25px;
  display: flex;
  flex-direction: column;
  gap: 10px;
}
.suboptions:has(input:disabled) {
  opacity: 0.55;
}
small {
  color: var(--text-muted);
}
</style>
