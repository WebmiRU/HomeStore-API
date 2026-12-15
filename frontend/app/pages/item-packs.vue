<template><div><h3>{{t('item_packs.title')}}</h3><p><NuxtLink to="/item-import">{{t('item_packs.import')}}</NuxtLink></p><p><NuxtLink :to="{path:'/item-export',query:route.query}">{{t('item_packs.export')}}</NuxtLink></p></div></template>
<script setup lang="ts">const {t}=useI18n();const route=useRoute()</script>
