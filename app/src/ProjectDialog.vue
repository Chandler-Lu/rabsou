<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { feedback } from './locales/feedback'
import { computed, nextTick, ref } from 'vue'
import { backend, type Folder, type ProjectEdit, type Status } from './backend'
import { folderText as t } from './messages'
import { folderPaths } from './projects'

type Page = 'list' | 'new' | 'add' | 'rename' | 'delete' | 'folder' | 'detach' | 'repair' | 'forget'
const props = defineProps<{ status: Status, blocked: boolean }>()
const emit = defineEmits<{ closed: [], rebuilding: [] }>()
const dialog = ref<HTMLDialogElement>()
const page = ref<Page>('list')
const active = computed(() => props.status.projects.find(item => item.id === props.status.projectId))
const missing = computed(() => active.value?.missing ?? [])
const original = ref('')
const name = ref('')
const paths = ref('')
const folder = ref<Folder>()
const rules = ref('')
const archives = ref(false)
const embedded = ref(false)
const busy = ref(false)
const message = ref('')
const titles = computed<Record<Page, string>>(() => ({
  list: t.projects, new: t.create, add: t.add, rename: t.editProject,
  repair: t.repair, forget: t.remove, delete: t.deleteProject, folder: t.edit, detach: t.remove,
}))
const folders = computed(() => folderPaths(paths.value))
const validation = computed(() => {
  if (page.value === 'new' || page.value === 'rename') {
    if (props.status.projects.some(p => p.name === name.value.trim() && (page.value === 'new' || p.id !== active.value?.id))) {
      return t.nameTaken
    }
  }
  if (page.value === 'add' && folders.value.length && folders.value.every(path => props.status.roots.some(r => r.path === path))) {
    return t.duplicate
  }
  return ''
})
const submitLabel = computed(() => {
  switch (page.value) {
    case 'delete': return t.confirmDelete
    case 'forget':
    case 'detach': return t.confirm
    case 'new': return t.create
    case 'add': return t.add
    default: return t.save
  }
})
const disabled = computed(() => busy.value || !!validation.value
  || ((page.value === 'new' || page.value === 'rename') && !name.value.trim())
  || (page.value === 'repair' && folders.value.length !== 1)
  || (page.value === 'add' && !folders.value.length))

function go(next: Page, root?: Folder) {
  message.value = ''
  if (next === 'new' || next === 'add' || next === 'rename') {
    name.value = next === 'new' ? '' : active.value?.name ?? ''
    paths.value = ''
  }
  if (root) {
    folder.value = root
    archives.value = root.archives ?? false
    embedded.value = root.embedded ?? false
    rules.value = root.excludes.join('\n')
  }
  page.value = next
  void nextTick(() => dialog.value?.querySelector<HTMLElement>('input, textarea, [aria-current=true]')?.focus())
}

function repair(path: string) {
  original.value = paths.value = path
  go('repair')
}

function show(next: 'list' | 'new' | 'add' | 'folder', path = '', rootId?: number) {
  go(next, props.status.roots.find(r => r.id === rootId))
  if (path) {
    paths.value = path
    if (next === 'new') name.value = path.split(/[\\/]/).pop() ?? ''
  }
  dialog.value?.showModal()
}

function back() {
  if (page.value === 'delete') go('rename')
  else if (page.value === 'forget') go('repair')
  else if (page.value === 'detach') go('folder')
  else if (active.value) go('list')
  else dialog.value?.close()
}

async function choose() {
  busy.value = true
  message.value = ''
  try {
    const selected = await backend.choose(page.value === 'repair' ? t.repair : t.add)
    if (page.value === 'repair') {
      if (selected.length > 1) message.value = t.single
      else if (selected.length) paths.value = selected[0]
    } else if (selected.length) paths.value = [...new Set([...folders.value, ...selected])].join('\n')
  } catch {
    message.value = t.chooseFailed
  } finally {
    busy.value = false
  }
}

async function change(edit: ProjectEdit) {
  if (busy.value) return
  busy.value = true
  message.value = ''
  try {
    await backend.changeProject(edit)
    if (edit.action === 'delete' || (edit.action === 'save' && edit.id === null)) dialog.value?.close()
    else go('list')
  } catch (error) {
    message.value = typeof error === 'string' ? error : t.saveFailed
  } finally {
    busy.value = false
  }
}

async function save() {
  if (disabled.value) return
  const id = active.value?.id
  if (page.value === 'new') return change({ action: 'save', id: null, name: name.value.trim(), paths: folders.value })
  if (id == null) return
  if (page.value === 'repair' || page.value === 'forget') {
    return change({ action: 'resolve', project: id, path: original.value, replacement: page.value === 'repair' ? folders.value[0] : null })
  }
  if (page.value === 'delete') return change({ action: 'delete', id })
  if (page.value === 'detach' && folder.value) return change({ action: 'detach', project: id, root: folder.value.id })
  if (page.value === 'add' || page.value === 'rename') {
    return change({ action: 'save', id, name: name.value.trim(), paths: folders.value })
  }
  if (page.value === 'folder' && folder.value) {
    busy.value = true
    try {
      const excludes = rules.value.split('\n').map(line => line.trim()).filter(Boolean)
      await backend.exclude(folder.value.id, excludes, archives.value, embedded.value)
      go('list')
    } catch (error) {
      message.value = typeof error === 'string' ? error : t.saveFailed
    } finally {
      busy.value = false
    }
  }
}

async function rebuild() {
  if (busy.value || props.blocked) return
  busy.value = true
  try {
    await backend.rebuild(props.status.generation)
    emit('rebuilding')
    dialog.value?.close()
  } catch (error) { message.value = typeof error === 'string' ? error : t.controlFailed }
  finally { busy.value = false }
}

async function rescan() {
  if (!folder.value) return
  busy.value = true
  try {
    await backend.rescan(folder.value.id)
    dialog.value?.close()
  } catch (error) {
    message.value = typeof error === 'string' ? error : t.rescanFailed
  } finally {
    busy.value = false
  }
}

defineExpose({ show })
</script>

<template>
  <dialog ref="dialog" class="projects" aria-labelledby="projects-title" @close="emit('closed')"
    @cancel="busy && $event.preventDefault()" @input="message = ''">
    <div class="project-heading">
      <h2 id="projects-title">{{ titles[page] }}</h2>
      <button type="button" :disabled="busy" :aria-label="t.closeProject" @click="dialog?.close()">
        <svg viewBox="0 0 24 24"><path d="m6 6 12 12M6 18 18 6"/></svg>
      </button>
    </div>
    <template v-if="page === 'list'">
      <div class="project-layout">
        <div class="project-picker">
          <div class="project-list">
            <button v-for="item in status.projects" :key="item.id" :title="item.name" :disabled="busy"
              :aria-current="item.id === status.projectId"
              @click="item.id !== status.projectId && change({ action: 'select', id: item.id })">
              <span>{{ item.name }}</span><small :class="{ unavailable: item.missing?.length }">{{ item.missing?.length ? '⚠ ' : '' }}{{ item.roots.length + (item.missing?.length ?? 0) }}</small>
            </button>
          </div>
          <button class="new-project" :disabled="busy" @click="go('new')">＋ {{ t.create }}</button>
        </div>
        <div class="project-detail">
          <div class="project-row">
            <strong :title="active?.name">{{ active?.name }}</strong>
            <button :disabled="busy" @click="go('rename')">{{ t.editProject }}</button>
          </div>
          <div class="project-row">
            <span>{{ t.title }} · {{ status.roots.length + missing.length }}<span v-if="missing.length" class="unavailable"> · {{ t.unresolved(missing.length) }}</span></span>
            <button :disabled="busy" @click="go('add')">＋ {{ t.add }}</button>
          </div>
          <div class="project-roots">
            <p v-if="!status.roots.length && !missing.length">{{ t.noFolders }}</p>
            <button v-for="{ path } in missing" :key="path" class="project-entry unavailable" :disabled="busy" @click="repair(path)">
              <svg viewBox="0 0 24 24"><path d="M12 3 2 21h20L12 3ZM12 10v4m0 3v.2"/></svg>
              <span><strong>{{ t.missing }}</strong><span>{{ path }}</span></span>
              <small>{{ t.repair }}</small>
            </button>
            <button v-for="root in status.roots" :key="root.id" class="project-entry" :disabled="busy" @click="go('folder', root)">
              <svg viewBox="0 0 24 24"><path d="M3 6a2 2 0 0 1 2-2h5l3 3h6a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z"/></svg>
              <span><strong>{{ root.label }}</strong><small v-if="root.offline">{{ t.offlineLabel }}</small>
                <small v-else-if="root.unreadable" :title="t.unreadableHint">{{ t.unreadable(root.unreadable) }}</small>
                <small v-if="root.kind && root.kind !== 'internal'">{{ t[root.kind] }}</small>
                <small v-if="root.shared">{{ t.shared }}</small><span>{{ root.path }}</span><span v-if="root.images || root.scans" class="pending-docs">{{ t.deepCount(root.images || 0, root.scans || 0) }}</span></span>
              <svg viewBox="0 0 24 24"><path d="m9 6 6 6-6 6"/></svg>
            </button>
          </div>
        </div>
      </div>
      <p v-if="message" role="alert">{{ feedback(message) }}</p>
      <div class="project-actions">
        <button class="rebuild" :disabled="busy || blocked || !status.roots.some(root => !root.offline)"
          :title="t.rebuildHint" @click="rebuild">
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 11a9 9 0 1 1 2 7M3 4v7h7"/></svg>
          {{ t.rebuild }}
        </button>
        <button class="primary" :disabled="busy" @click="dialog?.close()">{{ t.done }}</button>
      </div>
    </template>
    <form v-else @submit.prevent="save">
      <div class="project-fields">
        <label v-if="page === 'new' || page === 'rename'">
          {{ t.projectName }}
          <input v-model="name" :placeholder="t.nameExample" autocomplete="off" required />
        </label>
        <strong v-else-if="page === 'repair' || page === 'forget'">{{ original }}</strong>
        <strong v-else>{{ page === 'folder' || page === 'detach' ? folder?.path : active?.name }}</strong>
        <template v-if="page === 'new' || page === 'add'">
          <div class="project-row">
            <label for="paths">{{ t.paths }}</label>
            <button type="button" :disabled="busy" @click="choose">{{ t.pick }}</button>
          </div>
          <textarea id="paths" v-model="paths" :placeholder="t.pathHint" rows="5" spellcheck="false" />
          <div class="project-row">
            <span>{{ t.multiple }}</span><span>{{ t.pathCount(folders.length) }}</span>
          </div>
        </template>
        <template v-else-if="page === 'repair'">
          <div class="project-row">
            <label for="replacement">{{ t.paths }}</label>
            <button type="button" :disabled="busy" @click="choose">{{ t.pick }}</button>
          </div>
          <input id="replacement" v-model="paths" autocomplete="off" spellcheck="false" required />
          <p>{{ t.missingHint }}</p>
        </template>
        <p v-else-if="page === 'forget'">{{ t.confirmHint }}</p>
        <p v-else-if="page === 'delete'">{{ t.deleteHint }}</p>
        <p v-else-if="page === 'detach'">{{ t.confirmHint }}</p>
        <template v-else-if="page === 'folder'">
          <p v-if="folder?.kind && folder.kind !== 'internal'">{{ t.externalHint }}</p>
          <p v-if="folder?.shared">{{ t.sharedHint }}</p>
          <div class="project-row">
            <label for="rules">{{ t.rules }}</label>
            <button v-if="folder?.kind && folder.kind !== 'internal'" type="button" :disabled="busy || blocked" @click="rescan">{{ t.rescan }}</button>
          </div>
          <textarea id="rules" v-model="rules" rows="4" :placeholder="t.rulesExample" spellcheck="false" />
          <p>{{ t.rulesHint }}</p>
          <label class="folder-toggle"><input type="checkbox" v-model="archives" aria-describedby="archive-hint" />{{ t.archives }}</label>
          <p id="archive-hint">{{ t.archiveHint }}</p>
          <label class="folder-toggle"><input type="checkbox" v-model="embedded" aria-describedby="embedded-hint" />{{ t.embedded }}</label>
          <p id="embedded-hint">{{ t.embeddedHint }}</p>
        </template>
      </div>
      <p v-if="validation || message" role="alert">{{ validation || feedback(message) }}</p>
      <div class="project-actions">
        <button v-if="page === 'repair'" class="remove" type="button" :disabled="busy" @click="go('forget')">{{ t.remove }}</button>
        <button v-if="page === 'folder'" class="remove" type="button" :disabled="busy" @click="go('detach')">{{ t.remove }}</button>
        <button v-if="page === 'rename'" class="remove" type="button" :disabled="busy" @click="go('delete')">{{ t.deleteProject }}</button>
        <button type="button" :disabled="busy" @click="back">{{ t.cancel }}</button>
        <button class="primary" :disabled="disabled">{{ submitLabel }}</button>
      </div>
    </form>
  </dialog>
</template>
