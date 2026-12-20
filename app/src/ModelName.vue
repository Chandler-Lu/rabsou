<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { feedback } from './locales/feedback'
import { computed, ref, watch } from 'vue'
import { backend, type ApiKind, type Mode } from './backend'
import { privacyText as t } from './messages'

const model = defineModel<string>({ required: true })
const props = defineProps<{ kind: ApiKind, endpoint: string, mode: Mode, token: string, removing: boolean }>()
const fieldId = computed(() => props.kind === 'embedded' ? 'embedded-model' : 'api-model')
const options = ref<string[]>([])
const loading = ref(false)
const error = ref('')
let version = 0
function reset() {
  version++
  options.value = []
  loading.value = false
  error.value = ''
}
watch(() => [props.kind, props.endpoint, props.token, props.removing], reset)

async function fetchModels() {
  if (loading.value || props.removing || !props.endpoint.trim()) return
  const current = ++version
  loading.value = true
  error.value = ''
  try {
    const ids = await backend.listModels(props.kind, props.endpoint, props.mode, props.token.trim() || null)
    if (version === current) options.value = ids
  } catch (e) {
    if (version === current) error.value = typeof e === 'string' ? e : t.fetchFailed
  } finally {
    if (version === current) loading.value = false
  }
}
</script>

<template>
  <div class="line model-name">
    <label :for="fieldId">{{ t.apiModel }}</label>
    <div class="field">
      <select v-if="options.length" :id="fieldId" v-model="model">
        <option v-if="!model" disabled value="">{{ t.pickModel(options.length) }}</option>
        <option v-else-if="!options.includes(model)" :value="model">{{ model }} · {{ t.customModel }}</option>
        <option v-for="id in options" :key="id" :value="id">{{ id }}</option>
      </select>
      <input v-else type="text" :id="fieldId" v-model="model" maxlength="256" autocomplete="off" spellcheck="false" />
      <button v-if="options.length" type="button" class="link manual-model" @click="reset">{{ t.enterModel }}</button>
      <button v-else type="button" class="link fetch-models" :disabled="loading || !endpoint.trim() || removing" @click="fetchModels">
        {{ loading ? t.fetching : t.fetch }}
      </button>
    </div>
  </div>
  <p v-if="error" class="caution" role="alert">{{ feedback(error) }}</p>
</template>

<style scoped>
.model-name label, button { flex: none; white-space: nowrap; }
.field { display: flex; align-items: center; gap: 8px; width: var(--field-width); }
.field :is(input, select) { flex: 1; width: 0; text-overflow: ellipsis; }
.field button { background: var(--mist); padding-inline: 9px; }
</style>
