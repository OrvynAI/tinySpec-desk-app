import { computed, ref } from 'vue'
import { downloadTextFile, type PlantCacheData } from '../services/desktop'

const storagePrefix = 'tinyspec.plant-recording.v1.'
const sampleLimit = 10000

export interface PlantSample {
  at: number
  timestampMs: number
  ppfd: number
  modelId?: number | null
  calibrationId?: number | null
  gapBefore?: boolean
  dose: number
}

export interface PlantSession {
  id: string
  startedAt: number
  intervalMs: number
  deviceId: string
  samples: PlantSample[]
}

export function usePlantRecording() {
  const sessions = ref<PlantSession[]>([])
  const selectedId = ref('')
  const intervalMs = ref(60000)
  const activeId = ref('')
  const storageError = ref(false)
  const limitReached = ref(false)
  const selected = computed(() => sessions.value.find(session => session.id === selectedId.value))
  const recording = computed(() => Boolean(activeId.value))
  let continuous = false
  let lastFrame: number | undefined
  let lastSampleAt = 0

  try {
    for (const key of Object.keys(localStorage)) {
      if (!key.startsWith(storagePrefix)) continue
      try {
        const session = JSON.parse(localStorage.getItem(key) ?? 'null') as PlantSession | null
        if (session?.id && typeof session.startedAt === 'number' && Array.isArray(session.samples)) {
          sessions.value.push(session)
        }
      } catch {
        storageError.value = true
      }
    }
    sessions.value.sort((a, b) => b.startedAt - a.startedAt)
    selectedId.value = sessions.value[0]?.id ?? ''
  } catch {
    storageError.value = true
  }

  function stop() {
    const stoppingId = activeId.value
    activeId.value = ''
    continuous = false
    if (!stoppingId) return
    const target = sessions.value.find(session => session.id === stoppingId)
    if (target && target.samples.length === 0) {
      sessions.value = sessions.value.filter(session => session.id !== stoppingId)
      if (selectedId.value === stoppingId) {
        selectedId.value = sessions.value[0]?.id ?? ''
      }
    }
  }

  function start(deviceId: string, currentTimestamp?: number) {
    const startedAt = Date.now()
    const id = `${startedAt}-${globalThis.crypto.randomUUID()}`
    sessions.value.unshift({ id, startedAt, intervalMs: intervalMs.value, deviceId, samples: [] })
    activeId.value = selectedId.value = id
    storageError.value = limitReached.value = continuous = false
    lastSampleAt = 0
    lastFrame = currentTimestamp
  }

  function gap() {
    continuous = false
  }

  function accept(frame: PlantCacheData, deviceId: string) {
    const session = sessions.value.find(item => item.id === activeId.value)
    if (!session) return
    if (session.deviceId !== deviceId) {
      stop()
      return
    }
    if (frame.ppfd == null || !Number.isFinite(frame.ppfd) || frame.ppfd < 0) {
      gap()
      return
    }
    if (frame.timestampMs === lastFrame) return
    lastFrame = frame.timestampMs
    const previous = session.samples.at(-1)
    const at = Date.now()
    const monotonicNow = performance.now()
    const elapsed = previous ? monotonicNow - lastSampleAt : 0
    const deviceDelta = previous ? (frame.timestampMs - previous.timestampMs) >>> 0 : 0
    if (previous && continuous && elapsed < session.intervalMs) return
    const adjacent = previous && continuous && elapsed > 0 &&
      elapsed <= session.intervalMs * 2 && previous.modelId === frame.modelId &&
      previous.calibrationId === frame.calibrationId && deviceDelta > 0 && deviceDelta <= session.intervalMs * 2

    const increment = previous && adjacent ? (previous.ppfd + frame.ppfd) * deviceDelta / 2e9 : 0
    session.samples.push({
      at,
      timestampMs: frame.timestampMs,
      ppfd: frame.ppfd,
      modelId: frame.modelId,
      calibrationId: frame.calibrationId,
      gapBefore: !adjacent,
      dose: (previous?.dose ?? 0) + increment,
    })
    try {
      localStorage.setItem(storagePrefix + session.id, JSON.stringify(session))
      lastSampleAt = monotonicNow
      continuous = true
    } catch {
      session.samples.pop()
      storageError.value = true
      stop()
    }
    if (session.samples.length >= sampleLimit) {
      limitReached.value = true
      stop()
    }
  }

  function exportSelected(): boolean {
    if (!selected.value?.samples.length) return false
    const rows = selected.value.samples.map(sample =>
      [new Date(sample.at).toISOString(), sample.timestampMs, sample.ppfd, sample.dose, sample.modelId, sample.calibrationId].join(','),
    )
    downloadTextFile(
      `tinyspec-ppfd-${selected.value.id}.csv`,
      ['captured_at,device_timestamp_ms,ppfd_umol_m2_s,accumulated_dli_mol_m2,model_id,calibration_id', ...rows].join('\n'),
      'text/csv;charset=utf-8',
    )
    return true
  }

  function deleteSelected(): boolean {
    if (!selected.value || selectedId.value === activeId.value) return false
    try {
      localStorage.removeItem(storagePrefix + selectedId.value)
      sessions.value = sessions.value.filter(session => session.id !== selectedId.value)
      selectedId.value = sessions.value[0]?.id ?? ''
      storageError.value = false
      return true
    } catch {
      storageError.value = true
      return false
    }
  }

  const canDelete = computed(() => Boolean(selected.value && selectedId.value !== activeId.value))
  return {
    deleteSelected,
    canDelete,
    sessions,
    selectedId,
    selected,
    intervalMs,
    recording,
    storageError,
    limitReached,
    start,
    stop,
    gap,
    accept,
    exportSelected,
  }
}
