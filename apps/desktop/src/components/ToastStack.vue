<script setup lang="ts">
import { AlertCircle, CheckCircle2, Info, X } from '@lucide/vue'
import { useToast } from '../composables/useToast'

const { toasts, dismiss } = useToast()
</script>

<template>
  <Teleport to="body">
    <div v-if="toasts.length" class="toast-stack" aria-live="polite">
      <div
        v-for="item in toasts"
        :key="item.id"
        class="toast"
        :data-tone="item.tone"
        role="status"
      >
        <component
          :is="item.tone === 'success' ? CheckCircle2 : item.tone === 'info' ? Info : AlertCircle"
          :size="15"
          class="toast-icon"
          aria-hidden="true"
        />
        <span class="toast-msg">{{ item.message }}</span>
        <button type="button" class="toast-close" aria-label="Dismiss" @click="dismiss(item.id)">
          <X :size="13" />
        </button>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.toast-stack {
  position: fixed;
  right: 16px;
  bottom: 16px;
  z-index: 90;
  display: flex;
  flex-direction: column;
  gap: 8px;
  max-width: min(380px, calc(100vw - 32px));
}

.toast {
  display: flex;
  align-items: flex-start;
  gap: 9px;
  padding: 10px 12px;
  border-radius: var(--radius-md);
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  color: var(--text-primary);
  box-shadow: var(--shadow-lg);
  font-size: 12.5px;
}

.toast[data-tone="success"] {
  border-color: var(--success-border);
}

.toast[data-tone="success"] .toast-icon {
  color: var(--success);
}

.toast[data-tone="warning"] {
  border-color: var(--warning-border);
}

.toast[data-tone="warning"] .toast-icon {
  color: var(--warning);
}

.toast[data-tone="danger"] {
  border-color: var(--danger-border);
}

.toast[data-tone="danger"] .toast-icon {
  color: var(--danger);
}

.toast[data-tone="info"] .toast-icon {
  color: var(--accent);
}

.toast-icon {
  flex: none;
  margin-top: 2px;
}

.toast-msg {
  flex: 1;
  line-height: 1.45;
  overflow-wrap: anywhere;
}

.toast-close {
  border: 0;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  padding: 2px;
  border-radius: 4px;
  flex: none;
}

.toast-close:hover {
  color: var(--text-primary);
  background: var(--bg-hover);
}
</style>
