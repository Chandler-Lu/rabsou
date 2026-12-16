<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref } from 'vue'
import icon from '../src-tauri/icons/icon.svg'
import folder from './folder.svg'
import { appName, regexHelp } from './messages'
import { backend, failureText, percent, sizeLabel, type Folder, type SortKey } from './backend'
import { useSearch } from './search'
import { useResultWindow } from './resultWindow'
import SnippetText from './SnippetText.vue'
import './style.css'

const {
  status, query, composing, options, hits, elapsed, problem, pending, selected,
  order, sorting, reorder, bestScore, crossLine, verified, candidates, snippets, loadVisible,
} = useSearch()
const { viewport, windowRows, measure, reveal, rowHeight } = useResultWindow(hits, selected, loadVisible)
const progress = computed(() => candidates.value == null ? '正在搜索…' : `已核对 ${verified.value} / ${candidates.value}`)

async function changeOrder(sort: SortKey, desc: boolean) {
  await reorder({ sort, desc })
  await nextTick()
  reveal()
}

function selectSort(event: Event) {
  const select = event.target as HTMLSelectElement
  const next = select.value as SortKey
  select.value = order.value.sort
  void changeOrder(next, order.value.desc)
}

const prompt = computed(() => {
  if (options.regex) return options.nameOnly ? '用正则表达式搜索文件名' : '用正则表达式搜索文件名和正文'
  return options.nameOnly ? '搜索文件名，例如 *.docx' : '搜索文件名和正文'
})
const startup = ref<number>()
const input = ref<HTMLInputElement>()
const dialog = ref<HTMLDialogElement>()
const failures = ref<HTMLDialogElement>()
const folders = ref<HTMLDialogElement>()
const editing = ref<Folder>()
const rules = ref('')
const removing = ref(false)
const folderError = ref('')
const adding = ref<number>()
const stopped = ref(false)
const busy = ref(false)
const path = ref('')
const notice = ref('')
const shortcut = ref('⌘ F')
const date = new Intl.DateTimeFormat('zh-CN', { dateStyle: 'medium' })

function retryRegex(pattern: string) {
  query.value = pattern
  input.value?.focus()
}

function formatBadge(ext: string) {
  const labels: Record<string, string> = { docx: 'DOC', xlsx: 'XLS', pptx: 'PPT', markdown: 'MD' }
  return labels[ext] ?? (ext && ext.length <= 3 ? ext.toUpperCase() : 'TXT')
}

async function build(directory: string) {
  if (!directory || busy.value) return
  dialog.value?.close()
  busy.value = true
  notice.value = ''
  try {
    const id = await backend.build(directory)
    if (status.value?.roots.some(root => root.id === id)) {
      notice.value = '这个文件夹已在索引中'
    } else if (!stopped.value) {
      adding.value = id
    }
    input.value?.focus()
  } catch (error) {
    notice.value = typeof error === 'string' ? error : '无法建立索引，请检查文件夹权限'
  } finally {
    path.value = ''
    busy.value = adding.value != null
  }
}

async function monitor() {
  stopped.value = false
  notice.value = ''
  function fail(message: string) {
    stopped.value = true
    notice.value = message
    adding.value = undefined
    busy.value = false
  }
  try {
    await backend.monitor(message => {
      if (message.event === 'failed') return fail(message.data)
      const next = message.data
      status.value = next.roots.length ? next : undefined
      if (next.roots.some(root => root.id === adding.value)) {
        adding.value = undefined
        busy.value = false
      }
    })
  } catch {
    fail('无法启动索引进程，请检查应用数据目录权限')
  }
}

function edit(folder?: Folder) {
  editing.value = folder
  removing.value = false
  rules.value = folder?.excludes.join('\n') ?? ''
  folderError.value = ''
}

async function saveFolder() {
  if (!editing.value) return
  try {
    const id = editing.value.id
    if (removing.value) await backend.remove(id)
    else await backend.exclude(id, rules.value.split('\n').map(line => line.trim()).filter(Boolean))
    folders.value?.close()
  } catch (error) {
    folderError.value = typeof error === 'string' ? error : '保存失败，请重试'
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
  if (event.isComposing || composing.value || dialog.value?.open || failures.value?.open || folders.value?.open) return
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
    reveal()
  }
}

onMounted(() => {
  input.value?.focus()
  if (!navigator.platform.includes('Mac')) shortcut.value = 'Ctrl F'
  window.addEventListener('keydown', keyboard)
  requestAnimationFrame(() => requestAnimationFrame(async () => {
    if (window.__TAURI__) {
      startup.value = await backend.ready()
      await monitor()
    }
  }))
})
onUnmounted(() => window.removeEventListener('keydown', keyboard))
</script>

<template>
  <main>
    <header>
      <img :src="icon" width="34" height="34" :alt="appName" />
      <div class="searchbox">
        <svg viewBox="0 0 24 24"><circle cx="10" cy="10" r="7"/><path d="m15 15 6 6"/></svg>
        <input ref="input" v-model="query" :placeholder="prompt" :aria-label="prompt"
          spellcheck="false" autocomplete="off" @compositionstart="composing = true" @compositionend="composing = false" />
        <button v-if="query" class="clear" aria-label="清空搜索" @click="query = ''; input?.focus()">×</button>
        <kbd v-else>{{ shortcut }}</kbd>
      </div>
      <nav aria-label="搜索选项">
        <label :title="regexHelp.hint"><input v-model="options.regex" type="checkbox" />正则表达式</label>
        <label><input v-model="options.word" type="checkbox" />全词</label>
        <label><input v-model="options.caseSensitive" type="checkbox" />区分大小写</label>
        <label title="只搜索文件名和扩展名，关闭正则后可用 * 和 ?"><input v-model="options.nameOnly" type="checkbox" />仅文件名</label>
        <button v-if="status" class="folder" :disabled="busy" title="管理索引文件夹" @click="edit(); folders?.showModal()">
          <svg viewBox="0 0 24 24"><path d="M3 6a2 2 0 0 1 2-2h5l3 3h6a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z"/></svg>
          <span>{{ status.folder }}</span><svg viewBox="0 0 24 24"><path d="m6 9 6 6 6-6"/></svg>
        </button>
      </nav>
    </header>

    <aside v-if="notice" role="alert">{{ notice }}<button v-if="stopped" @click="monitor">重试</button><button v-else @click="notice = ''">知道了</button></aside>
    <aside v-if="busy && status" role="status">正在添加文件夹，索引未完成，结果可能不全。</aside>
    <aside v-if="status?.offline" role="status">{{ status.offline }} 个文件夹暂时无法读取，仍可检索上次保存的内容。</aside>
    <section v-if="hits.length" class="results" aria-label="搜索结果">
      <div class="summary" role="status">
        找到 {{ hits.length }} 个文件 <span v-if="pending">{{ progress }}</span>
        <span v-else-if="elapsed != null">用时 {{ elapsed }} 毫秒</span>
        <span v-if="problem" role="alert">{{ problem }}</span>
        <div class="ordering">
          <select :value="order.sort" aria-label="排序方式" :disabled="pending || sorting || composing" @change="selectSort">
            <option value="default">默认排序</option>
            <option value="score">匹配度</option>
            <option value="size">文件大小</option>
            <option value="mtime">修改时间</option>
            <option value="type">文件类型</option>
          </select>
          <button :disabled="pending || sorting || composing" :aria-label="order.desc ? '切换为升序' : '切换为降序'"
            @click="changeOrder(order.sort, !order.desc)">
            <svg viewBox="0 0 16 16" aria-hidden="true" :class="{ ascending: !order.desc }">
              <path d="M3 3h10M3 8h7M3 13h4"/>
            </svg>
            {{ order.desc ? '降序' : '升序' }}
          </button>
        </div>
      </div>
      <div ref="viewport" class="scroll" :style="{ '--row-height': rowHeight + 'px' }" @scroll.passive="measure">
        <div aria-hidden="true" :style="{ height: windowRows.before + 'px' }"></div>
        <button v-for="(hit, i) of windowRows.items" :key="hit.fileId" class="result"
          :class="{ current: selected === windowRows.start + i }" :aria-current="selected === windowRows.start + i"
          @click="open(windowRows.start + i)" @focus="selected = windowRows.start + i">
          <svg class="file-icon" :class="hit.ext" aria-hidden="true" viewBox="0 0 32 38"><path d="M5 1h14l10 10v23a3 3 0 0 1-3 3H5a3 3 0 0 1-3-3V4a3 3 0 0 1 3-3Z"/><path d="M19 1v11h10"/><text x="15.5" y="28" text-anchor="middle">{{ formatBadge(hit.ext) }}</text></svg>
          <div class="details">
            <div class="filename">
              <strong><SnippetText v-if="!hit.count && snippets.has(hit.fileId)" :item="snippets.get(hit.fileId)!" /><template v-else>{{ hit.name }}</template></strong>
              <span v-if="hit.nameHit">文件名命中</span>
            </div>
            <span class="snippet" v-if="hit.count && snippets.has(hit.fileId)"><SnippetText :item="snippets.get(hit.fileId)!" /></span>
            <span :title="hit.dir">{{ hit.dir }}</span>
          </div>
          <div class="details meta"><span>{{ sizeLabel(hit.size) }}</span><span>{{ date.format(hit.mtime) }}</span></div>
          <div class="details rank" title="本次得分除以最高得分，只能在本次搜索中比较">
            <strong v-if="!pending">{{ percent(hit.score, bestScore) }}%</strong>
            <strong v-else>核对中</strong>
            <span>{{ hit.offline ? '文件已离线' : hit.count ? '正文 ' + hit.count + ' 次' : hit.ext.toUpperCase() }}</span>
          </div>
        </button>
        <div aria-hidden="true" :style="{ height: windowRows.after + 'px' }"></div>
      </div>
    </section>
    <section v-else class="empty" role="status">
      <template v-if="busy && !status">
        <progress aria-label="正在建立索引" /><h2>正在建立索引</h2><p>可以先输入关键词，建好后会自动搜索。</p>
      </template>
      <template v-else-if="!status">
        <img :src="folder" alt="" width="215" height="127" />
        <h2>从一个文件夹开始</h2>
        <p>支持 PDF、DOCX、XLSX、PPTX、文本和代码。索引保存在本机。</p>
        <button class="primary" @click="choose">选择文件夹</button>
      </template>
      <template v-else-if="!status.indexed && (!status.failed.length || !query)">
        <h2>{{ status.failed.length ? '正文暂时无法检索' : '文件夹里没有支持的文件' }}</h2>
        <p>{{ status.failed.length ? '仍可搜索文件名。点击底部的未索引数量，查看失败原因。' : '可以放入文档、文本或代码，或再添加一个文件夹。' }}</p>
        <button class="primary" :disabled="busy" @click="choose">添加文件夹</button>
      </template>
      <template v-else-if="problem"><h2>请修改搜索条件</h2><p>{{ problem }}</p></template>
      <template v-else-if="pending"><p>{{ progress }}</p></template>
      <template v-else-if="options.regex ? query : query.trim()">
        <h2>没有找到匹配的文件</h2>
        <template v-if="crossLine">
          <p>{{ regexHelp.sameLine }}</p>
          <div class="retry">
            <button class="primary" @click="retryRegex(crossLine.ordered)">{{ regexHelp.ordered }}</button>
            <button v-if="crossLine.either" class="secondary" @click="retryRegex(crossLine.either)">{{ regexHelp.either }}</button>
          </div>
        </template>
        <p v-else-if="options.regex && !options.nameOnly">{{ regexHelp.noMatch }}</p>
        <p v-else>试试缩短关键词，或取消搜索选项。</p>
      </template>
      <template v-else>
        <img :src="folder" alt="" width="168" height="99" />
        <h2>可以搜索 {{ status.indexed }} 个文件了</h2>
        <p v-if="options.regex">整个输入作为一条正则表达式，不能匹配空内容。</p>
        <p v-else-if="options.nameOnly">用 * 匹配任意多个字符，用 ? 匹配一个字符。例如 预算?.xlsx</p>
        <p v-else>空格表示同时包含，OR 表示任选其一，减号排除关键词。用双引号搜索短语。</p>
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
  <dialog ref="folders" class="folders">
    <template v-if="!editing">
      <h2>索引文件夹</h2>
      <ul><li v-for="root in status?.roots" :key="root.id">
        <button class="entry" @click="edit(root)"><strong>{{ root.label }}</strong><span>排除规则与移除 ›</span></button>
      </li></ul>
      <div class="actions"><button @click="folders?.close()">完成</button>
        <button class="primary" @click="folders?.close(); choose()">添加文件夹</button></div>
    </template>
    <template v-else>
      <h2>{{ editing.label }}</h2>
      <p v-if="removing">移除后将清理这个文件夹的索引，原文件会保留。</p>
      <template v-else>
        <label for="rules">排除规则，每行一条</label>
        <textarea id="rules" v-model="rules" rows="5" placeholder="草稿/**&#10;*.tmp.pdf" spellcheck="false"></textarea>
        <p>可填写文件名或相对路径。* 匹配一层，** 匹配多层。</p>
      </template>
      <p v-if="folderError" role="alert">{{ folderError }}</p>
      <div class="actions">
        <button v-if="!removing" class="remove" @click="removing = true">移除文件夹</button>
        <button @click="edit()">返回</button>
        <button class="primary" @click="saveFolder">{{ removing ? '确认移除' : '保存' }}</button>
      </div>
    </template>
  </dialog>
  <dialog ref="failures">
    <h2>未索引的文件</h2>
    <ul><li v-for="[id, code] in status?.failed" :key="id">编号 {{ id }}　{{ failureText[code] ?? '解析失败' }}</li></ul>
    <button class="primary" @click="failures?.close()">关闭</button>
  </dialog>
</template>
