import { isTauri } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { computed, ref, watch } from 'vue'

export type Appearance = 'system' | 'light' | 'dark'

const THEME_KEY = 'tinyspec.appearance'
const stored = typeof localStorage !== 'undefined' ? localStorage.getItem(THEME_KEY) : null
const appearance = ref<Appearance>(stored === 'light' || stored === 'dark' ? stored : 'system')
const media = typeof matchMedia !== 'undefined' ? matchMedia('(prefers-color-scheme: dark)') : null
const systemDark = ref(media?.matches ?? false)

media?.addEventListener('change', (event) => {
  systemDark.value = event.matches
})

const theme = computed<'light' | 'dark'>(() =>
  appearance.value === 'system'
    ? (systemDark.value ? 'dark' : 'light')
    : appearance.value,
)

watch(theme, (resolved) => {
  document.documentElement.dataset.theme = resolved
}, { immediate: true })

watch(appearance, (mode) => {
  localStorage.setItem(THEME_KEY, mode)
  if (isTauri()) {
    void getCurrentWindow()
      .setTheme(mode === 'system' ? null : mode)
      .catch((error) => console.error('set native window appearance', error))
  }
}, { immediate: true })

export function useAppearance() {
  return {
    appearance,
    theme,
    setAppearance(mode: Appearance) {
      appearance.value = mode
    },
  }
}
