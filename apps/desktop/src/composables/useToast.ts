import { ref } from 'vue'

export type ToastTone = 'info' | 'success' | 'warning' | 'danger'

export interface ToastItem {
  id: number
  tone: ToastTone
  message: string
}

const toasts = ref<ToastItem[]>([])
let nextId = 1

export function useToast() {
  function push(message: string, tone: ToastTone = 'info', durationMs = 3600) {
    const id = nextId++
    toasts.value = [...toasts.value.slice(-3), { id, tone, message }]
    if (durationMs > 0) {
      setTimeout(() => dismiss(id), durationMs)
    }
    return id
  }

  function dismiss(id: number) {
    toasts.value = toasts.value.filter(item => item.id !== id)
  }

  return {
    toasts,
    push,
    dismiss,
    info: (message: string) => push(message, 'info'),
    success: (message: string) => push(message, 'success'),
    warning: (message: string) => push(message, 'warning', 5200),
    error: (message: string) => push(message, 'danger', 5500),
  }
}
