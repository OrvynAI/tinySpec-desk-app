<script setup lang="ts">
import { RefreshCw } from '@lucide/vue'
import { computed, onActivated, onDeactivated, onUnmounted, ref, watch } from 'vue'
import EmptyDeviceState from '../components/EmptyDeviceState.vue'
import MeasurementChart from '../components/MeasurementChart.vue'
import { useAppearance } from '../composables/useAppearance'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { decodePlantCache, queryDeviceRaw, SAMPLING_MASK, type PlantCacheData } from '../services/desktop'

const { theme } = useAppearance()
const { copy, formatNumber } = useI18n()
const { connected, syncingPage, ensureBackgroundSampling } = useInstrument()

const plant = ref<PlantCacheData | null>(null)
const loading = ref(false)
const error = ref('')
let requestSeq = 0
let pollTimer: ReturnType<typeof setInterval> | undefined
let isActive = false

const hasBands = computed(() =>
  plant.value != null
  && plant.value.bluePct != null
  && plant.value.greenPct != null
  && plant.value.redPct != null,
)

async function fetchPlant(silent = false) {
  if (!connected.value || loading.value) return
  const ticket = ++requestSeq
  if (!silent) loading.value = true
  error.value = ''
  try {
    const justEnabled = await ensureBackgroundSampling(SAMPLING_MASK.PLANT)
    if (justEnabled) {
      await new Promise(resolve => setTimeout(resolve, 600))
    }
    if (ticket !== requestSeq || !connected.value) return
    let decoded = decodePlantCache(await queryDeviceRaw('plant', null))
    if (ticket !== requestSeq) return
    if (!decoded.points.length && !silent) {
      await new Promise(resolve => setTimeout(resolve, 650))
      if (ticket !== requestSeq || !connected.value) return
      decoded = decodePlantCache(await queryDeviceRaw('plant', null))
    }
    if (ticket === requestSeq) plant.value = decoded
  } catch (cause) {
    if (ticket === requestSeq && !silent) error.value = String(cause)
  } finally {
    if (ticket === requestSeq && !silent) loading.value = false
  }
}

function startPolling() {
  stopPolling()
  if (!connected.value || !isActive) return
  void fetchPlant(false)
  pollTimer = setInterval(() => {
    if (connected.value && isActive) void fetchPlant(true)
  }, 1200)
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
    plant.value = null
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
  stopPolling()
})

onUnmounted(stopPolling)
</script>

<template>
  <div class="view-stack">
    <div class="view-header">
      <div class="view-heading">
        <h1>{{ copy.views.plant }}</h1>
        <p>{{ copy.viewDescriptions.plant }}</p>
      </div>
      <div v-if="connected" class="panel-actions">
        <span v-if="syncingPage" class="badge badge-accent">{{ copy.connection.syncingPage }}</span>
        <button
          type="button"
          class="btn btn-primary"
          :disabled="loading"
          @click="fetchPlant(false)"
        >
          <RefreshCw :size="14" :class="{ spin: loading }" aria-hidden="true" />
          {{ loading ? copy.plant.reading : copy.plant.readPlant }}
        </button>
      </div>
    </div>

    <EmptyDeviceState v-if="!connected" />

    <template v-else>
      <div v-if="error" class="banner banner-warning" role="alert">{{ error }}</div>

      <section class="kpi-grid">
        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.plant.ppfd }}</span></div>
          <div class="kpi-value">
            {{ formatNumber(plant?.ppfd, 1) }}<span v-if="plant?.ppfd != null" class="kpi-unit">µmol/m²/s</span>
          </div>
          <div class="kpi-meta"><span>ePPFD: {{ formatNumber(plant?.eppfd, 1) }}</span></div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.plant.dli }}</span></div>
          <div class="kpi-value">
            {{ formatNumber(plant?.dli, 2) }}<span v-if="plant?.dli != null" class="kpi-unit">mol/m²/d</span>
          </div>
          <div class="kpi-meta"><span>12 h photoperiod</span></div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.plant.fr }}</span></div>
          <div class="kpi-value">
            {{ formatNumber(plant?.fr, 1) }}<span v-if="plant?.fr != null" class="kpi-unit">µmol/m²/s</span>
          </div>
          <div class="kpi-meta"><span>700–780 nm</span></div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.plant.rbRatio }}</span></div>
          <div class="kpi-value">{{ formatNumber(plant?.rbRatio, 2) }}</div>
          <div class="kpi-meta">
            <span>{{ copy.plant.modelId }} {{ plant?.modelId ?? '—' }}</span>
          </div>
        </article>
      </section>

      <!-- B/G/R Photon Ratio Bar -->
      <section class="panel">
        <header class="panel-header">
          <h2 class="panel-title">{{ copy.plant.ratioTitle }}</h2>
          <span v-if="plant" class="badge mono">{{ formatNumber(plant.timestampMs, 0, ' ms') }}</span>
        </header>
        <div class="panel-body bgr-body">
          <div class="bgr-bar" role="img" :aria-label="copy.plant.ratioTitle">
            <div
              class="bgr-seg bgr-blue"
              :style="{ width: `${hasBands ? plant!.bluePct! : 33.3}%` }"
            ></div>
            <div
              class="bgr-seg bgr-green"
              :style="{ width: `${hasBands ? plant!.greenPct! : 33.3}%` }"
            ></div>
            <div
              class="bgr-seg bgr-red"
              :style="{ width: `${hasBands ? plant!.redPct! : 33.4}%` }"
            ></div>
          </div>
          <div class="bgr-legend">
            <div class="bgr-item">
              <span class="bgr-dot bgr-blue"></span>
              <span>{{ copy.plant.blue }}</span>
              <strong class="mono">{{ formatNumber(plant?.bluePct, 1, '%') }}</strong>
            </div>
            <div class="bgr-item">
              <span class="bgr-dot bgr-green"></span>
              <span>{{ copy.plant.green }}</span>
              <strong class="mono">{{ formatNumber(plant?.greenPct, 1, '%') }}</strong>
            </div>
            <div class="bgr-item">
              <span class="bgr-dot bgr-red"></span>
              <span>{{ copy.plant.red }}</span>
              <strong class="mono">{{ formatNumber(plant?.redPct, 1, '%') }}</strong>
            </div>
          </div>
        </div>
      </section>

      <!-- Plant Light Spectrum -->
      <section class="panel">
        <header class="panel-header">
          <h2 class="panel-title">{{ copy.plant.spectrumTitle }}</h2>
        </header>
        <div class="plot-well">
          <MeasurementChart
            kind="firmwareSpectrum"
            :points="plant?.points ?? []"
            :theme="theme"
            :x-label="copy.spectrum.wavelength"
            :y-label="copy.spectrum.relativeIntensity"
          />
          <div v-if="!plant?.points.length" class="plot-overlay">
            <div class="plot-overlay-card">
              <strong>{{ plant ? copy.plant.noSpectrum : copy.plant.empty }}</strong>
              <p>{{ copy.plant.hint }}</p>
            </div>
          </div>
        </div>
      </section>
    </template>
  </div>
</template>

<style scoped>
.bgr-body {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.bgr-bar {
  height: 14px;
  border-radius: var(--radius-pill);
  overflow: hidden;
  display: flex;
  background: var(--bg-surface-alt);
}

.bgr-seg {
  height: 100%;
  transition: width 0.25s ease;
}

.bgr-blue {
  background: #2563eb;
}

.bgr-green {
  background: #16a34a;
}

.bgr-red {
  background: #dc2626;
}

.bgr-legend {
  display: flex;
  flex-wrap: wrap;
  gap: 18px;
}

.bgr-item {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  font-size: 12.5px;
  color: var(--text-secondary);
}

.bgr-dot {
  width: 9px;
  height: 9px;
  border-radius: 50%;
}

.bgr-item strong {
  color: var(--text-primary);
}
</style>
