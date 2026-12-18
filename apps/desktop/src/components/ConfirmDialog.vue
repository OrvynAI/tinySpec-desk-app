<script setup lang="ts">
import { AlertTriangle } from '@lucide/vue'
import { useI18n } from '../composables/useI18n'

defineProps<{
  open: boolean
  title: string
  body: string
  confirmLabel?: string
  danger?: boolean
}>()

const emit = defineEmits<{
  cancel: []
  confirm: []
}>()

const { copy } = useI18n()
</script>

<template>
  <Teleport to="body">
    <div v-if="open" class="modal-backdrop" @click.self="emit('cancel')">
      <div class="modal" role="alertdialog" aria-modal="true" :aria-label="title">
        <div class="modal-head">
          <span class="modal-icon" :class="{ danger }">
            <AlertTriangle :size="18" />
          </span>
          <h3>{{ title }}</h3>
        </div>
        <p class="modal-body">{{ body }}</p>
        <div class="modal-actions">
          <button type="button" class="btn" @click="emit('cancel')">
            {{ copy.confirm.cancel }}
          </button>
          <button
            type="button"
            class="btn"
            :class="danger ? 'btn-danger' : 'btn-primary'"
            @click="emit('confirm')"
          >
            {{ confirmLabel ?? copy.confirm.confirm }}
          </button>
        </div>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.modal-backdrop {
  position: fixed;
  inset: 0;
  z-index: 80;
  background: var(--bg-overlay);
  display: grid;
  place-items: center;
  padding: 16px;
}

.modal {
  width: min(420px, 100%);
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-lg);
  box-shadow: var(--shadow-lg);
  padding: 18px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.modal-head {
  display: flex;
  align-items: center;
  gap: 10px;
}

.modal-icon {
  width: 34px;
  height: 34px;
  border-radius: var(--radius-sm);
  background: var(--warning-soft);
  color: var(--warning);
  display: grid;
  place-items: center;
  flex: none;
}

.modal-icon.danger {
  background: var(--danger-soft);
  color: var(--danger);
}

.modal-head h3 {
  font-size: 15px;
  font-weight: 660;
}

.modal-body {
  font-size: 13px;
  line-height: 1.55;
  color: var(--text-secondary);
}

.modal-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 4px;
}
</style>
