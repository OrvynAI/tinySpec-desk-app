<script setup lang="ts">
import {
  Activity,
  AudioLines,
  CircleDot,
  DownloadCloud,
  Eye,
  Layers,
  Palette,
  Radio,
  SlidersHorizontal,
  Sprout,
  SunMedium,
  Terminal,
  Waves,
  Zap,
} from '@lucide/vue'
import { useI18n } from '../composables/useI18n'
import { useInstrument, type ViewId } from '../composables/useInstrument'
import { useUpdates } from '../composables/useUpdates'

const { copy } = useI18n()
const { activeView, connected, visibleFrame, heldFrame, stale } = useInstrument()
const { firmwareReminder } = useUpdates()

const sections: {
  key: 'measurement' | 'instrument' | 'diagnostics'
  items: { id: ViewId; icon: typeof Activity }[]
}[] = [
  {
    key: 'measurement',
    items: [
      { id: 'spectrum', icon: Activity },
      { id: 'quality', icon: Palette },
      { id: 'cie', icon: CircleDot },
      { id: 'glass', icon: Layers },
      { id: 'blueLight', icon: Eye },
      { id: 'flicker', icon: AudioLines },
      { id: 'flash', icon: Zap },
      { id: 'ir', icon: Radio },
      { id: 'uv', icon: Waves },
      { id: 'plant', icon: Sprout },
    ],
  },
  {
    key: 'instrument',
    items: [
      { id: 'settings', icon: SlidersHorizontal },
      { id: 'updates', icon: DownloadCloud },
    ],
  },
  {
    key: 'diagnostics',
    items: [
      { id: 'diagnostics', icon: Terminal },
    ],
  },
]
</script>

<template>
  <aside class="nav-rail" :aria-label="copy.navGroups.measurement">
    <nav class="nav-scroll">
      <div v-for="section in sections" :key="section.key" class="nav-section">
        <div class="nav-group-title">{{ copy.navGroups[section.key] }}</div>
        <div class="nav-items">
          <button
            v-for="item in section.items"
            :key="item.id"
            type="button"
            class="nav-item"
            :aria-current="activeView === item.id ? 'page' : undefined"
            @click="activeView = item.id"
          >
            <component :is="item.icon" :size="16" class="nav-icon" aria-hidden="true" />
            <span class="nav-label">{{ copy.views[item.id] }}</span>
            <span
              v-if="item.id === 'updates' && firmwareReminder"
              class="nav-update-dot"
              data-kind="firmware"
              aria-hidden="true"
            ></span>
          </button>
        </div>
      </div>
    </nav>

    <div v-if="connected && visibleFrame" class="rail-footer">
      <div class="rail-telemetry-head">
        <span class="rail-telemetry-title">
          <SunMedium :size="13" aria-hidden="true" />
          {{ heldFrame ? copy.status.held : stale ? copy.status.stale : copy.status.live }}
        </span>
        <span
          v-if="visibleFrame.flags & 1"
          class="badge badge-warning"
        >{{ copy.status.saturated }}</span>
      </div>
      <div class="rail-telemetry-grid mono">
        <div>
          <span>{{ copy.spectrum.exposure }}</span>
          <strong>{{ (visibleFrame.integrationUs / 1000).toFixed(1) }} ms</strong>
        </div>
        <div>
          <span>{{ copy.spectrum.gain }}</span>
          <strong>{{ (visibleFrame.gainMilli / 1000).toFixed(1) }}×</strong>
        </div>
      </div>
    </div>
  </aside>
</template>

<style scoped>
.nav-rail {
  width: var(--rail-width);
  flex: none;
  display: flex;
  flex-direction: column;
  justify-content: space-between;
  background: var(--bg-rail);
  border-right: 1px solid var(--border-subtle);
  padding: 12px 10px;
  gap: 12px;
}

.nav-scroll {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.nav-section {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.nav-group-title {
  padding: 0 10px 4px;
  font-size: 11px;
  font-weight: 650;
  letter-spacing: 0.04em;
  text-transform: uppercase;
  color: var(--text-muted);
}

.nav-items {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.nav-item {
  display: flex;
  align-items: center;
  gap: 9px;
  width: 100%;
  height: 34px;
  padding: 0 10px;
  border: 1px solid transparent;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--text-secondary);
  font: 540 13px/1 var(--font-sans);
  cursor: pointer;
  text-align: left;
  transition: background-color 0.12s ease, color 0.12s ease, border-color 0.12s ease;
}

.nav-item:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.nav-item[aria-current="page"] {
  background: var(--accent-soft);
  border-color: var(--accent-border);
  color: var(--accent);
  font-weight: 620;
}

.nav-icon {
  flex: none;
  opacity: 0.85;
}

.nav-item[aria-current="page"] .nav-icon {
  opacity: 1;
}

.nav-label {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.nav-update-dot {
  margin-left: auto;
  width: 7px;
  height: 7px;
  border-radius: 50%;
  flex: none;
  background: var(--accent);
}

.nav-update-dot[data-kind="firmware"] {
  background: var(--warning);
}

.rail-footer {
  padding: 10px;
  border-radius: var(--radius-sm);
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.rail-telemetry-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
}

.rail-telemetry-title {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 11.5px;
  font-weight: 620;
  color: var(--text-secondary);
}

.rail-telemetry-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 6px;
}

.rail-telemetry-grid > div {
  display: flex;
  flex-direction: column;
  gap: 1px;
}

.rail-telemetry-grid span {
  font-family: var(--font-sans);
  font-size: 10.5px;
  color: var(--text-muted);
}

.rail-telemetry-grid strong {
  font-size: 12px;
  font-weight: 650;
  color: var(--text-primary);
}

@media (max-width: 820px) {
  .nav-rail {
    width: 100%;
    flex-direction: row;
    border-right: 0;
    border-bottom: 1px solid var(--border-subtle);
    padding: 8px 12px;
  }
  .nav-scroll {
    flex-direction: row;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }
  .nav-section {
    flex-direction: row;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
  }
  .nav-group-title,
  .rail-footer {
    display: none;
  }
  .nav-items {
    flex-direction: row;
    flex-wrap: wrap;
    gap: 4px;
  }
  .nav-item {
    width: auto;
    height: 30px;
    padding: 0 9px;
    font-size: 12.5px;
  }
}
</style>
