<script setup lang="ts">
import { Cable } from '@lucide/vue'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'

const { copy } = useI18n()
const { drawerOpen, devices, connect } = useInstrument()
</script>

<template>
  <section class="empty-device panel">
    <span class="empty-icon" aria-hidden="true">
      <Cable :size="22" />
    </span>
    <h2>{{ copy.connection.emptyTitle }}</h2>
    <p>{{ copy.connection.emptyDesc }}</p>
    <div class="empty-actions">
      <button type="button" class="btn btn-primary" @click="drawerOpen = true">
        <Cable :size="15" aria-hidden="true" />
        {{ copy.connection.emptyAction }}
      </button>
      <button
        v-if="devices.length === 1"
        type="button"
        class="btn btn-soft"
        @click="connect(devices[0].id)"
      >
        {{ copy.connection.quickConnect }} · {{ devices[0].name }} ({{ devices[0].transport }})
      </button>
    </div>
  </section>
</template>

<style scoped>
.empty-device {
  padding: 36px 24px;
  display: flex;
  flex-direction: column;
  align-items: center;
  text-align: center;
  gap: 8px;
}

.empty-icon {
  width: 44px;
  height: 44px;
  border-radius: 12px;
  background: var(--accent-soft);
  color: var(--accent);
  display: grid;
  place-items: center;
  margin-bottom: 4px;
}

.empty-device h2 {
  font-size: 16px;
  font-weight: 660;
}

.empty-device p {
  max-width: 420px;
  font-size: 13px;
  color: var(--text-muted);
}

.empty-actions {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: 8px;
  margin-top: 8px;
}
</style>
