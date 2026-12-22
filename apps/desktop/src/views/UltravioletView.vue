<script setup lang="ts">
import { computed } from 'vue'
import EmptyDeviceState from '../components/EmptyDeviceState.vue'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'

const { copy, formatNumber } = useI18n()
const { connected, uvFrame, uvData, metrics } = useInstrument()

const uvUnsupported = computed(() => {
  const metric = metrics.value.ultraviolet
  return metric?.state === 'unsupported' || (metric?.state === 'sensorError' && metric.code === -2)
})

const uviValue = computed(() => uvData.value?.daylightUvi ?? null)

const uviLevel = computed(() => {
  const v = uviValue.value
  if (v == null) return null
  if (v < 3) return { index: 0, tone: 'badge-success' }
  if (v < 6) return { index: 1, tone: 'badge-warning' }
  if (v < 8) return { index: 2, tone: 'badge-warning' }
  if (v < 11) return { index: 3, tone: 'badge-danger' }
  return { index: 4, tone: 'badge-danger' }
})

const gaugePercent = computed(() => {
  const v = uviValue.value
  if (v == null) return 0
  return Math.max(0, Math.min(100, (v / 12) * 100))
})

const uvStatus = computed(() => {
  const m = metrics.value.ultraviolet
  if (!m) return copy.value.status.pending
  if (m.state === 'sample') return m.flags & 1 ? copy.value.status.saturated : copy.value.status.live
  if (m.state === 'unsupported' || (m.state === 'sensorError' && m.code === -2)) return copy.value.status.unsupported
  return m.code === -6 ? copy.value.status.stale : `${copy.value.status.sensorError} (${m.code})`
})
</script>

<template>
  <div class="view-stack">
    <div class="view-header">
      <div class="view-heading">
        <h1>{{ copy.views.uv }}</h1>
        <p>{{ copy.viewDescriptions.uv }}</p>
      </div>
    </div>

    <EmptyDeviceState v-if="!connected" />

    <section v-else-if="uvUnsupported" class="panel" role="status">
      <header class="panel-header">
        <h2 class="panel-title">{{ copy.uv.unsupportedTitle }}</h2>
      </header>
      <div class="panel-body">
        <p>{{ copy.uv.unsupportedDescription }}</p>
      </div>
    </section>

    <div v-else class="split-equal">
      <section class="panel">
        <header class="panel-header">
          <div class="panel-title-group">
            <h2 class="panel-title">{{ copy.uv.indexCard }}</h2>
            <p class="panel-subtitle">{{ copy.uv.daylightUvi }}</p>
          </div>
          <span v-if="uviLevel" class="badge" :class="uviLevel.tone">
            {{ copy.uv.levels[uviLevel.index] }}
          </span>
        </header>
        <div class="panel-body uvi-body">
          <div class="uvi-hero mono">
            {{ formatNumber(uviValue, 1) }}
          </div>

          <div class="uvi-gauge-wrap">
            <div class="uvi-track" aria-hidden="true">
              <div
                v-if="uviValue != null"
                class="uvi-marker"
                :style="{ left: `${gaugePercent}%` }"
              ></div>
            </div>
            <div class="uvi-scale mono">
              <span>0</span>
              <span>3</span>
              <span>6</span>
              <span>8</span>
              <span>11+</span>
            </div>
          </div>

          <p class="uvi-note">{{ copy.uv.rangeNote }}</p>
        </div>
      </section>

      <section class="panel">
        <header class="panel-header">
          <h2 class="panel-title">{{ copy.uv.detailsCard }}</h2>
          <span class="badge">{{ uvStatus }}</span>
        </header>
        <div class="panel-body">
          <dl class="kv-list">
            <div class="kv-row">
              <dt>{{ copy.uv.rawCounts }}</dt>
              <dd>{{ formatNumber(uvData?.counts, 0) }}</dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.uv.equivalentCounts }}</dt>
              <dd>{{ formatNumber(uvData?.equivalentCounts, 0) }}</dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.uv.daylightUvi }}</dt>
              <dd>{{ formatNumber(uvData?.daylightUvi, 1) }}</dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.spectrum.exposure }}</dt>
              <dd>{{ uvData ? formatNumber(uvData.integrationUs / 1000, 1, ' ms') : '—' }}</dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.spectrum.gain }}</dt>
              <dd>{{ uvData ? formatNumber(uvData.gainMilli / 1000, 1, '×') : '—' }}</dd>
            </div>
            <div class="kv-row">
              <dt>{{ copy.spectrum.deviceTime }}</dt>
              <dd>{{ formatNumber(uvFrame?.timestampMs, 0, ' ms') }}</dd>
            </div>
          </dl>
        </div>
      </section>
    </div>
  </div>
</template>

<style scoped>
.uvi-body {
  display: flex;
  flex-direction: column;
  gap: 18px;
}

.uvi-hero {
  font-size: 46px;
  font-weight: 700;
  line-height: 1.05;
  letter-spacing: -0.04em;
  color: var(--text-primary);
}

.uvi-gauge-wrap {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.uvi-track {
  position: relative;
  height: 12px;
  border-radius: var(--radius-pill);
  background: linear-gradient(
    90deg,
    #16a34a 0%,
    #16a34a 25%,
    #eab308 25%,
    #eab308 50%,
    #f97316 50%,
    #f97316 67%,
    #dc2626 67%,
    #dc2626 90%,
    #9333ea 90%,
    #9333ea 100%
  );
}

.uvi-marker {
  position: absolute;
  top: 50%;
  width: 18px;
  height: 18px;
  border-radius: 50%;
  background: #ffffff;
  border: 3px solid #0f172a;
  box-shadow: 0 2px 6px rgba(0, 0, 0, 0.35);
  transform: translate(-50%, -50%);
  transition: left 0.2s ease;
}

.uvi-scale {
  display: flex;
  justify-content: space-between;
  font-size: 11px;
  color: var(--text-muted);
}

.uvi-note {
  font-size: 12px;
  color: var(--text-muted);
  line-height: 1.5;
}
</style>
