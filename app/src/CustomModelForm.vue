<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { computed, reactive, ref } from 'vue'
import { backend, type CustomModel, type EmbeddingOptions, type LocalModel, type ModelKind } from './backend'
import { modelText as t } from './messages'

const props = defineProps<{ kind: ModelKind, models: LocalModel[], busy: boolean }>()
const emit = defineEmits<{ save: [CustomModel], cancel: [], failed: [unknown] }>()
const options = reactive<EmbeddingOptions>({ pooling: 'cls', queryPrefix: '', passagePrefix: '', maxTokens: 512 })
const name = ref('')
const copy = ref(true)
const paths = reactive({ model: '', tokenizer: '', det: '', rec: '', dict: '' })
const fields = computed(() => props.kind === 'ocr' ? ['det', 'rec', 'dict'] as const : ['model', 'tokenizer'] as const)
const complete = computed(() => name.value.trim() && fields.value.every(k => paths[k]))
async function choose(key: keyof typeof paths) {
  try {
    const path = await backend.chooseModelFile()
    if (path) paths[key] = path
  } catch (error) { emit('failed', error) }
}
function submit() {
  if (!complete.value || props.busy) return
  const base = { name: name.value.trim(), copy: copy.value }
  if (props.kind === 'ocr') {
    const { det, rec, dict } = paths
    emit('save', { ...base, kind: 'ocr', det, rec, dict })
  } else {
    const { model, tokenizer } = paths
    emit('save', { ...base, kind: 'embedding', model, tokenizer, options: { ...options } })
  }
}
</script>

<template>
  <form class="stack" @submit.prevent="submit">
    <fieldset class="stack" :disabled="busy">
      <div class="segmented">
        <label v-for="value in [true, false]" :key="String(value)">
          <input v-model="copy" type="radio" name="storage" :value="value" />{{ value ? t.copy : t.path }}
        </label>
      </div>
      <p>{{ copy ? t.copyHint : t.pathHint }}</p>
      <label class="line">{{ t.name }}<input v-model="name" required /></label>
      <div v-for="key in fields" :key="key" class="line">
        <span>{{ t.fields[key] }}</span>
        <button class="link pick" type="button" :title="paths[key]" :aria-label="t.fields[key]" @click="choose(key)">
          {{ paths[key].split(/[\\/]/).pop() || t.choose }}
        </button>
      </div>
      <template v-if="kind === 'embedding'">
        <div class="presets">
          <span>{{ t.preset }}</span>
          <button v-for="entry in models.filter(m => m.preset)" :key="entry.id" class="link" type="button"
            @click="Object.assign(options, entry.preset)">{{ entry.name }}</button>
        </div>
        <label class="line">{{ t.pooling }}
          <select v-model="options.pooling">
            <option value="cls">CLS</option><option value="mean">{{ t.mean }}</option>
            <option value="sentence">{{ t.sentence }}</option>
          </select>
        </label>
        <label class="line">{{ t.query }}<input v-model="options.queryPrefix" /></label>
        <label class="line">{{ t.passage }}<input v-model="options.passagePrefix" /></label>
        <label class="line">{{ t.limit }}<input v-model.number="options.maxTokens" type="number" min="1" max="1024" required /></label>
      </template>
      <p>{{ t.notice }}</p>
      <div class="line">
        <button type="button" @click="emit('cancel')">{{ t.back }}</button>
        <button type="submit" class="primary" :disabled="!complete">{{ busy ? t.verifying : t.validate }}</button>
      </div>
    </fieldset>
  </form>
</template>

<style scoped>
.line input, .line select, .pick { width: 56%; }
.pick { text-align: right; text-overflow: ellipsis; white-space: nowrap; overflow: hidden; }
.presets { display: flex; flex-wrap: wrap; align-items: center; gap: 4px 12px; }
.primary { padding-inline: 16px; }
</style>
