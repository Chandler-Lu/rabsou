<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { nextTick, onMounted, onUnmounted, ref } from 'vue'
import icon from '../src-tauri/icons/icon.svg'
import folder from './folder.svg'
import { appName } from './messages'
import { backend, failureText, percent, sizeLabel } from './backend'
import { useSearch } from './search'
import './style.css'

const { status, query, composing, options, hits, elapsed, problem, pending, selected } = useSearch()
const startup = ref<number>()
const input = ref<HTMLInputElement>()
const dialog = ref<HTMLDialogElement>()
const failures = ref<HTMLDialogElement>()
const busy = ref(false)
const path = ref('')
const notice = ref('')
const shortcut = ref('⌘ F')
const date = new Intl.DateTimeFormat('zh-CN', { dateStyle: 'medium' })

async function build(directory: string) {
  if (!directory || busy.value) return
  dialog.value?.close()
  busy.value = true
  notice.value = ''
  try {
    status.value = await backend.build(directory)
    input.value?.focus()
  } catch (error) {
    notice.value = typeof error === 'string' ? error : '无法建立索引，请检查文件夹权限'
  } finally {
    path.value = ''
    busy.value = false
  }
}

async function choose() {
  if (busy.value) return
  try {
    const directory = await backend.choose()
    if (directory) await build(directory)
  } catch {
    dialog.value?.showModal()
  }
}

async function open(index: number) {
  const hit = hits.value[index]
  if (!hit || !status.value) return
  selected.value = index
  notice.value = ''
  try {
    await backend.open(hit.fileId, status.value.generation)
  } catch (error) {
    notice.value = typeof error === 'string' ? error : '无法打开原文件'
  }
}

function keyboard(event: KeyboardEvent) {
  if (event.isComposing || composing.value || dialog.value?.open || failures.value?.open) return
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'f') {
    event.preventDefault()
    input.value?.select()
    input.value?.focus()
    return
  }
  if (event.target !== input.value && !(event.target as Element)?.closest('.result')) return
  if (event.key === 'Escape') {
    query.value = ''
    input.value?.focus()
  }
  if (event.key === 'Enter' && event.target === input.value && !pending.value) {
    if (!status.value) void choose()
    else void open(selected.value)
  }
  if (hits.value.length && ['ArrowDown', 'ArrowUp'].includes(event.key)) {
    event.preventDefault()
    selected.value = Math.max(0, Math.min(hits.value.length - 1, selected.value + (event.key === 'ArrowDown' ? 1 : -1)))
    input.value?.focus()
    void nextTick(() => document.querySelector('.current')?.scrollIntoView({ block: 'nearest' }))
  }
}

onMounted(() => {
  input.value?.focus()
  if (!navigator.platform.includes('Mac')) shortcut.value = 'Ctrl F'
  window.addEventListener('keydown', keyboard)
  requestAnimationFrame(() => requestAnimationFrame(async () => {
    if (window.__TAURI__) startup.value = await backend.ready()
  }))
})
onUnmounted(() => window.removeEventListener('keydown', keyboard))
</script>

<template>
  <main>
    <header>
      <div class="brand"><img :src="icon" width="34" height="34" alt="" /><h1>{{ appName }}</h1></div>
      <div class="searchbox">
        <svg viewBox="0 0 24 24"><circle cx="10" cy="10" r="7"/><path d="m15 15 6 6"/></svg>
        <input ref="input" v-model="query" placeholder="搜索 PDF 正文" aria-label="搜索 PDF 正文"
          spellcheck="false" autocomplete="off" @compositionstart="composing = true" @compositionend="composing = false" />
        <button v-if="query" class="clear" aria-label="清空搜索" @click="query = ''; input?.focus()">×</button>
        <kbd v-else>{{ shortcut }}</kbd>
      </div>
      <nav aria-label="搜索选项">
        <label><input v-model="options.regex" type="checkbox" />正则表达式</label>
        <label><input v-model="options.word" type="checkbox" />全词</label>
        <label><input v-model="options.caseSensitive" type="checkbox" />区分大小写</label>
        <button v-if="status" class="folder" :disabled="busy" :title="status.folder + ' · 切换文件夹'" @click="choose">
          <svg viewBox="0 0 24 24"><path d="M3 6a2 2 0 0 1 2-2h5l3 3h6a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z"/></svg>
          <span>{{ status.folder }}</span><svg viewBox="0 0 24 24"><path d="m6 9 6 6 6-6"/></svg>
        </button>
      </nav>
    </header>

    <aside v-if="notice" role="alert">{{ notice }}<button @click="notice = ''">知道了</button></aside>
    <aside v-if="busy && status" role="status">正在建立新索引，当前仍在搜索上一个文件夹。</aside>
    <section v-if="hits.length" class="results" aria-label="搜索结果">
      <div class="summary" role="status">
        找到 {{ hits.length }} 份 PDF <span v-if="elapsed != null">用时 {{ elapsed }} 毫秒</span>
        <span>按匹配度排序</span>
      </div>
      <div class="scroll">
        <button v-for="(hit, i) of hits" :key="hit.fileId" class="result" :class="{ current: selected === i }"
          :aria-current="selected === i" @click="open(i)" @focus="selected = i">
          <svg class="pdf" viewBox="0 0 32 38"><path d="M5 1h14l10 10v23a3 3 0 0 1-3 3H5a3 3 0 0 1-3-3V4a3 3 0 0 1 3-3Z"/><path d="M19 1v11h10"/><text x="5" y="28">PDF</text></svg>
          <div class="details"><strong>{{ hit.name }}</strong><span :title="hit.dir">{{ hit.dir }}</span></div>
          <div class="details meta"><span>{{ sizeLabel(hit.size) }}</span><span>{{ date.format(hit.mtime) }}</span></div>
          <div class="details rank" title="本次得分除以最高得分，只能在本次搜索中比较">
            <strong>{{ percent(hit.score, hits[0].score) }}%</strong>
            <span>{{ hit.offline ? '文件已离线' : '命中 ' + hit.count + ' 次' }}</span>
          </div>
        </button>
      </div>
    </section>
    <section v-else class="empty" role="status">
      <template v-if="busy && !status">
        <progress aria-label="正在建立索引" /><h2>正在建立索引</h2><p>可以先输入关键词，建好后会自动搜索。</p>
      </template>
      <template v-else-if="!status">
        <img :src="folder" alt="" width="215" height="127" />
        <h2>从一个文件夹开始</h2>
        <p>兔搜会在本机为其中的 PDF 建立索引，退出后清除。</p>
        <button class="primary" @click="choose">选择文件夹</button>
      </template>
      <template v-else-if="!status.indexed">
        <h2>{{ status.failed.length ? '没有可检索的 PDF' : '文件夹里没有 PDF' }}</h2>
        <p>{{ status.failed.length ? '点击底部的未索引数量，查看每份文件的失败原因。' : '请换一个包含 PDF 的文件夹。' }}</p>
        <button class="primary" :disabled="busy" @click="choose">重新选择</button>
      </template>
      <template v-else-if="problem"><h2>请修改搜索条件</h2><p>{{ problem }}</p></template>
      <template v-else-if="pending"><p>正在搜索…</p></template>
      <template v-else-if="query.trim()"><h2>没有找到匹配的 PDF</h2><p>试试缩短关键词，或取消搜索选项。</p></template>
      <template v-else>
        <img :src="folder" alt="" width="168" height="99" />
        <h2>可以搜索 {{ status.indexed }} 份 PDF 了</h2>
        <p>用空格分隔多个关键词，或用双引号搜索短语。</p>
      </template>
    </section>
    <footer>
      <span>已索引 {{ status?.indexed ?? 0 }}</span>
      <button :disabled="!status?.failed.length" @click="failures?.showModal()">未索引 {{ status?.failed.length ?? 0 }}</button>
      <span v-if="status?.partial">部分索引 {{ status.partial }}</span>
      <span class="local"><i></i>仅本机</span>
      <span v-if="startup != null" title="从主程序入口到搜索框首次可输入">启动 {{ startup }} ms</span>
    </footer>
  </main>
  <dialog ref="dialog">
    <form @submit.prevent="build(path)">
      <h2>输入文件夹路径</h2>
      <input v-model="path" aria-label="文件夹完整路径" placeholder="本机文件夹的完整路径" autofocus required />
      <div><button type="button" @click="dialog?.close()">取消</button><button class="primary">建立索引</button></div>
    </form>
  </dialog>
  <dialog ref="failures">
    <h2>未索引的 PDF</h2>
    <ul><li v-for="[id, code] in status?.failed" :key="id">编号 {{ id }}　{{ failureText[code] ?? '解析失败' }}</li></ul>
    <button class="primary" @click="failures?.close()">关闭</button>
  </dialog>
</template>
