import { ref, watch } from 'vue'

const NIR_KEY = 'tinyspec.spectrumNir'
const showNir = ref(false)
try {
  showNir.value = localStorage.getItem(NIR_KEY) === '1'
} catch {
  // The preference remains usable when local storage is unavailable.
}

watch(showNir, enabled => {
  try {
    localStorage.setItem(NIR_KEY, enabled ? '1' : '0')
  } catch {
    // Keep the in-memory preference for the current session.
  }
})

export function useSpectrumDisplay() {
  return { showNir }
}
