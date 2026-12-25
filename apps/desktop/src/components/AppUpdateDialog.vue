<script setup lang="ts">
import { DownloadCloud, Sparkles, X } from '@lucide/vue'
import { computed } from 'vue'
import { resolveLocalizedText, useI18n } from '../composables/useI18n'
import { useUpdates } from '../composables/useUpdates'
import type { LocalizedText } from '../services/desktop'

const { copy, locale, formatFixed } = useI18n()

function localized(value: LocalizedText | null | undefined): string {
  return resolveLocalizedText(value, locale.value)
}
const {
  appUpdate,
  appUpdateDialogOpen,
  installingAppUpdate,
  appUpdateProgress,
  appUpdateError,
  acceptAndInstallAppUpdate,
  dismissAppUpdate,
} = useUpdates()

const release = computed(() => appUpdate.value?.release ?? null)
const sourceLabel = computed(() => {
  const source = appUpdate.value?.source
  if (source === 'COS') return copy.value.updates.cosName
  return source ?? '—'
})

const fileSizeText = computed(() => {
  const bytes = release.value?.size
  if (!bytes || bytes <= 0) return ''
  return `${formatFixed(bytes / (1024 * 1024), 2)} MB`
})

const progressPercent = computed(() => {
  const current = appUpdateProgress.value
  if (!current || current.totalBytes <= 0) return null
  return Math.min(100, Math.round((current.downloadedBytes / current.totalBytes) * 100))
})
</script>

<template>
  <Teleport to="body">
    <div
      v-if="appUpdateDialogOpen && appUpdate && release"
      class="modal-backdrop"
      @click.self="dismissAppUpdate(false)"
    >
      <div
        class="update-modal"
        role="dialog"
        aria-modal="true"
        :aria-label="copy.updates.appUpdate.dialogTitle"
      >
        <header class="update-modal-head">
          <div class="update-modal-title">
            <span class="update-modal-icon">
              <Sparkles :size="18" aria-hidden="true" />
            </span>
            <div>
              <h3>{{ copy.updates.appUpdate.dialogTitle }}</h3>
              <p class="update-modal-sub">
                {{
                  copy.updates.appUpdate.dialogSubtitle(
                    appUpdate.currentVersion,
                    release.version,
                    sourceLabel,
                  )
                }}
              </p>
            </div>
          </div>
          <button
            type="button"
            class="btn btn-xs btn-ghost"
            :disabled="installingAppUpdate"
            :aria-label="copy.confirm.cancel"
            @click="dismissAppUpdate(false)"
          >
            <X :size="15" aria-hidden="true" />
          </button>
        </header>

        <div class="update-modal-body">
          <template v-if="release.changelog">
            <p class="changelog-summary">{{ localized(release.changelog.summary) }}</p>

            <div v-if="release.changelog.changes.length" class="changelog-section">
              <h4>{{ copy.updates.appUpdate.changelogTitle }}</h4>
              <ul class="changelog-list">
                <li v-for="(item, idx) in release.changelog.changes" :key="idx">
                  <span class="badge badge-accent">
                    {{ copy.updates.appUpdate.categories[item.category] ?? item.category }}
                  </span>
                  <div class="changelog-item-copy">
                    <strong>{{ localized(item.title) }}</strong>
                    <p>{{ localized(item.details) }}</p>
                  </div>
                </li>
              </ul>
            </div>

            <div v-if="release.changelog.upgradeNotes.length" class="changelog-section">
              <h4>{{ copy.updates.appUpdate.upgradeNotesTitle }}</h4>
              <ul class="plain-list">
                <li v-for="(note, idx) in release.changelog.upgradeNotes" :key="idx">{{ localized(note) }}</li>
              </ul>
            </div>

            <div v-if="release.changelog.knownIssues.length" class="changelog-section">
              <h4>{{ copy.updates.appUpdate.knownIssuesTitle }}</h4>
              <ul class="plain-list">
                <li v-for="(issue, idx) in release.changelog.knownIssues" :key="idx">{{ localized(issue) }}</li>
              </ul>
            </div>
          </template>
          <p v-else-if="localized(release.notes)" class="release-notes-pre">{{ localized(release.notes) }}</p>

          <p class="installer-meta">
            {{ copy.updates.appUpdate.fileInfo(release.filename, fileSizeText) }}
          </p>

          <div
            v-if="installingAppUpdate && appUpdateProgress"
            class="update-progress"
            role="status"
            aria-live="polite"
          >
            <div class="update-progress-head">
              <span>{{ copy.updates.appUpdate.stages[appUpdateProgress.stage] }}</span>
              <span v-if="progressPercent !== null" class="mono">
                {{ progressPercent }}%
                ({{ formatFixed(appUpdateProgress.downloadedBytes / (1024 * 1024), 2) }} /
                {{ formatFixed(appUpdateProgress.totalBytes / (1024 * 1024), 2) }} MB)
              </span>
            </div>
            <div class="update-progress-track">
              <div
                class="update-progress-fill"
                :class="{ indeterminate: progressPercent === null }"
                :style="progressPercent !== null ? { width: `${progressPercent}%` } : undefined"
              ></div>
            </div>
          </div>

          <div v-if="appUpdateError" class="banner banner-danger" role="alert">
            {{ appUpdateError }}
          </div>
        </div>

        <footer class="update-modal-actions">
          <button
            type="button"
            class="btn btn-ghost"
            :disabled="installingAppUpdate"
            @click="dismissAppUpdate(true)"
          >
            {{ copy.updates.appUpdate.skipBtn }}
          </button>
          <div class="update-modal-primary-actions">
            <button
              type="button"
              class="btn"
              :disabled="installingAppUpdate"
              @click="dismissAppUpdate(false)"
            >
              {{ copy.updates.appUpdate.laterBtn }}
            </button>
            <button
              type="button"
              class="btn btn-primary"
              :disabled="installingAppUpdate"
              @click="acceptAndInstallAppUpdate"
            >
              <DownloadCloud :size="14" aria-hidden="true" />
              {{
                installingAppUpdate
                  ? copy.updates.appUpdate.updatingBtn
                  : copy.updates.appUpdate.updateNowBtn
              }}
            </button>
          </div>
        </footer>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.modal-backdrop {
  position: fixed;
  inset: 0;
  z-index: 85;
  background: var(--bg-overlay);
  display: grid;
  place-items: center;
  padding: 16px;
}

.update-modal {
  width: min(560px, 100%);
  max-height: min(84vh, 720px);
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-lg);
  box-shadow: var(--shadow-lg);
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.update-modal-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 12px;
  padding: 16px 18px;
  border-bottom: 1px solid var(--border-subtle);
}

.update-modal-title {
  display: flex;
  align-items: flex-start;
  gap: 11px;
}

.update-modal-icon {
  width: 34px;
  height: 34px;
  border-radius: var(--radius-sm);
  background: var(--accent-soft);
  color: var(--accent);
  display: grid;
  place-items: center;
  flex: none;
}

.update-modal-title h3 {
  font-size: 15.5px;
  font-weight: 660;
  color: var(--text-primary);
}

.update-modal-sub {
  margin-top: 2px;
  font-size: 12.5px;
  color: var(--text-secondary);
}

.update-modal-body {
  padding: 16px 18px;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.changelog-summary {
  font-size: 13.5px;
  line-height: 1.55;
  color: var(--text-primary);
}

.changelog-section h4 {
  font-size: 12px;
  font-weight: 650;
  text-transform: uppercase;
  letter-spacing: 0.03em;
  color: var(--text-muted);
  margin-bottom: 6px;
}

.changelog-list {
  list-style: none;
  padding: 0;
  margin: 0;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.changelog-list li {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  padding: 9px 11px;
  border-radius: var(--radius-sm);
  background: var(--bg-surface-alt);
  border: 1px solid var(--border-subtle);
}

.changelog-item-copy {
  display: flex;
  flex-direction: column;
  gap: 2px;
  font-size: 12.5px;
  line-height: 1.5;
  color: var(--text-secondary);
}

.changelog-item-copy strong {
  color: var(--text-primary);
}

.plain-list {
  margin: 0;
  padding-left: 18px;
  display: flex;
  flex-direction: column;
  gap: 4px;
  font-size: 12.5px;
  line-height: 1.5;
  color: var(--text-secondary);
}

.release-notes-pre {
  white-space: pre-wrap;
  font-size: 12.5px;
  line-height: 1.55;
  color: var(--text-secondary);
  padding: 10px 12px;
  border-radius: var(--radius-sm);
  background: var(--bg-surface-alt);
  border: 1px solid var(--border-subtle);
  max-height: 220px;
  overflow-y: auto;
}

.installer-meta {
  font-size: 12px;
  color: var(--text-muted);
}

.update-progress {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 10px 12px;
  border-radius: var(--radius-sm);
  background: var(--bg-surface-alt);
  border: 1px solid var(--border-subtle);
}

.update-progress-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  font-size: 12.5px;
  color: var(--text-primary);
}

.update-progress-track {
  height: 7px;
  border-radius: var(--radius-pill);
  background: var(--bg-well);
  border: 1px solid var(--border-subtle);
  overflow: hidden;
}

.update-progress-fill {
  height: 100%;
  border-radius: var(--radius-pill);
  background: var(--accent);
  transition: width 0.14s ease;
}

.update-progress-fill.indeterminate {
  width: 35%;
  animation: app-progress-slide 1.2s ease-in-out infinite;
}

.update-modal-actions {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 12px 18px;
  border-top: 1px solid var(--border-subtle);
  background: var(--bg-surface-alt);
}

.update-modal-primary-actions {
  display: flex;
  align-items: center;
  gap: 8px;
}

@keyframes app-progress-slide {
  0% {
    transform: translateX(-100%);
  }
  100% {
    transform: translateX(300%);
  }
}
</style>
