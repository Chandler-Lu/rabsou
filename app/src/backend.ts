// SPDX-License-Identifier: AGPL-3.0-only
import { reactive, ref } from 'vue'
import type { Appearance } from './appearance'
import { folderText, searchText as t, type Language, type Locale } from './messages'

export type Folder = {
  sample?: boolean
  unreadable?: number
  archives?: boolean
  embedded?: boolean
  images?: number, scans?: number
  kind?: 'internal' | 'removable' | 'network'
  id: number, label: string, path: string, excludes: string[], shared: boolean, offline: boolean
}
export type Project = { id: number, name: string, roots: number[], missing?: { path: string }[] }
export type ProjectEdit =
  | { action: 'save', id: number | null, name: string, paths: string[] }
  | { action: 'select' | 'delete', id: number }
  | { action: 'resolve', project: number, path: string, replacement: string | null }
  | { action: 'detach', project: number, root: number }
export type HttpStatus = { enabled: boolean, port: number, token?: string }
export type McpSettings = { projectIds: number[], command: string | null }
export type LoginStatus = 'disabled' | 'enabled' | 'approval'
export type ReleaseCheck = { status: 'available', tag: string } | { status: 'current' | 'unpublished' }
export const searchPreferences = reactive({
  history: true, approximate: false, synonyms: false, nearDefault: 10, facets: true,
})
export type Formats = {
  rules: Record<string, string>
  builtins: Record<string, string[]>
  unknown: { ext: string, count: number }[]
}
export type Diagnosis = { limit?: string | null, id: number, code: string, fileId: number | null, rootId: number | null,
  rule: string | null, suggestion: SearchSpec | null, report: { legacyIndex?: boolean, steps: string[], flags: string[], models?: Pick<LocalModel, 'kind' | 'source' | 'state'>[] | null } }
export type DuplicateGroup = { savings: number, copies: { fileId: number, path: string, size: number, mtime: number }[] }
export type SynonymGroup = { terms: string[], enabled: boolean, note: string | null }
export type HistoryRecord = {
  id: number, spec: SearchSpec, projectId: number, name: string | null,
  lastUsed: number, useCount: number, lastTotal: number | null
}
export type GuideState = { step: 1 | 2 | 3 | 4, finished: boolean }
export type Settings = Appearance & {
  guide?: GuideState
  lastVersion?: string
  answers: { verify: boolean }
  search: typeof searchPreferences
  language: Language
  background: boolean, shortcut: string, trayStyle: 'color' | 'monochrome', hideDock: boolean, systemProxy: boolean,
  disableUpdateChecks: boolean, autoUpdateChecks: boolean, silentStart: boolean, hideDeepPrompt?: boolean, warning?: string
}
export type BackupPreview = {
  platform: 'macos' | 'windows', samePlatform: boolean, keys: number, global: Mode,
  trusted: string[], endpoints: string[], image: ImageSpec['image'], embedded: ImageSpec['image'] | null, pdf: Privacy['policy']['pdf'], projects: [string, string[]][]
}
export type ModelKind = 'ocr' | 'embedding'
export type ModelSource = 'builtin' | 'imported' | 'path'

export type LocalModel = {
  id: string                    // 内置如 'bge-small-zh-v1.5'；导入或自定义为 'custom-<摘要前 12 位>'
  kind: ModelKind
  name: string
  source: ModelSource
  state: 'missing' | 'downloading' | 'ready' | 'incomplete' | 'changed' | 'unreachable'
  received: number
  total: number
  assets: { name: string, size: number }[]
  reason: string | null
  preset: EmbeddingOptions | null
  checked: boolean              // false 表示未经兔搜校验（导入或自定义路径）
}

export type EmbeddingOptions = {
  pooling: 'cls' | 'mean' | 'sentence'
  queryPrefix: string
  passagePrefix: string
  maxTokens: number             // 默认 512，最多 1024
}

export type CustomModel =
  | { kind: 'embedding', name: string, model: string, tokenizer: string, copy: boolean, options: EmbeddingOptions }
  | { kind: 'ocr', name: string, det: string, rec: string, dict: string, copy: boolean }

export type Models = { ocr: string, embedding: string | null, models: LocalModel[] }
export type ModelProgress = { name: string, done: number, total: number }
export type Mode = 'off' | 'manual' | 'auto'
export type NaturalPlan = {
  probe?: string
  text: string, exts: string[], mtimeFrom: string | null, mtimeTo: string | null, nameOnly: boolean
}
export type ApiKind = 'chat' | 'embedding' | 'vision' | 'embedded'
export type ImageSlot = 'image' | 'embedded'
export type ImageSpec = ApiSpec & { image: 'local' | 'baidu' | 'tencent' | 'deepseek' | 'ocrspace' | 'http' | 'vision' }
export type KeySlot = 'chat' | 'embedding' | ImageSlot | 'pdf'
export type ApiSpec = { model: string, endpoint: string }
export type ApiCheck = { elapsedMs: number, dimensions: number | null }
export type VectorUsage = { model: string, bytes: number, parts: number }
export type VectorProgress = { model: string, rate: number | null, seconds: number | null, root: number, done: number, total: number, parts: number, stopped: boolean }
export type VectorAction = 'enable' | 'pause' | 'resume' | 'disable'
export type Privacy = {
  embeddingId?: string | null
  localEmbedding?: { name: string, key: string, ready: boolean } | null
  policy: ImageSpec & { chat: ApiSpec, embedding: ApiSpec, global: Mode, trusted: string[], embedded: ImageSpec | null,
    pdf: 'local' | 'pages' | 'deepseek' | 'ocrspace' | 'mineru' | 'uniparser', pdfEndpoint?: string }
  roots: { id: number, identity: string, mode: Mode | null, vectors?: { model: string, paused: boolean } | null }[]
  bypass: boolean
}
type Purpose = 'query' | 'pdf' | 'ocr' | 'chat' | 'embedding'
export type Outbound = {
  batchFiles?: number,
  requestId: number, verify?: boolean, probe?: boolean, endpoint: string, purpose: Purpose, closed: boolean
  files: { name: string, pages: number[], text: string | null }[]
}
export type Log = {
  task?: string | null
  id: number, at: number, endpoint: string, purpose: Purpose, mode: Mode, ok: boolean
  files: { path: string, kind?: 'new' | 'quote' | 'repeat', turn?: number, pages: number, chars: number }[], chars: number
}
export type CatalogItem = {
  id: number, name: string, relative: string, root: number, failure: string | null, limit?: string | null, partial: boolean, offline: boolean
}
export type Counts = [number, number, number][]
export type HealthItem = 'database' | 'index' | 'changes' | 'orphans' | 'cache' | 'stuck' | 'temporary' | 'vacuum'
export type HealthReport = {
  findings: { item: HealthItem, status: 'normal' | 'repair' | 'cleanup' | 'skipped', count: number, bytes: number, seconds: number, reread: boolean }[]
  broken: ('main' | 'user' | 'vectors')[], backup: boolean, changes: [number, number, number, number], vacuumSpace: number
}

type Update = { event: 'recognition', data: [number, number, number | null, boolean] } | { event: 'health', data: boolean } | { event: 'upgrade', data: [number, number] } | { event: 'spaceneeded', data: number } | { event: 'current', data: [number, string][] } | { event: 'vectors', data: VectorProgress } | { event: 'warning', data: string } | { event: 'model', data: boolean } | { event: 'progress', data: Counts } | { event: 'paused', data: boolean } | { event: 'ready', data: Status } | { event: 'failed', data: string }

export type Status = {
  roots: Folder[]
  offline: number
  projectId: number | null
  projects: Project[]
  indexing: boolean
  generation: number
  indexed: number
  partial: number
  failed: [number, string][]
}

export type Container = { fileId: number, name: string, dir: string }

export type Hit = {
  container: Container | null
  memberDir: string
  previewExt?: string
  approx?: boolean
  pinyin?: boolean
  fileId: number
  name: string
  ext: string
  dir: string
  size: number
  mtime: number
  count: number
  nameHit: boolean
  recognizing?: boolean
  offline: boolean
  score: number
}

export type SortKey = 'default' | 'score' | 'size' | 'mtime' | 'type'
export type SortOrder = { sort: SortKey, desc: boolean }

export type FolderScope = { rootId: number, prefix: string }
export type Bucket = { key: string, label: string, count: number, children?: Bucket[] }
export type Facets = { types: Bucket[], folders: Bucket[], years: Bucket[], approx: number }
export type FileFilter = {
  folders: FolderScope[]
  rootIds: number[]
  exts: string[]
  mtimeFrom?: number
  mtimeTo?: number
  sizeMin?: number
  sizeMax?: number
}

export type Outline = { name: string, chars: number, sections: { label: string, first: number, end: number, chars: number }[] }
export type DocumentRequest = { id: number, generation: number, queryId: number, question: string, files: { fileId: number, first: number, end: number }[] }
type DocumentProgress = { done: number, total: number, verifying: boolean }
export type Verdict = 'supported' | 'partial' | 'unsupported'
export type CheckedSentence = { group?: 'same' | 'different' | 'only_a' | 'only_b', start: number, end: number, ids: string[], verdict: Verdict, reason: string | null }
export type EvidenceOrigin = 'answer' | 'preview' | 'compare'
export type Evidence = {
  id: number, fileId: number, name: string, relPath: string, location: string, quote: string, note: string | null,
  origin: EvidenceOrigin | 'table', question: string | null, created: number, stale: boolean
}
export type Selection = { fileId: number, start: number, end?: number, quote?: string }
export type EvidenceOutput = { format: 'md', body: string } | { format: 'docx', body: { style: string, text: string }[] }
export type Reference = { offset?: number, id: string, quotes: string[], repeat: boolean, fileId: number, name: string, location: string, body: string, before: string, after: string }
export type Answer = { conversation: number, turn: number, question: string, standalone: string | null, verified: 'done' | 'skipped' | 'failed', sentences: CheckedSentence[], text: string, sources: Reference[], blocked: number, blockedFiles?: number, semantic: boolean, warning?: string | null }
export type AnswerRequest = {
  conversation?: number, regenerate?: boolean,
  id: number, generation: number, queryId?: number, question: string, text: string, nameOnly: boolean, filter: FileFilter
}
type AnswerEvent = { event: 'rewriting' | 'embedding' | 'answering' | 'verifying' } | { event: 'delta', data: string }

export type SearchSpec = {
  hideSimilar?: boolean
  filter: FileFilter
  within: SearchSpec[]
  approximate: boolean
  synonyms: boolean
  text: string
  regex: boolean
  word: boolean
  caseSensitive: boolean
  nameOnly: boolean
}

export type SearchRequest = SortOrder & SearchSpec & { queryId: number, adhoc?: number }
export type Temporary = { session: number, files: number, skipped: number, status: Status }
export type ParseProgress = { processed: number, failed: number, unrecognized: number, limited: boolean, finished: boolean }

export type Snippet = { fileId: number, text: string, marks: [number, number][] }

export type Location = {
  start: number, end: number, label: string, page?: number, heading?: number
  kind: 'line' | 'page' | 'cell' | 'notes' | 'paragraph' | 'slide' | 'text' | 'embedded'
}
export type Preview = {
  text: string, offset: number, more: boolean, partial: boolean, lowConfidence?: number[]
  marks: [number, number][], ordinals: number[], locs: Location[]
}
export type PageMark = { ordinal: number, x: number, y: number, w: number, h: number }
export type PreviewRequest = { around?: number, direction?: 'before' | 'after', hitIndex?: number }

export type SearchEvent =
  | { event: 'approx', data: { hits: Hit[] } }
  | { event: 'approxDone', data: { total: number, order: number[], scores: number[] } }
  | { event: 'facets', data: Facets }
  | { event: 'started', data: { candidates: number, limited?: boolean, ranking?: boolean } }
  | { event: 'ranked', data: { order: number[], scores: number[], verified: number, total?: number | null } }
  | { event: 'counting', data: { verified: number, candidates: number, matched: number } }
  | { event: 'batch', data: { hits: Hit[], verified: number } }
  | { event: 'done', data: { total: number, elapsedMs: number, order: number[], scores: number[] } }
  | { event: 'failed', data: { code: string, message: string } }

interface Channel<T> {
  onmessage: (event: T) => void
}

declare global {
  interface Window {
    __TAURI__?: {
      core: {
        invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>
        Channel: new <T>() => Channel<T>
      }
    }
  }
}

function core() {
  if (!window.__TAURI__) throw new Error(t.desktop)
  return window.__TAURI__.core
}

export const evidenceRevision = ref(0)
async function evidenceChange<T>(operation: Promise<T>) {
  const result = await operation
  evidenceRevision.value++
  return result
}

export const backend = {
  checkIndex: () => core().invoke<HealthReport>('check_start'),
  stopCheck: () => core().invoke<void>('check_stop'),
  saveCheck: () => core().invoke<boolean>('check_export'),
  repairIndex: (selected: HealthItem[], confirmMain: boolean) => core().invoke<void>('check_repair', { plan: { selected, confirmMain } }),
  adhocOpen(path: string, receive: (data: ParseProgress) => void) {
    const onEvent = new (core().Channel)<ParseProgress>()
    onEvent.onmessage = receive
    return core().invoke<Temporary>('adhoc_open', { path, onEvent })
  },
  adhocClose: (session: number) => core().invoke<void>('adhoc_close', { session }),
  openProjectPage: (url: string) => core().invoke<void>('open_project_page', { url }),
  checkUpdate: () => core().invoke<ReleaseCheck>('check_update'),
  openModelPage: (kind: ModelKind, id: string) => core().invoke<void>('open_model_page', { kind, id }),
  models: () => core().invoke<Models>('local_models'),
  setModel: (kind: ModelKind, id: string | null) => core().invoke<Models>('set_local_model', { kind, id }),
  stopModel: () => core().invoke<void>('stop_download'),
  chooseModelFile: () => core().invoke<string | null>('choose_model_file'),
  addModel: (model: CustomModel) => core().invoke<Models>('add_custom_model', { model }),
  removeModel: (kind: ModelKind, id: string) => core().invoke<Models>('remove_model', { kind, id }),
  downloadModel(kind: ModelKind, id: string, progress: Channel<ModelProgress>['onmessage']) {
    const onEvent = new (core().Channel)<ModelProgress>()
    onEvent.onmessage = progress
    return core().invoke<Models>('download_model', { kind, id, onEvent })
  },
  setApiKey: (kind: 'chat' | 'embedding', spec: ApiSpec, key: string | null) =>
    core().invoke<void>('set_api_key', { kind, spec, key }),
  vectorStorage: () => core().invoke<VectorUsage[]>('vector_storage'),
  clearVectors: (model: string) => core().invoke<void>('clear_vectors', { model }),
  setVectors: (identity: string, model: string, action: VectorAction) =>
    core().invoke<Privacy>('set_embedding', { identity, model, action }),
  ask(req: AnswerRequest, receive: Channel<AnswerEvent>['onmessage']) {
    const onEvent = new (core().Channel)<AnswerEvent>()
    onEvent.onmessage = receive
    return core().invoke<Answer>('ask', { req, onEvent })
  },
  outline: (queryId: number, fileId: number) => core().invoke<Outline>('document_outline', { queryId, fileId }),
  summarize(req: DocumentRequest, receive: (progress: DocumentProgress) => void) {
    const onProgress = new (core().Channel)<DocumentProgress>()
    onProgress.onmessage = receive
    return core().invoke<Answer>(req.files.length === 2 ? 'compare_files' : 'summarize_file', { req, onProgress })
  },
  evidenceAdd: (generation: number, selections: Selection[], origin: EvidenceOrigin, question?: string) =>
    evidenceChange(core().invoke<void>('evidence_add', { generation, selections, origin, question })),
  evidenceList: (generation: number) => core().invoke<Evidence[]>('evidence_list', { generation }),
  evidenceContext: (generation: number, id: number) => core().invoke<string[]>('evidence_context', { generation, id }),
  evidenceUpdate: (generation: number, id: number, note?: string, order?: number[]) =>
    core().invoke<void>('evidence_update', { generation, id, note, order }),
  evidenceDelete: (generation: number, id: number) => evidenceChange(core().invoke<void>('evidence_delete', { generation, id })),
  evidenceClear: (generation: number, ids: number[]) => evidenceChange(core().invoke<boolean>('evidence_clear', { generation, ids })),
  evidenceExport: (generation: number, output: EvidenceOutput) => core().invoke<boolean>('evidence_export', { generation, output }),
  closeConversation: (conversation: number) => core().invoke<void>('close_conversation', { conversation }),
  stopAnswer: (id: number) => core().invoke<void>('stop_answer', { id }),
  interpret: (question: string, today: string, smart = false) =>
    core().invoke<NaturalPlan>('interpret_query', smart ? { question, today, smart } : { question, today }),
  expandTerm: (queryId: number) => core().invoke<string[]>('expand_term', { queryId }),
  credentialSaved: (slot: KeySlot, policy: Privacy['policy']) =>
    core().invoke<boolean>('credential_saved', { slot, policy }),
  listModels: (kind: ApiKind, endpoint: string, global: Mode, key: string | null) =>
    core().invoke<string[]>('list_models', { request: { kind, endpoint, global, key } }),
  testApi: (kind: ApiKind) => core().invoke<ApiCheck>('test_endpoint', { kind }),
  privacy: () => core().invoke<Privacy>('get_egress'),
  credential: (policy: Privacy['policy'], slot: ImageSlot | 'pdf', value: { key: string, secret: string } | null) =>
    core().invoke<void>('set_credential', { policy, slot, value }),
  savePrivacy: (edit: Privacy) => core().invoke<Privacy>('set_egress', { edit }),
  history: (before?: number) => core().invoke<Log[]>('list_egress_log', { before }),
  confirm: (requestId: number, allow: boolean) => core().invoke<boolean>('confirm_egress', { requestId, allow }),
  approvals(receive: Channel<Outbound>['onmessage']) {
    const onEvent = new (core().Channel)<Outbound>()
    onEvent.onmessage = receive
    return core().invoke<void>('watch_egress', { onEvent })
  },
  exportSettings: (password: string, includeProjects: boolean, includeKeys: boolean, includeLibrary = true) =>
    core().invoke<number | null>('export_settings', { password, includeProjects, includeKeys, includeLibrary }),
  selectBackup: () => core().invoke<boolean>('select_backup'),
  previewBackup: (password: string) => core().invoke<BackupPreview>('preview_backup', { password }),
  importSettings: (includeProjects: boolean) =>
    core().invoke<{ missing: number, restart: boolean }>('import_settings', { includeProjects }),
  cancelBackup: () => core().invoke<void>('cancel_backup'),
  systemLanguage: (language: Locale) => core().invoke<void>('set_system_language', { language }),
  diagnose: (generation: number, spec: SearchSpec, path?: string) =>
    core().invoke<Diagnosis | null>('diagnose', { generation, spec, path }),
  extracted: (generation: number, fileId: number, offset: number) =>
    core().invoke<[string, number | null]>('extracted_text', { generation, fileId, offset }),
  diagnosisSave: (id: number) => core().invoke<string | null>('diagnosis_save', { id }),
  duplicateGroups: (generation: number, scope: 'project' | 'results', queryId?: number) =>
    core().invoke<DuplicateGroup[]>('duplicate_groups', { generation, scope, queryId }),
  exportResults(queryId: number, format: 'csv' | 'xlsx', progress: (p: { done: number, total: number }) => void) {
    const onProgress = new (core().Channel)<{ done: number, total: number }>()
    onProgress.onmessage = progress
    return core().invoke<{ path: string, rows: number } | null>('export_results', { queryId, format, onProgress })
  },
  cancelExport: () => core().invoke<void>('cancel_export'),
  synonymsList: () => core().invoke<SynonymGroup[]>('synonyms_list'),
  synonymsSave: (groups: SynonymGroup[]) => core().invoke<SynonymGroup[]>('synonyms_save', { groups }),
  synonymsImport: () => core().invoke<number | null>('synonyms_import'),
  synonymsExport: () => core().invoke<number | null>('synonyms_export'),
  historyList: (limit = 10, filter = '') => core().invoke<HistoryRecord[]>('history_list', { limit, filter }),
  async historyRecord(spec: SearchSpec, total: number, generation: number) {
    await core().invoke<void>('history_record', { spec, total, generation })
  },
  historyClear: () => core().invoke<void>('history_clear'),
  historyDelete: (id: number) => core().invoke<void>('history_delete', { id }),
  savedSave: (spec: SearchSpec, name: string, generation: number) =>
    core().invoke<HistoryRecord>('saved_save', { spec, name, generation }),
  savedRename: (id: number, name: string) => core().invoke<HistoryRecord>('saved_rename', { id, name }),
  savedDelete: (id: number) => core().invoke<void>('saved_delete', { id }),
  formatsGet: () => core().invoke<Formats>('formats_get'),
  formatsSet: (rules: Formats['rules']) => core().invoke<Formats>('formats_set', { rules }),
  settings: () => core().invoke<Settings>('get_settings'),
  previewColorMode: (mode: Appearance['colorMode']) => core().invoke<void>('preview_color_mode', { mode }),
  loginStatus: () => core().invoke<LoginStatus>('get_login_status'),
  httpGet: (reveal = false) => core().invoke<HttpStatus>('http_get', { reveal }),
  httpSet: (enabled: boolean, port: number, projectIds?: number[]) =>
    core().invoke<HttpStatus>('http_set', { enabled, port, projectIds }),
  httpReset: () => core().invoke<void>('http_token_reset'),
  mcpSettings: () => core().invoke<McpSettings>('get_mcp_settings'),
  saveSettings: (patch: Partial<Settings> & { autoStart?: boolean, mcp?: Pick<McpSettings, 'projectIds'> }) => core().invoke<Settings>('set_settings', { patch }),
  indexedTypes: (generation: number, folders: FolderScope[], within: FileFilter[]) =>
    core().invoke<Record<number, string[]>>('indexed_types', { generation, folders, within }),
  catalog: (generation: number, failed: boolean, start: number) =>
    core().invoke<CatalogItem[]>('list_files', { generation, failed, start }),
  retryUnindexed: (generation: number) => core().invoke<void>('retry_unindexed', { generation }),
  rebuild: (generation: number) => core().invoke<void>('rebuild_project', { generation }),
  retry: (generation: number, fileId: number) => core().invoke<void>('retry_file', { generation, fileId }),
  indexCurrent: () => core().invoke<void>('index_current'),
  pauseRecognition: (value: boolean) => core().invoke<void>(value ? 'recognition_pause' : 'recognition_resume'),
  pause: (value: boolean) => core().invoke<void>(value ? 'pause_index' : 'resume_index'),
  deep: (generation: number, rootIds: number[]) => core().invoke<void>('deep_parse', { generation, rootIds }),
  rescan: (rootId: number) => core().invoke<void>('rescan', { rootId }),
  wake: () => core().invoke<number | null>('wake_ready'),
  ready: () => core().invoke<number>('input_ready'),
  choose: (prompt = folderText.add) => core().invoke<string[]>('choose_folders', { prompt }),
  guideSamples: (name: string) => core().invoke<number>('guide_samples', { name }),
  changeProject: (edit: ProjectEdit) => core().invoke<void>('change_project', { edit }),
  exclude: (id: number, excludes: string[], archives: boolean, embedded: boolean) => core().invoke<void>('update_root', { id, excludes, archives, embedded }),
  monitor(receive: Channel<Update>['onmessage']) {
    const onEvent = new (core().Channel)<Update>()
    onEvent.onmessage = receive
    return core().invoke<void>('index_status', { onEvent })
  },
  open: (fileId: number, generation: number) => core().invoke<boolean>('open_file', { fileId, generation }),
  reveal: (fileId: number, generation: number) => core().invoke<void>('reveal_file', { fileId, generation }),
  preview: (queryId: number, fileId: number, request: PreviewRequest) =>
    core().invoke<Preview | null>('preview', { queryId, fileId, ...request }),
  pageImage(queryId: number, fileId: number, page: number, scale: number, count: (n: number) => void) {
    const onCount = new (core().Channel)<number>()
    onCount.onmessage = count
    return core().invoke<ArrayBuffer>('page_image', { queryId, fileId, page, scale, onCount })
  },
  pageMarks: (queryId: number, fileId: number, page: number, scale: number) =>
    core().invoke<PageMark[]>('page_marks', { queryId, fileId, page, scale }),
  cancel: async (queryId: number) => core().invoke<void>('cancel_search', { queryId }),
  snippets: async (queryId: number, fileIds: number[]) =>
    core().invoke<Snippet[]>('snippets', { queryId, fileIds }),
  reorder: (queryId: number, generation: number, order: SortOrder) =>
    core().invoke<number[]>('sort_results', { queryId, generation, order }),
  search(req: SearchRequest, receive: Channel<SearchEvent>['onmessage']) {
    const onEvent = new (core().Channel)<SearchEvent>()
    onEvent.onmessage = receive
    return core().invoke<void>('search', { req, onEvent })
  },
}

export function sizeLabel(bytes: number) {
  return bytes < 1024 ? bytes + ' B'
    : bytes < 1024 * 1024 ? Math.ceil(bytes / 1024) + ' KB'
    : (bytes / 1024 / 1024).toFixed(1) + ' MB'
}

export function percent(score: number, best: number) {
  return best > 0 ? Math.round(score * 100 / best) : 0
}
