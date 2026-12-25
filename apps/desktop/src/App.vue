<script setup lang="ts">
import { computed, onMounted, onUnmounted, type Component } from 'vue'
import AppSettingsDrawer from './components/AppSettingsDrawer.vue'
import AppUpdateDialog from './components/AppUpdateDialog.vue'
import ConnectionDrawer from './components/ConnectionDrawer.vue'
import NavRail from './components/NavRail.vue'
import ToastStack from './components/ToastStack.vue'
import TopBar from './components/TopBar.vue'
import { useInstrument, type ViewId } from './composables/useInstrument'
import { useUpdates } from './composables/useUpdates'
import BlueLightView from './views/BlueLightView.vue'
import ChromaticityView from './views/ChromaticityView.vue'
import DiagnosticsView from './views/DiagnosticsView.vue'
import FlashView from './views/FlashView.vue'
import FlickerView from './views/FlickerView.vue'
import GlassView from './views/GlassView.vue'
import IrTestView from './views/IrTestView.vue'
import LightQualityView from './views/LightQualityView.vue'
import LiveSpectrumView from './views/LiveSpectrumView.vue'
import PlantLightView from './views/PlantLightView.vue'
import SettingsView from './views/SettingsView.vue'
import UltravioletView from './views/UltravioletView.vue'
import UpdatesView from './views/UpdatesView.vue'

const { activeView, startLifecycle, stopLifecycle } = useInstrument()
const { startUpdateMonitoring, stopUpdateMonitoring } = useUpdates()

const viewRegistry: Record<ViewId, Component> = {
  spectrum: LiveSpectrumView,
  quality: LightQualityView,
  cie: ChromaticityView,
  glass: GlassView,
  blueLight: BlueLightView,
  flicker: FlickerView,
  flash: FlashView,
  ir: IrTestView,
  uv: UltravioletView,
  plant: PlantLightView,
  settings: SettingsView,
  updates: UpdatesView,
  diagnostics: DiagnosticsView,
}

const currentViewComponent = computed(() => viewRegistry[activeView.value])

onMounted(() => {
  startLifecycle()
  startUpdateMonitoring()
})
onUnmounted(() => {
  stopLifecycle()
  stopUpdateMonitoring()
})
</script>

<template>
  <div class="studio-shell">
    <TopBar />
    <div class="studio-body">
      <NavRail />
      <main class="studio-main">
        <div class="studio-container">
          <KeepAlive>
            <component :is="currentViewComponent" />
          </KeepAlive>
        </div>
      </main>
    </div>
    <ConnectionDrawer />
    <AppSettingsDrawer />
    <AppUpdateDialog />
    <ToastStack />
  </div>
</template>

<style scoped>
.studio-shell {
  min-height: 100vh;
  display: flex;
  flex-direction: column;
}

.studio-body {
  flex: 1;
  display: flex;
  min-height: calc(100vh - var(--topbar-height));
  min-width: 0;
}

.studio-main {
  flex: 1;
  min-width: 0;
  padding: 20px clamp(16px, 2.5vw, 30px) 32px;
  overflow-x: hidden;
}

.studio-container {
  max-width: 1280px;
  margin-inline: auto;
  min-width: 0;
}

@media (max-width: 820px) {
  .studio-body {
    flex-direction: column;
  }
  .studio-main {
    padding: 16px 14px 28px;
  }
}
</style>
