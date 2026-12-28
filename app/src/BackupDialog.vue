<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import Sheet from './Sheet.vue'
import { feedback } from './locales/feedback'
import { computed, nextTick, ref } from 'vue'
import { backend, type BackupPreview } from './backend'
import { backupText as t, folderText, privacyText, settingsText } from './messages'

const emit = defineEmits<{ completed: [text: () => string, imported: boolean], failed: [message: string] }>()
const dialog = ref<InstanceType<typeof Sheet>>()
const exporting = ref(false)
const preview = ref<BackupPreview>()
const password = ref('')
const repeat = ref('')
const includeProjects = ref(false)
const includeLibrary = ref(true)
const includeKeys = ref(true)
const mac = navigator.platform.includes('Mac')
const busy = ref(false)
const error = ref('')
const mismatch = computed(() => exporting.value && repeat.value !== password.value)
const disabled = computed(() => busy.value || (!preview.value && (!password.value ||
  (exporting.value && (Array.from(password.value.trim()).length < 8 || mismatch.value)))))

function reset() {
  password.value = repeat.value = error.value = ''
  preview.value = undefined
  includeProjects.value = false
  includeLibrary.value = true
  includeKeys.value = true
}

async function show(save: boolean) {
  if (busy.value) return
  reset()
  exporting.value = save
  busy.value = true
  try {
    if (save || await backend.selectBackup()) dialog.value?.showModal()
  } catch (e) { emit('failed', typeof e === 'string' ? e : t.failed) }
  finally { busy.value = false }
}

function closed() {
  reset()
  if (!exporting.value) void backend.cancelBackup().catch(() => emit('failed', t.failed))
}

async function submit() {
  if (disabled.value) return
  busy.value = true
  error.value = ''
  try {
    if (exporting.value) {
      const count = await backend.exportSettings(password.value, includeProjects.value, includeKeys.value, includeLibrary.value)
      if (count === null) return
      emit('completed', () => t.exported(count), false)
    } else if (!preview.value) {
      preview.value = await backend.previewBackup(password.value)
      password.value = ''
      includeProjects.value = preview.value.projects.length > 0
      await nextTick()
      dialog.value?.querySelector('h2')?.focus()
      return
    } else {
      const result = await backend.importSettings(includeProjects.value)
      emit('completed', () => [t.imported, result.missing && t.missing(result.missing), result.restart && t.restart].filter(Boolean).join(' '), true)
    }
    dialog.value?.close()
  } catch (e) {
    error.value = typeof e === 'string' ? e : t.failed
    if (preview.value) {
      emit('failed', error.value)
      dialog.value?.close()
    }
  } finally { busy.value = false }
}

defineExpose({ show })
</script>

<template>
  <Sheet page size="form" ref="dialog" class="backup" label="backup-title" @close="closed"
    @cancel="busy && $event.preventDefault()">
    <template #title>{{ exporting ? settingsText.export : settingsText.import }}</template>
    <form id="backup-form" class="scroll" @submit.prevent="submit" @input="error = ''">
      <template v-if="preview">
        <div class="stack">
          <strong>{{ t.platform[preview.platform] }} · {{ t.summary(preview.keys) }} · {{ privacyText.summary[preview.global] }}</strong>
          <p v-if="!preview.samePlatform" class="cross">{{ t.cross }}</p>
          <p>{{ t.overwrite }}</p>
          <details>
            <summary>{{ t.network }}</summary>
            <p>{{ privacyText.image }} · {{ privacyText.images[preview.image] }}</p>
            <p>{{ privacyText.embedded }} · {{ preview.embedded ? privacyText.images[preview.embedded] : privacyText.followImage }}</p>
            <p>{{ privacyText.pdf }} · {{ privacyText.pdfs[preview.pdf] }}</p>
            <p v-for="(value, i) in preview.endpoints" :key="i">{{ value }}</p>
            <p v-for="value in preview.trusted" :key="value">{{ t.trusted }} · {{ value }}</p>
          </details>
        </div>
        <div v-if="preview.projects.length" class="stack divider">
          <label class="line">{{ t.restore }}<input type="checkbox" v-model="includeProjects" :disabled="busy" /></label>
          <p>{{ t.merge }}</p>
          <details>
            <summary>{{ t.folders }} · {{ preview.projects.length }}</summary>
            <div v-for="[name, paths] in preview.projects" :key="name">
              <strong>{{ name }}</strong>
              <p v-for="path in paths" :key="path">{{ path }}</p>
            </div>
          </details>
        </div>
      </template>
      <template v-else>
        <p>{{ exporting ? t.hint : t.unlock }}</p>
        <div class="stack">
          <label class="line">{{ t.password }}
            <input v-model="password" type="password" :autocomplete="exporting ? 'new-password' : 'off'"
              :placeholder="exporting ? t.length : ''" :readonly="busy" required autofocus />
          </label>
          <label v-if="exporting" class="line">{{ t.repeat }}
            <input v-model="repeat" type="password" autocomplete="new-password" :readonly="busy" required />
          </label>
          <p v-if="repeat && mismatch" class="caution">{{ t.different }}</p>
        </div>
        <div v-if="exporting" class="stack divider">
          <label class="line">{{ t.keys }}<input class="include-keys" type="checkbox" v-model="includeKeys" :disabled="busy" /></label>
          <p v-if="mac && includeKeys">{{ t.keychain }}</p>
          <p v-else-if="!includeKeys">{{ t.withoutKeys }}</p>
          <label class="line">{{ t.library }}<input class="include-library" type="checkbox" v-model="includeLibrary" :disabled="busy" /></label>
          <label class="line">{{ t.paths }}<input class="include-projects" type="checkbox" v-model="includeProjects" :disabled="busy" /></label>
          <p>{{ t.pathHint }}</p>
        </div>
      </template>
    </form>
    <p v-if="error" role="alert">{{ feedback(error) }}</p>
    <div class="actions">
      <button type="button" :disabled="busy" @click="dialog?.close()">{{ folderText.cancel }}</button>
      <button form="backup-form" class="primary" :disabled="disabled">
        {{ busy ? t.working : exporting ? settingsText.export : preview ? t.apply : t.preview }}
      </button>
    </div>
  </Sheet>
</template>

<style scoped>
.backup h2 { outline: none; }
.backup input[type=password] { width: var(--field-width); }
.backup .cross { color: var(--green); background: var(--active); border-radius: var(--radius-md); padding: 8px 10px; }
.backup details { overflow-wrap: anywhere; }
.backup details div + div { margin-top: 8px; }
</style>
