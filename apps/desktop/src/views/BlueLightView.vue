<script setup lang="ts">
import { Pause, Play, RefreshCw } from '@lucide/vue'
import { computed, onActivated, onDeactivated, onUnmounted, ref, watch } from 'vue'
import EmptyDeviceState from '../components/EmptyDeviceState.vue'
import MeasurementChart from '../components/MeasurementChart.vue'
import { useAppearance } from '../composables/useAppearance'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import {
  readBlueLightScreening,
  type BlueLightReading,
} from '../services/desktop'

const { theme } = useAppearance()
const { copy, formatNumber } = useI18n()
const { connected, syncingPage, ensureBackgroundSampling } = useInstrument()

const liveReading = ref<BlueLightReading | null>(null)
const heldReading = ref<BlueLightReading | null>(null)
const loading = ref(false)
const error = ref('')

let requestSeq = 0
let pollTimer: ReturnType<typeof setInterval> | undefined
let isActive = false

const reading = computed(() => heldReading.value ?? liveReading.value)
const isHeld = computed(() => heldReading.value != null)
const isValid = computed(() => reading.value?.state === 'ok')

const bandColors = ['#22c55e', '#84cc16', '#eab308', '#f97316', '#ef4444']

const activeBandIndex = computed(() => {
  const b = reading.value?.band
  return b != null && b >= 1 && b <= 5 ? b - 1 : -1
})

const activeBand = computed(() =>
  activeBandIndex.value >= 0 ? copy.value.blueLight.bands[activeBandIndex.value] : null,
)

const sliderPercent = computed(() => {
  const pos = reading.value?.sliderPosition
  if (pos == null || !Number.isFinite(pos)) return null
  return Math.max(2, Math.min(98, pos * 100))
})

const refBarPercent = computed(() => {
  const h = reading.value?.hPercent
  if (h == null || !Number.isFinite(h)) return null
  return Math.max(0, Math.min(100, (h / 200) * 100))
})

const stateMessage = computed(() => {
  const s = reading.value?.state
  if (!s) return copy.value.blueLight.states.invalid
  return copy.value.blueLight.states[s]
})

function formattedH(h: number | null | undefined): string {
  if (h == null || !Number.isFinite(h)) return '—'
  if (h < 0.01) return '<0.01%'
  if (h >= 999.95) return `${formatNumber(h, 0)}%`
  if (h >= 100) return `${formatNumber(h, 1)}%`
  return `${formatNumber(h, 2)}%`
}

async function fetchBlueLight(silent = false) {
  if (!isActive || !connected.value || loading.value) return
  if (silent && isHeld.value) return
  const ticket = ++requestSeq
  if (!silent) loading.value = true
  error.value = ''
  try {
    await ensureBackgroundSampling('blueLight')
    if (ticket !== requestSeq || !connected.value || !isActive) return
    const next = await readBlueLightScreening()
    if (ticket !== requestSeq) return
    liveReading.value = next
  } catch (cause) {
    if (ticket === requestSeq && !silent) {
      const msg = String(cause)
      if (!msg.includes('rejected (7)')) error.value = msg
    }
  } finally {
    if (ticket === requestSeq && !silent) loading.value = false
  }
}

function toggleHold() {
  if (heldReading.value) {
    heldReading.value = null
  } else if (liveReading.value) {
    heldReading.value = liveReading.value
  }
}

function startPolling() {
  stopPolling()
  if (!connected.value || !isActive) return
  void fetchBlueLight(false)
  pollTimer = setInterval(() => {
    if (connected.value && isActive && !isHeld.value) {
      void fetchBlueLight(true)
    }
  }, 900)
}

function stopPolling() {
  if (pollTimer !== undefined) {
    clearInterval(pollTimer)
    pollTimer = undefined
  }
}

watch(connected, (isConn) => {
  requestSeq += 1
  if (!isConn) {
    stopPolling()
    liveReading.value = null
    heldReading.value = null
    error.value = ''
    loading.value = false
  } else {
    startPolling()
  }
})

onActivated(() => {
  isActive = true
  startPolling()
})

onDeactivated(() => {
  isActive = false
  requestSeq += 1
  loading.value = false
  stopPolling()
})

onUnmounted(stopPolling)
</script>

<template>
  <div class="view-stack">
    <div class="view-header">
      <div class="view-heading">
        <h1>{{ copy.views.blueLight }}</h1>
        <p>{{ copy.viewDescriptions.blueLight }}</p>
      </div>
      <div v-if="connected" class="panel-actions">
        <span class="badge badge-accent">{{ copy.blueLight.estimateBadge }}</span>
        <span v-if="isHeld" class="badge badge-warning">{{ copy.status.held }}</span>
        <span v-if="syncingPage" class="badge badge-accent">{{ copy.connection.syncingPage }}</span>
        <button
          type="button"
          class="btn"
          :disabled="!liveReading && !heldReading"
          @click="toggleHold"
        >
          <component :is="isHeld ? Play : Pause" :size="14" aria-hidden="true" />
          {{ isHeld ? copy.blueLight.resume : copy.blueLight.hold }}
        </button>
        <button
          type="button"
          class="btn btn-primary"
          :disabled="loading"
          @click="fetchBlueLight(false)"
        >
          <RefreshCw :size="14" :class="{ spin: loading }" aria-hidden="true" />
          {{ loading ? copy.blueLight.reading : copy.blueLight.refresh }}
        </button>
      </div>
    </div>

    <EmptyDeviceState v-if="!connected" />

    <template v-else>
      <div v-if="error" class="banner banner-danger" role="alert">{{ error }}</div>

      <div class="banner banner-info">{{ copy.blueLight.disclaimer }}</div>

      <!-- 5-Band Custom Screening Gauge & Reference Scale -->
      <section class="panel">
        <header class="panel-header">
          <div class="panel-title-group">
            <h2 class="panel-title">{{ copy.blueLight.scaleTitle }}</h2>
            <p class="panel-subtitle">{{ stateMessage }}</p>
          </div>
          <div class="panel-actions">
            <span
              class="badge"
              :class="isValid ? 'badge-success' : reading?.state === 'saturated' ? 'badge-warning' : ''"
            >{{ activeBand ? `${activeBand.code} · ${activeBand.name}` : stateMessage }}</span>
            <span
              v-if="isValid && reading && !reading.sameFrame"
              class="badge mono"
            >{{ copy.blueLight.adjacentFrame }} Δ{{ formatNumber(reading.frameDeltaMs, 0, ' ms') }}</span>
            <span v-if="reading" class="badge mono">{{ formatNumber(reading.timestampMs, 0, ' ms') }}</span>
          </div>
        </header>

        <div class="panel-body gauge-layout">
          <div class="hero-band">
            <div
              class="hero-code mono"
              :style="activeBandIndex >= 0 ? { color: bandColors[activeBandIndex] } : undefined"
            >
              {{ activeBand ? activeBand.code : '—' }}
            </div>
            <div class="hero-meta">
              <strong class="hero-name">{{ activeBand ? activeBand.name : stateMessage }}</strong>
              <span class="hero-h mono">
                {{ copy.blueLight.hLabel }}: {{ formattedH(reading?.hPercent) }}
              </span>
            </div>
          </div>

          <div class="band-slider-wrap">
            <div class="band-track" role="img" :aria-label="copy.blueLight.scaleTitle">
              <div
                v-for="(band, idx) in copy.blueLight.bands"
                :key="band.code"
                class="band-seg"
                :data-active="idx === activeBandIndex"
                :data-valid="isValid"
                :style="{ backgroundColor: isValid ? bandColors[idx] : undefined }"
              >
                <span class="band-code mono">{{ band.code }}</span>
                <span class="band-range">{{ band.range }}</span>
              </div>
              <div
                v-if="sliderPercent != null && isValid"
                class="band-pointer"
                :style="{ left: `${sliderPercent}%` }"
              ></div>
            </div>
          </div>

          <div class="ref-scale">
            <div class="ref-scale-head">
              <span>{{ copy.blueLight.refBarTitle }}</span>
              <strong class="mono">{{ formattedH(reading?.hPercent) }}</strong>
            </div>
            <div class="ref-bar-track">
              <div
                v-if="refBarPercent != null && isValid"
                class="ref-bar-fill"
                :style="{ width: `${refBarPercent}%` }"
              ></div>
              <div class="ref-bar-center" title="100% Reference"></div>
            </div>
            <div class="ref-bar-ticks mono">
              <span>0%</span>
              <span>100%</span>
              <span>200%+</span>
            </div>
          </div>
        </div>
      </section>

      <!-- Detailed Metrics Grid -->
      <section class="kpi-grid-3">
        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.blueLight.hLabel }}</span></div>
          <div class="kpi-value">{{ formattedH(reading?.hPercent) }}</div>
          <div class="kpi-meta"><span>{{ copy.blueLight.hSub }}</span></div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.blueLight.luxLabel }}</span></div>
          <div class="kpi-value">
            {{ formatNumber(reading?.lux, reading?.lux != null && reading.lux >= 100 ? 1 : 2) }}<span v-if="reading?.lux != null" class="kpi-unit">lx</span>
          </div>
          <div class="kpi-meta"><span>{{ copy.quality.calibrationId }}: {{ reading?.calibrationId || '—' }}</span></div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.blueLight.eThrLabel }}</span></div>
          <div class="kpi-value">
            {{ formatNumber(reading?.eThrLux, 1) }}<span v-if="reading?.eThrLux != null" class="kpi-unit">lx</span>
          </div>
          <div class="kpi-meta"><span>1 W/m² ÷ K_B,v</span></div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.blueLight.kBvLabel }}</span></div>
          <div class="kpi-value">
            {{ reading?.kBvWPerLm != null ? reading.kBvWPerLm.toFixed(6) : '—' }}<span v-if="reading?.kBvWPerLm != null" class="kpi-unit">W/lm</span>
          </div>
          <div class="kpi-meta"><span>380–700 nm B(λ) / V(λ)</span></div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.blueLight.eBLabel }}</span></div>
          <div class="kpi-value">
            {{ reading?.eBWPerM2 != null ? reading.eBWPerM2.toFixed(5) : '—' }}<span v-if="reading?.eBWPerM2 != null" class="kpi-unit">W/m²</span>
          </div>
          <div class="kpi-meta"><span>K_B,v × Ev</span></div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.blueLight.blueShareLabel }}</span></div>
          <div class="kpi-value">
            {{ formatNumber(reading?.blueSharePercent, 1) }}<span v-if="reading?.blueSharePercent != null" class="kpi-unit">%</span>
          </div>
          <div class="kpi-meta"><span>400–500 nm / 380–780 nm</span></div>
        </article>
      </section>

      <!-- Relative Spectrum Plot with 400-500 nm Blue Band Highlight -->
      <section class="panel">
        <header class="panel-header">
          <h2 class="panel-title">{{ copy.blueLight.spectrumTitle }}</h2>
          <span v-if="reading?.modelId" class="badge mono">Model {{ reading.modelId }}</span>
        </header>
        <div class="plot-well">
          <MeasurementChart
            kind="firmwareSpectrum"
            :points="reading?.points ?? []"
            :theme="theme"
            :x-label="copy.spectrum.wavelength"
            :y-label="copy.spectrum.relativeIntensity"
            :highlight-band="[400, 500]"
          />
          <div v-if="!reading?.points.length" class="plot-overlay">
            <div class="plot-overlay-card">
              <strong>{{ stateMessage }}</strong>
              <p>{{ copy.blueLight.emptyHint }}</p>
            </div>
          </div>
        </div>
      </section>
    </template>
  </div>
</template>

<style scoped>
.gauge-layout {
  display: flex;
  flex-direction: column;
  gap: 18px;
}

.hero-band {
  display: flex;
  align-items: center;
  gap: 16px;
}

.hero-code {
  font-size: 36px;
  font-weight: 760;
  line-height: 1;
  min-width: 58px;
  color: var(--text-muted);
}

.hero-meta {
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.hero-name {
  font-size: 16px;
  font-weight: 650;
  color: var(--text-primary);
}

.hero-h {
  font-size: 13px;
  color: var(--text-secondary);
}

.band-slider-wrap {
  padding-top: 6px;
}

.band-track {
  position: relative;
  display: grid;
  grid-template-columns: repeat(5, minmax(0, 1fr));
  gap: 4px;
}

.band-seg {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 2px;
  padding: 10px 6px;
  border-radius: var(--radius-sm);
  background: var(--bg-surface-alt);
  color: var(--text-secondary);
  opacity: 0.72;
  transition: opacity 0.2s ease, transform 0.2s ease;
}

.band-seg[data-valid="true"] {
  color: #0b1018;
  opacity: 0.5;
}

.band-seg[data-active="true"] {
  opacity: 1;
  box-shadow: var(--shadow-sm);
}

.band-code {
  font-size: 13px;
  font-weight: 720;
}

.band-range {
  font-size: 11px;
  font-weight: 560;
  white-space: nowrap;
}

.band-pointer {
  position: absolute;
  top: -7px;
  bottom: -7px;
  width: 4px;
  margin-left: -2px;
  border-radius: 2px;
  background: var(--text-primary);
  box-shadow: 0 0 0 2px var(--bg-surface);
  transition: left 0.2s ease;
  pointer-events: none;
}

.ref-scale {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.ref-scale-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 12px;
  color: var(--text-secondary);
}

.ref-scale-head strong {
  color: var(--text-primary);
}

.ref-bar-track {
  position: relative;
  height: 10px;
  border-radius: var(--radius-pill);
  background: var(--bg-surface-alt);
  border: 1px solid var(--border-subtle);
  overflow: hidden;
}

.ref-bar-fill {
  height: 100%;
  background: var(--accent);
  transition: width 0.2s ease;
}

.ref-bar-center {
  position: absolute;
  top: 0;
  bottom: 0;
  left: 50%;
  width: 2px;
  margin-left: -1px;
  background: var(--warning);
}

.ref-bar-ticks {
  display: flex;
  justify-content: space-between;
  font-size: 11px;
  color: var(--text-muted);
}
</style>
