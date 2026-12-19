<script setup lang="ts">
import { ChevronDown, Play, RotateCcw, Settings2, Square, Zap } from '@lucide/vue'
import { computed, onActivated, onDeactivated, onUnmounted, reactive, ref, watch } from 'vue'
import EmptyDeviceState from '../components/EmptyDeviceState.vue'
import { useI18n } from '../composables/useI18n'
import { useInstrument } from '../composables/useInstrument'
import { useToast } from '../composables/useToast'
import {
  DEFAULT_FLASH_CONFIG,
  FLASH_FLAG,
  FLASH_OP,
  flashControl,
  type FlashConfig,
  type FlashReading,
} from '../services/desktop'

const { copy, formatNumber, formatFixed } = useI18n()
const toast = useToast()
const { connected, flashSessionActive } = useInstrument()

const reading = ref<FlashReading | null>(null)
const history = ref<number[]>([])
const busy = ref(false)
const unsupported = ref(false)
const error = ref('')
const configOpen = ref(false)
const cfg = reactive<FlashConfig>({ ...DEFAULT_FLASH_CONFIG })

let requestSeq = 0
let pollTimer: ReturnType<typeof setInterval> | undefined
let isActive = false
let lastRevision: number | null = null

const isRunning = computed(() => Boolean((reading.value?.flags ?? 0) & FLASH_FLAG.RUNNING))
const isValidResult = computed(() => Boolean((reading.value?.flags ?? 0) & FLASH_FLAG.RESULT_VALID))
const isConverged = computed(() => Boolean((reading.value?.flags ?? 0) & FLASH_FLAG.CONVERGED))
const isShortStep = computed(() => Boolean((reading.value?.flags ?? 0) & FLASH_FLAG.SHORT_STEP))

const sessionState = computed(() => {
  const f = reading.value?.flags ?? 0
  if (f & FLASH_FLAG.FAULT) return { label: copy.value.flash.states.fault, tone: 'badge-danger' }
  if (!(f & FLASH_FLAG.RUNNING)) return { label: copy.value.flash.states.stopped, tone: '' }
  if (f & FLASH_FLAG.RECOVERING) return { label: copy.value.flash.states.recovering, tone: 'badge-warning' }
  if (!(f & FLASH_FLAG.BASELINE_READY)) return { label: copy.value.flash.states.preparing, tone: 'badge-accent' }
  if (f & FLASH_FLAG.CONVERGED) return { label: copy.value.flash.states.converged, tone: 'badge-success' }
  return { label: copy.value.flash.states.ready, tone: 'badge-accent' }
})

const outcomeMessage = computed(() => {
  const f = reading.value?.flags ?? 0
  const outcome = f & FLASH_FLAG.OUTCOME_MASK
  if (!outcome) return ''
  const o = copy.value.flash.outcomes
  if (outcome === FLASH_FLAG.OUTCOME_ACCEPTED) {
    return isValidResult.value ? '' : o.colorUnavailable
  }
  if (outcome === FLASH_FLAG.OUTCOME_SATURATED) {
    const ad = f & (FLASH_FLAG.SAT_ANALOG | FLASH_FLAG.SAT_DIGITAL)
    const sw = Boolean(f & FLASH_FLAG.SAT_THRESHOLD)
    if (ad === FLASH_FLAG.SAT_ANALOG) return sw ? o.analogSoftware : o.analog
    if (ad === FLASH_FLAG.SAT_DIGITAL) return sw ? o.digitalSoftware : o.digital
    if (ad === (FLASH_FLAG.SAT_ANALOG | FLASH_FLAG.SAT_DIGITAL)) {
      return sw ? o.analogDigitalSoftware : o.analogDigital
    }
    const chip = Boolean(f & FLASH_FLAG.SAT_CHIP)
    if (chip && sw) return o.chipSoftware
    if (chip) return o.chip
    if (sw) return o.software
    return o.saturated
  }
  if (outcome === FLASH_FLAG.OUTCOME_WEAK) return o.weak
  if (outcome === FLASH_FLAG.OUTCOME_LONG) return o.long
  if (outcome === FLASH_FLAG.OUTCOME_GAP) return o.gap
  if (outcome === FLASH_FLAG.OUTCOME_ENERGY) return o.energy
  if (outcome === FLASH_FLAG.OUTCOME_COLOR) return o.color
  if (outcome === FLASH_FLAG.OUTCOME_STOPPED) return o.stopped
  return ''
})

const cctMarkerPercent = computed(() => {
  const k = reading.value?.cctK
  if (k == null) return null
  const clamped = Math.max(2000, Math.min(10000, k))
  return ((clamped - 2000) / 8000) * 100
})

const exposureBars = computed(() => {
  const items = history.value.slice(-14)
  const peak = Math.max(1, ...items)
  const padded = Array.from({ length: 14 }, (_, idx) => {
    const offset = 14 - items.length
    const val = idx < offset ? 0 : items[idx - offset]
    return {
      val,
      heightPct: val > 0 ? Math.max(8, Math.round((val / peak) * 100)) : 0,
      latest: idx === 13 && items.length > 0,
    }
  })
  return padded
})

const selectionWidths = computed(() => {
  const r = reading.value
  if (!r || !r.detected) return { validPct: 0, invalidPct: 0 }
  const validPct = Math.min(100, (r.valid / r.detected) * 100)
  const invalidPct = Math.min(100 - validPct, (r.invalid / r.detected) * 100)
  return { validPct, invalidPct }
})

const spreadPercent = computed(() =>
  reading.value?.deviationPpm != null ? reading.value.deviationPpm / 10000 : null,
)

function applyReading(next: FlashReading, resetHistory = false) {
  if (resetHistory) {
    history.value = []
    lastRevision = null
  }
  const changed = lastRevision !== next.revision
  const prev = reading.value
  reading.value = next
  flashSessionActive.value = Boolean(next.flags & FLASH_FLAG.RUNNING)
  if (
    (next.flags & FLASH_FLAG.RESULT_VALID) &&
    (changed || !prev || next.milliluxSeconds !== prev.milliluxSeconds || !history.value.length)
  ) {
    history.value = [...history.value, next.milliluxSeconds].slice(-14)
  }
  lastRevision = next.revision
}

async function sendOp(op: number, config?: FlashConfig, silent = false) {
  if (!connected.value) return
  if (!silent && busy.value) return
  const ticket = ++requestSeq
  if (!silent) busy.value = true
  error.value = ''
  try {
    const next = await flashControl(op, config)
    if (ticket !== requestSeq) return
    unsupported.value = false
    applyReading(next, op === FLASH_OP.RESET || op === FLASH_OP.CONFIGURE)
    if (op === FLASH_OP.CONFIGURE) {
      toast.success(copy.value.flash.configApplied)
    }
  } catch (cause) {
    if (ticket !== requestSeq) return
    const msg = String(cause)
    if (msg.includes('unavailable') || msg.includes('Unsupported') || msg.includes('rejected (5)')) {
      unsupported.value = true
      stopPolling()
    } else if (!silent && !msg.includes('rejected (7)')) {
      error.value = msg
      toast.error(msg)
    }
  } finally {
    if (ticket === requestSeq && !silent) busy.value = false
  }
}

function startPolling() {
  stopPolling()
  if (!connected.value || !isActive || unsupported.value) return
  pollTimer = setInterval(() => {
    if (connected.value && isActive && !busy.value && !unsupported.value) {
      void sendOp(FLASH_OP.READ, undefined, true)
    }
  }, 260)
}

function stopPolling() {
  if (pollTimer !== undefined) {
    clearInterval(pollTimer)
    pollTimer = undefined
  }
}

async function stopIfRunning() {
  if (connected.value && isRunning.value) {
    try {
      await flashControl(FLASH_OP.STOP)
    } catch {
      // Ignore disconnect races during view exit
    }
  }
  flashSessionActive.value = false
}

function restoreDefaultConfig() {
  Object.assign(cfg, DEFAULT_FLASH_CONFIG)
}

function applyConfig() {
  void sendOp(FLASH_OP.CONFIGURE, { ...cfg })
}

watch(connected, (isConn) => {
  requestSeq += 1
  if (!isConn) {
    stopPolling()
    reading.value = null
    history.value = []
    lastRevision = null
    unsupported.value = false
    error.value = ''
    busy.value = false
    flashSessionActive.value = false
  } else if (isActive) {
    void sendOp(FLASH_OP.READ, undefined, true)
    startPolling()
  }
})

onActivated(() => {
  isActive = true
  if (connected.value) {
    void sendOp(FLASH_OP.READ, undefined, true)
    startPolling()
  }
})

onDeactivated(() => {
  isActive = false
  stopPolling()
  void stopIfRunning()
})

onUnmounted(() => {
  stopPolling()
  void stopIfRunning()
})
</script>

<template>
  <div class="view-stack">
    <div class="view-header">
      <div class="view-heading">
        <h1>{{ copy.views.flash }}</h1>
        <p>{{ copy.viewDescriptions.flash }}</p>
      </div>
      <div v-if="connected" class="panel-actions">
        <span class="badge badge-warning">{{ copy.flash.estBadge }}</span>
        <span class="badge" :class="sessionState.tone">{{ sessionState.label }}</span>
        <button
          v-if="!isRunning"
          type="button"
          class="btn btn-primary"
          :disabled="busy || unsupported"
          @click="sendOp(FLASH_OP.START)"
        >
          <Play :size="14" aria-hidden="true" />
          {{ reading?.detected ? copy.flash.resume : copy.flash.start }}
        </button>
        <button
          v-else
          type="button"
          class="btn btn-danger"
          :disabled="busy"
          @click="sendOp(FLASH_OP.STOP)"
        >
          <Square :size="13" aria-hidden="true" />
          {{ copy.flash.stop }}
        </button>
        <button
          type="button"
          class="btn"
          :disabled="busy || unsupported"
          @click="sendOp(FLASH_OP.RESET)"
        >
          <RotateCcw :size="14" aria-hidden="true" />
          {{ copy.flash.reset }}
        </button>
      </div>
    </div>

    <EmptyDeviceState v-if="!connected" />

    <template v-else>
      <div v-if="unsupported" class="banner banner-warning" role="alert">
        {{ copy.flash.unsupported }}
      </div>

      <div v-if="error" class="banner banner-danger" role="alert">{{ error }}</div>

      <div class="banner banner-info">{{ copy.flash.disclaimer }}</div>

      <div v-if="outcomeMessage" class="banner banner-warning" role="status">
        {{ outcomeMessage }}
      </div>

      <!-- Primary CCT & Integrated Exposure H Cards -->
      <div class="split-equal">
        <section class="panel">
          <header class="panel-header">
            <h2 class="panel-title">{{ copy.flash.cctTitle }}</h2>
            <span class="badge mono">K</span>
          </header>
          <div class="panel-body flash-hero">
            <div class="flash-big mono">
              {{ formatNumber(reading?.cctK, 0) }}<span v-if="reading?.cctK != null" class="kpi-unit">K</span>
            </div>
            <div class="cct-bar-wrap">
              <div class="cct-bar">
                <div
                  v-if="cctMarkerPercent != null"
                  class="cct-marker"
                  :style="{ left: `${cctMarkerPercent}%` }"
                ></div>
              </div>
              <div class="cct-ticks mono">
                <span>2000 K</span>
                <span>4000 K</span>
                <span>6000 K</span>
                <span>8000 K</span>
                <span>10000 K</span>
              </div>
            </div>
            <div class="chroma-row mono">
              <span>Duv {{ reading?.duv != null ? formatFixed(reading.duv, 4) : '—' }}</span>
              <span>x {{ reading?.x != null ? formatFixed(reading.x, 4) : '—' }}</span>
              <span>y {{ reading?.y != null ? formatFixed(reading.y, 4) : '—' }}</span>
            </div>
          </div>
        </section>

        <section class="panel">
          <header class="panel-header">
            <div class="panel-title-group">
              <h2 class="panel-title">{{ copy.flash.exposureTitle }}</h2>
              <p class="panel-subtitle">{{ copy.flash.exposureSub }}</p>
            </div>
            <span class="badge mono">lx·s</span>
          </header>
          <div class="panel-body flash-hero">
            <div class="flash-big mono">
              {{
                formatNumber(
                  reading?.exposureLuxSec,
                  reading?.exposureLuxSec != null && reading.exposureLuxSec >= 10000 ? 0
                    : reading?.exposureLuxSec != null && reading.exposureLuxSec >= 1000 ? 1 : 2,
                )
              }}<span v-if="reading?.exposureLuxSec != null" class="kpi-unit">lx·s</span>
            </div>
            <div class="exp-history">
              <div class="exp-bars" role="img" :aria-label="copy.flash.exposureHistory">
                <div
                  v-for="(bar, idx) in exposureBars"
                  :key="idx"
                  class="exp-bar-slot"
                  :title="bar.val > 0 ? `${(bar.val / 1000).toFixed(2)} lx·s` : ''"
                >
                  <div
                    class="exp-bar-fill"
                    :data-latest="bar.latest"
                    :style="{ height: `${bar.heightPct}%` }"
                  ></div>
                </div>
              </div>
              <span class="exp-caption">{{ copy.flash.exposureHistory }}</span>
            </div>
          </div>
        </section>
      </div>

      <!-- Selection Progress & Counts -->
      <section class="panel">
        <header class="panel-header">
          <div class="panel-title-group">
            <h2 class="panel-title">{{ copy.flash.selectionTitle }}</h2>
            <p class="panel-subtitle">{{ copy.flash.spreadTarget }}</p>
          </div>
          <div class="panel-actions">
            <span v-if="isShortStep" class="badge badge-warning">{{ copy.flash.shortStep }}</span>
            <span
              class="badge mono"
              :class="isConverged ? 'badge-success' : ''"
            >
              {{ copy.flash.spread }}: {{ spreadPercent != null ? `${formatNumber(spreadPercent, 2)}%` : '—' }}
            </span>
          </div>
        </header>
        <div class="panel-body view-stack">
          <div class="sel-bar" role="img" :aria-label="copy.flash.selectionTitle">
            <div class="sel-valid" :style="{ width: `${selectionWidths.validPct}%` }"></div>
            <div class="sel-invalid" :style="{ width: `${selectionWidths.invalidPct}%` }"></div>
          </div>

          <div class="kpi-grid">
            <article class="kpi-card">
              <div class="kpi-label"><span class="kpi-label-left">{{ copy.flash.detected }}</span></div>
              <div class="kpi-value">{{ formatNumber(reading?.detected, 0) }}</div>
              <div class="kpi-meta"><span class="mono">rev {{ reading?.revision ?? '—' }}</span></div>
            </article>

            <article class="kpi-card">
              <div class="kpi-label"><span class="kpi-label-left">{{ copy.flash.valid }}</span></div>
              <div class="kpi-value text-success">{{ formatNumber(reading?.valid, 0) }}</div>
              <div class="kpi-meta"><span>selected: {{ reading?.selected ?? '—' }}</span></div>
            </article>

            <article class="kpi-card">
              <div class="kpi-label"><span class="kpi-label-left">{{ copy.flash.invalid }}</span></div>
              <div class="kpi-value text-warning">{{ formatNumber(reading?.invalid, 0) }}</div>
              <div class="kpi-meta"><span class="mono">err {{ reading?.error ?? 0 }}</span></div>
            </article>

            <article class="kpi-card">
              <div class="kpi-label"><span class="kpi-label-left">{{ copy.flash.gain }}</span></div>
              <div class="kpi-value">
                {{ reading ? formatNumber(reading.gainMilli / 1000, 1) : '—' }}<span v-if="reading" class="kpi-unit">×</span>
              </div>
              <div class="kpi-meta"><span class="mono">{{ formatNumber(reading?.timestampMs, 0, ' ms') }}</span></div>
            </article>
          </div>
        </div>
      </section>

      <!-- Advanced RuntimeFlashConfig Disclosure -->
      <section class="panel">
        <details
          class="data-disclosure flash-config"
          :open="configOpen"
          @toggle="configOpen = ($event.currentTarget as HTMLDetailsElement).open"
        >
          <summary>
            <span class="config-summary">
              <Settings2 :size="14" aria-hidden="true" />
              {{ copy.flash.configTitle }}
            </span>
            <ChevronDown :size="15" :class="{ rotated: configOpen }" aria-hidden="true" />
          </summary>
          <form class="panel-body view-stack" @submit.prevent="applyConfig">
            <div class="config-grid">
              <label class="field">
                <span class="field-label">{{ copy.flash.configFields.minSamples }}</span>
                <input v-model.number="cfg.minSamples" type="number" min="1" max="16" class="input mono" :disabled="busy" />
              </label>
              <label class="field">
                <span class="field-label">{{ copy.flash.configFields.convergencePpm }}</span>
                <input v-model.number="cfg.convergencePpm" type="number" min="1000" max="500000" step="1000" class="input mono" :disabled="busy" />
              </label>
              <label class="field">
                <span class="field-label">{{ copy.flash.configFields.triggerCounts }}</span>
                <input v-model.number="cfg.triggerCounts" type="number" min="1" max="3500" class="input mono" :disabled="busy" />
              </label>
              <label class="field">
                <span class="field-label">{{ copy.flash.configFields.minEnergyCounts }}</span>
                <input v-model.number="cfg.minEnergyCounts" type="number" min="1" max="65535" class="input mono" :disabled="busy" />
              </label>
              <label class="field">
                <span class="field-label">{{ copy.flash.configFields.saturationCounts }}</span>
                <input v-model.number="cfg.saturationCounts" type="number" min="500" max="3600" class="input mono" :disabled="busy" />
              </label>
              <label class="field">
                <span class="field-label">{{ copy.flash.configFields.initialGain }}</span>
                <input v-model.number="cfg.initialGain" type="number" min="0" max="12" class="input mono" :disabled="busy" />
              </label>
              <label class="field">
                <span class="field-label">{{ copy.flash.configFields.minGain }}</span>
                <input v-model.number="cfg.minGain" type="number" min="0" max="12" class="input mono" :disabled="busy" />
              </label>
              <label class="field">
                <span class="field-label">{{ copy.flash.configFields.maxGain }}</span>
                <input v-model.number="cfg.maxGain" type="number" min="0" max="12" class="input mono" :disabled="busy" />
              </label>
              <label class="field">
                <span class="field-label">{{ copy.flash.configFields.windowSamples }}</span>
                <input v-model.number="cfg.windowSamples" type="number" min="3" max="16" class="input mono" :disabled="busy" />
              </label>
              <label class="field">
                <span class="field-label">{{ copy.flash.configFields.maxEventFrames }}</span>
                <input v-model.number="cfg.maxEventFrames" type="number" min="2" max="128" class="input mono" :disabled="busy" />
              </label>
            </div>
            <div class="panel-actions">
              <button type="submit" class="btn btn-primary btn-sm" :disabled="busy || unsupported">
                <Zap :size="13" aria-hidden="true" />
                {{ copy.flash.configApply }}
              </button>
              <button type="button" class="btn btn-sm" :disabled="busy" @click="restoreDefaultConfig">
                {{ copy.flash.configReset }}
              </button>
            </div>
          </form>
        </details>
      </section>
    </template>
  </div>
</template>

<style scoped>
.flash-hero {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.flash-big {
  font-size: 36px;
  font-weight: 740;
  line-height: 1.08;
  color: var(--text-primary);
}

.cct-bar-wrap {
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.cct-bar {
  position: relative;
  height: 12px;
  border-radius: var(--radius-pill);
  background: linear-gradient(90deg, #f97316 0%, #fbbf24 28%, #fef08a 50%, #bae6fd 75%, #3b82f6 100%);
}

.cct-marker {
  position: absolute;
  top: -4px;
  bottom: -4px;
  width: 4px;
  margin-left: -2px;
  border-radius: 2px;
  background: var(--text-primary);
  box-shadow: 0 0 0 2px var(--bg-surface);
  transition: left 0.2s ease;
}

.cct-ticks {
  display: flex;
  justify-content: space-between;
  font-size: 11px;
  color: var(--text-muted);
}

.chroma-row {
  display: flex;
  flex-wrap: wrap;
  gap: 16px;
  font-size: 13px;
  color: var(--text-secondary);
}

.exp-history {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.exp-bars {
  height: 46px;
  display: grid;
  grid-template-columns: repeat(14, minmax(0, 1fr));
  gap: 4px;
  align-items: end;
  padding: 4px 6px;
  border-radius: var(--radius-sm);
  background: var(--bg-surface-alt);
  border: 1px solid var(--border-subtle);
}

.exp-bar-slot {
  height: 100%;
  display: flex;
  align-items: flex-end;
}

.exp-bar-fill {
  width: 100%;
  border-radius: 2px 2px 0 0;
  background: var(--accent-border);
  transition: height 0.2s ease;
}

.exp-bar-fill[data-latest="true"] {
  background: var(--accent);
}

.exp-caption {
  font-size: 11.5px;
  color: var(--text-muted);
}

.sel-bar {
  height: 10px;
  border-radius: var(--radius-pill);
  background: var(--bg-surface-alt);
  border: 1px solid var(--border-subtle);
  overflow: hidden;
  display: flex;
}

.sel-valid {
  height: 100%;
  background: var(--success);
  transition: width 0.2s ease;
}

.sel-invalid {
  height: 100%;
  background: var(--warning);
  transition: width 0.2s ease;
}

.text-success {
  color: var(--success);
}

.text-warning {
  color: var(--warning);
}

.flash-config {
  border-top: 0;
}

.config-summary {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.config-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(190px, 1fr));
  gap: 12px;
}

.rotated {
  transform: rotate(180deg);
}
</style>
