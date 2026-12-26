<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { ref } from 'vue'
import { backend, type Reference, type EvidenceOrigin } from './backend'
import { evidenceText as t } from './messages'
import { feedback } from './locales/feedback'
import { excerpts } from './evidence'

const props = defineProps<{ generation: number, sources: Reference[], origin: EvidenceOrigin, question?: string }>()
const added = ref(false)
const busy = ref(false)
const error = ref('')
async function add() {
  busy.value = true
  error.value = ''
  try {
    await backend.evidenceAdd(props.generation, excerpts(props.sources), props.origin, props.question)
    added.value = true
  } catch (e) { error.value = typeof e === 'string' ? feedback(e) : t.failed }
  finally { busy.value = false }
}
</script>

<template>
  <button class="add-evidence" :disabled="busy || added" @click="add">{{ added ? t.added : t.add }}</button>
  <small v-if="error" role="alert">{{ error }}</small>
</template>
