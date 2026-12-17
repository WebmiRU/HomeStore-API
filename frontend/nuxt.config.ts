// https://nuxt.com/docs/api/configuration/nuxt-config
export default defineNuxtConfig({
  ssr: false,
  compatibilityDate: '2025-07-15',
  devtools: { enabled: false },

  // Токены темы идут первыми: остальные стили берут цвета из переменных, и
  // порядок подключения здесь не декоративный.
  css: ['~/assets/fonts.css', '~/assets/theme.sass', '~/assets/template.sass', '~/assets/buttons.css', '~/assets/checkboxes.css'],


  app: {
    head: {
      title: 'HomeStore',
    },
  },

  devServer: {
    host: '0.0.0.0', // слушать все сетевые интерфейсы (доступ в локальной сети)
    port: 3000,
  },

  runtimeConfig: {
    // Embedded SPA always uses its local server as the same-origin API.
    public: {
      apiBaseUrl: '/',
    },
  },
})
