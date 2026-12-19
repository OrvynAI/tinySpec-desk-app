<script setup lang="ts">
import { Palette, RefreshCw } from '@lucide/vue'
import { computed, onActivated, onDeactivated, onUnmounted, ref, watch } from 'vue'
import EmptyDeviceState from '../components/EmptyDeviceState.vue'
import MeasurementChart from '../components/MeasurementChart.vue'
import { useAppearance } from '../composables/useAppearance'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { xyToCssColor } from '../services/chromaticityLocus'
import { decodeQualityCache, queryDeviceRaw, type QualityCacheData } from '../services/desktop'

const { theme } = useAppearance()
const { copy, formatNumber, formatFixed } = useI18n()
const { connected, colorData, ensureBackgroundSampling } = useInstrument()

const cache = ref<QualityCacheData | null>(null)
const loading = ref(false)
const error = ref('')
let requestSeq = 0
let inFlight = false
let pollTimer: ReturnType<typeof setInterval> | undefined
let isActive = false

const criPoints = computed<[number, number][]>(() => {
  if (!cache.value) return []
  return cache.value.ri
    .map((val, idx): [number, number] | null => (val == null ? null : [idx + 1, val]))
    .filter((entry): entry is [number, number] => entry !== null)
})

const swatchColor = computed(() => {
  const xy = colorData.value?.xy
  return xy ? xyToCssColor(xy[0], xy[1]) : null
})

async function fetchQuality(silent = false) {
  if (!isActive || !connected.value || inFlight) return
  const ticket = ++requestSeq
  inFlight = true
  if (!silent) loading.value = true
  error.value = ''
  try {
    await ensureBackgroundSampling('quality')
    if (ticket !== requestSeq || !connected.value || !isActive) return
    const decoded = decodeQualityCache(await queryDeviceRaw('quality', null))
    if (ticket === requestSeq) cache.value = decoded
  } catch (cause) {
    if (ticket === requestSeq && !silent) error.value = String(cause)
  } finally {
    inFlight = false
    if (ticket === requestSeq && !silent) loading.value = false
  }
}

function startPolling() {
  stopPolling()
  if (!connected.value || !isActive) return
  void fetchQuality(false)
  pollTimer = setInterval(() => {
    if (connected.value && isActive) void fetchQuality(true)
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
    cache.value = null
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
        <h1>{{ copy.views.quality }}</h1>
        <p>{{ copy.viewDescriptions.quality }}</p>
      </div>
      <button
        v-if="connected"
        type="button"
        class="btn btn-primary"
        :disabled="loading"
        @click="fetchQuality(false)"
      >
        <RefreshCw :size="14" :class="{ spin: loading }" aria-hidden="true" />
        {{ loading ? copy.quality.reading : copy.quality.readCache }}
      </button>
    </div>

    <EmptyDeviceState v-if="!connected" />

    <template v-else>
      <div v-if="error" class="banner banner-warning" role="alert">
        <span>{{ error }}</span>
      </div>

      <!-- Summary KPI Strip -->
      <section class="kpi-grid">
        <article class="kpi-card">
          <div class="kpi-label">
            <span class="kpi-label-left"><Palette :size="14" />Ra (R1–R8)</span>
            <span v-if="!cache && colorData?.ra != null" class="badge">
              {{ colorData.raDirect ? copy.metrics.raDirect : copy.metrics.raSpd }}
            </span>
          </div>
          <div class="kpi-value">{{ formatNumber(cache ? cache.ra : colorData?.ra, 1) }}</div>
          <div class="kpi-meta">
            <span>{{ copy.quality.meanRi }}: {{ formatNumber(cache?.meanRi, 1) }}</span>
          </div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">R9 (Strong Red)</span></div>
          <div class="kpi-value">{{ formatNumber(cache?.ri[8], 1) }}</div>
          <div class="kpi-meta">
            <span>R13: {{ formatNumber(cache?.ri[12], 1) }} · R14: {{ formatNumber(cache?.ri[13], 1) }}</span>
          </div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.quality.duv }}</span></div>
          <div class="kpi-value">{{ cache?.duv != null ? formatFixed(cache.duv, 4) : '—' }}</div>
          <div class="kpi-meta">
            <span>CCT {{ formatNumber(colorData?.cctK, 0, ' K') }}</span>
          </div>
        </article>

        <article class="kpi-card">
          <div class="kpi-label"><span class="kpi-label-left">{{ copy.quality.eml }}</span></div>
          <div class="kpi-value">
            {{ formatNumber(cache?.eml, 1) }}<span v-if="cache?.eml != null" class="kpi-unit">lx</span>
          </div>
          <div class="kpi-meta">
            <span>CS {{ formatNumber(cache?.cs, 3) }} · PPFD {{ formatNumber(cache?.ppfd, 1) }}</span>
          </div>
        </article>
      </section>

      <!-- CRI R1-R14 Bar Chart -->
      <section class="panel">
        <header class="panel-header">
          <div class="panel-title-group">
            <h2 class="panel-title">{{ copy.quality.criChartTitle }}</h2>
            <p class="panel-subtitle">{{ copy.quality.criChartSub }}</p>
          </div>
          <span v-if="cache" class="badge mono">
            {{ copy.quality.deviceTime }} {{ formatNumber(cache.timestampMs, 0, ' ms') }}
          </span>
        </header>

        <div class="plot-well">
          <MeasurementChart
            kind="cri"
            :points="criPoints"
            :theme="theme"
            x-label="CIE Test Color Sample"
            y-label="Ri"
          />
          <div v-if="!criPoints.length" class="plot-overlay">
            <div class="plot-overlay-card">
              <strong>{{ copy.quality.cacheEmpty }}</strong>
              <p>{{ copy.quality.cacheHint }}</p>
            </div>
          </div>
        </div>
      </section>

      <!-- Detail Cards -->
      <div class="split-equal">
        <section class="panel">
          <header class="panel-header">
            <h2 class="panel-title">{{ copy.quality.liveCard }}</h2>
            <span v-if="swatchColor" class="swatch-chip">
              <span class="swatch-dot" :style="{ background: swatchColor }"></span>
              {{ copy.quality.swatchPreview }}
            </span>
          </header>
          <div class="panel-body">
            <dl class="kv-list">
              <div class="kv-row">
                <dt>{{ copy.metrics.cct }}</dt>
                <dd>{{ formatNumber(colorData?.cctK, 0, ' K') }}</dd>
              </div>
              <div class="kv-row">
                <dt>{{ copy.metrics.illuminance }}</dt>
                <dd>{{ formatNumber(colorData?.tcsLux, 2, ' lx') }}</dd>
              </div>
              <div class="kv-row">
                <dt>{{ copy.quality.sourceLabel }}</dt>
                <dd>
                  {{
                    colorData
                      ? (colorData.raDirect ? copy.metrics.raDirect : copy.metrics.raSpd)
                        + (colorData.raDiagnostic ? ` · ${copy.metrics.raApprox}` : '')
                      : '—'
                  }}
                </dd>
              </div>
              <div class="kv-row">
                <dt>{{ copy.metrics.xy }}</dt>
                <dd>
                  {{
                    colorData?.xy
                      ? `${formatFixed(colorData.xy[0], 4)} / ${formatFixed(colorData.xy[1], 4)}`
                      : '—'
                  }}
                </dd>
              </div>
            </dl>
          </div>
        </section>

        <section class="panel">
          <header class="panel-header">
            <h2 class="panel-title">{{ copy.quality.cacheCard }}</h2>
          </header>
          <div class="panel-body">
            <dl class="kv-list">
              <div class="kv-row">
                <dt>{{ copy.quality.duv }}</dt>
                <dd>{{ cache?.duv != null ? formatFixed(cache.duv, 5) : '—' }}</dd>
              </div>
              <div class="kv-row">
                <dt>{{ copy.quality.eml }}</dt>
                <dd>{{ formatNumber(cache?.eml, 2, ' lx') }}</dd>
              </div>
              <div class="kv-row">
                <dt>{{ copy.quality.cs }}</dt>
                <dd>{{ formatNumber(cache?.cs, 4) }}</dd>
              </div>
              <div class="kv-row">
                <dt>{{ copy.quality.ppfd }}</dt>
                <dd>{{ formatNumber(cache?.ppfd, 2, ' µmol/m²/s') }}</dd>
              </div>
              <div class="kv-row">
                <dt>{{ copy.quality.calibrationId }}</dt>
                <dd>{{ cache ? cache.calibrationId : (colorData?.calibrationId ?? '—') }}</dd>
              </div>
            </dl>
          </div>
        </section>
      </div>
    </template>
  </div>
</template>

<style scoped>
.swatch-chip {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--text-secondary);
}

.swatch-dot {
  width: 14px;
  height: 14px;
  border-radius: 50%;
  border: 1px solid var(--border-strong);
}
</style>
