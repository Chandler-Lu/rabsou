// SPDX-License-Identifier: AGPL-3.0-only
function count(n: number, noun: string, plural = noun + 's') {
  return n + ' ' + (n === 1 ? noun : plural)
}
function pages(values: number[]) {
  return (values.length === 1 ? 'Page ' : 'Pages ') + values.map(n => n + 1).join(', ')
}

export const answerText = {
  noEvidence: 'No supporting evidence found.', run: 'Ask AI',
  hint: 'Summarize matching files or, if there are no matches, look for evidence in this project. Your sharing rules apply to the question and excerpts.',
  results: 'The summary uses up to 8 excerpts from the 50 most relevant files in these results.',
  reused: 'Showing the previous answer. Nothing was sent again.', regenerate: 'Regenerate',
  blockedFiles: (n: number) => 'Your sharing rules excluded ' + count(n, 'file') + '.',
  rewriting: 'Identifying search criteria…', searching: 'Finding sources…', embedding: 'Finding relevant passages…',
  answering: 'Checking sources and writing an answer…', cancel: 'Stop', retry: 'Ask again', close: 'Close',
  keywords: 'Keyword search', combined: 'Keyword and vector search', sources: 'Sources', unsupported: 'No citation',
  blocked: (n: number) => 'Your sharing rules excluded ' + count(n, 'passage') + '.',
  source: (n: number) => 'View source ' + n, open: 'Open original', back: 'Back to answer',
  failed: 'Couldn’t generate an answer. Check your model settings.', invalid: 'The model returned invalid search criteria',
  fallback: 'Couldn’t extract search criteria. Searched for your original question instead.', settings: 'Model settings',
  disclaimer: 'Each number links to an excerpt sent for this answer. Check the original text before relying on the answer.',
}

export const naturalText = {
  run: 'Smart search', hint: 'Find synonyms in English and Chinese and expand pinyin initials. Depending on your sharing rules, the chat model receives your query and the date. To check an abbreviation, it may also receive the abbreviation and up to 4 matching excerpts. Regular searches run locally.',
  checking: 'Checking abbreviations and pinyin initials', updated: 'Also searched for related names in this project', unchanged: 'Couldn’t verify the full name. Kept your original term.',
  pending: 'Interpreting…', undo: 'Undo', applied: 'Search criteria ready to edit',
  fallback: 'Ran a keyword search with your original query.', failed: 'Couldn’t connect to the chat model', settings: 'Model settings', dismiss: 'Dismiss',
}

export const regexHelp = {
  hint: 'By default, . skips line breaks. Start your expression with (?s) to match across lines.',
  sameLine: 'By default, .* matches within a single line. Both terms must appear on that line in the order entered.',
  ordered: 'Match across lines in order', either: 'Match across lines in any order',
  noMatch: 'File names and contents are searched separately. Check word order, spaces, and line breaks.',
}

export const filterText = {
  open: 'Filters', heading: 'Filter files', close: 'Close filters', clear: 'Clear filters', reset: 'Reset',
  apply: 'Apply filters', cancel: 'Cancel', remove: 'Remove filter', active: 'Active filters',
  folders: 'Folders', all: 'Select one or more. All folders are searched by default.', types: 'File types', noExtension: 'No extension',
  extensions: 'File extensions', placeholder: 'Separate extensions with commas, e.g. md, csv',
  date: 'Date modified', since: 'Start date', until: 'End date', through: 'to', local: 'Includes both dates',
  size: 'File size', min: 'Minimum', max: 'Maximum', units: 'Size unit',
  invalidDate: 'Enter a valid date.', dateOrder: 'The end date must be on or after the start date.',
  sizeOrder: 'The maximum must be at least the minimum.', invalidSize: 'Enter a size of zero or more. Decimals are allowed.',
  invalidExt: 'Enter extensions such as pdf or docx, separated by commas.',
  noMatch: 'Try removing some filters or clear all filters and search again.',
  sinceLabel: (date: string) => 'From ' + date, untilLabel: (date: string) => 'Through ' + date,
  separator: ', ', duplicate: (name: string, id: number) => name + ' (' + id + ')',
}

export const failureText = {
  deferred: 'Awaiting OCR', password: 'Password required', corrupt: 'Damaged file', timeout: 'Processing timed out', crashed: 'Parser crashed',
  imagelimit: 'The image is too large to decode. Resize it and try again.', ocr: 'Text recognition failed. Try again.',
  unsupported: 'Unsupported format or parser unavailable', empty: 'No searchable text', io: 'Couldn’t read file',
}

export const searchText = {
  desktop: 'Open this in the RabSou desktop app.', searching: 'Searching…', verified: 'Checked',
  regularName: 'Search file names with a regular expression', regularContent: 'Search file names and contents with a regular expression',
  namePrompt: 'Search file names, e.g. *.docx', contentPrompt: 'Search file names and contents',
  clear: 'Clear search', options: 'Search options', regex: 'Regex', word: 'Whole words', caseSensitive: 'Match case',
  nameHint: 'Search only file names and extensions. Turn off Regex to use * and ? as wildcards.', nameOnly: 'Names only',
  results: 'Search results', sort: 'Sort by', score: 'Relevance', size: 'File size', mtime: 'Date modified', type: 'File type',
  ascend: 'Sort in ascending order', descend: 'Sort in descending order', desc: 'Descending', asc: 'Ascending',
  nameHit: 'Name match', scoreHint: 'Score relative to the top result in this search. Compare scores within this search only.',
  verifying: 'Checking', offline: 'Offline', invalid: 'Check your search', noMatch: 'No matching files',
  retry: 'Try shorter keywords or turn off some search options.',
  regexGuide: 'The entire query is one regular expression. It must not match an empty string.',
  nameGuide: 'Use * for any number of characters and ? for a single character. Try budget?.xlsx.',
  textGuide: 'Use spaces to require all terms, OR for alternatives, a minus sign to exclude a term, and double quotes for phrases.',
  local: 'Local only', wake: (ms: number) => 'Show window ' + ms + ' ms',
  wakeHint: 'Time from requesting the window to displaying the focused search box',
  startupHint: 'Time from launching the app until the search box accepts input',
  stale: 'Results have changed', sortFailed: 'Couldn’t sort results. Try again.', searchFailed: 'Search failed. Try again.',
  openFailed: 'Couldn’t open the original file', found: (n: number) => count(n, 'file') + ' found',
  elapsed: (ms: number) => ms + ' ms', matches: (n: number) => count(n, 'match', 'matches'),
  ready: (n: number) => count(n, 'file') + ' ready to search', startup: (ms: number) => 'Startup ' + ms + ' ms',
}

export const folderText = {
  create: 'New project', projectName: 'Project name', nameExample: 'e.g. Annual reports', nameTaken: 'A project with this name already exists. Choose another name.',
  manage: 'Switch or manage projects', manageProjects: 'Manage projects', switchFailed: 'Couldn’t switch projects. Try again.',
  projects: 'Projects', editProject: 'Edit project', deleteProject: 'Delete project', confirmDelete: 'Delete project',
  deleteHint: 'This will delete the project. Your files and indexes used by other projects will be kept.',
  pick: 'Browse…', chooseFailed: 'Couldn’t open the folder picker. Enter the paths manually.',
  paths: 'Folder paths', pathHint: 'Enter or paste one full path per line.', pathCount: (n: number) => count(n, 'path'),
  duplicate: 'These folders are already in this project.', multiple: 'Choose multiple folders or enter their paths.',
  noFolders: 'This project has no folders yet', allMissing: 'Open the project and locate the folders on this computer.',
  repair: 'Locate folder', missing: 'Path unavailable', missingHint: 'Choose a folder on this computer or enter its path. Existing exclusions will be kept.',
  unresolved: (n: number) => n + ' to locate', single: 'Select one folder.', missingCount: (n: number) => 'Can’t locate ' + count(n, 'folder') + '.',
  shared: 'Shared across projects', sharedHint: 'Other projects also index this folder. Changes to exclusions apply to all of them.',
  offlineLabel: 'Offline', closeProject: 'Close projects', startFailed: 'Couldn’t start indexing. Check permissions for the app data folder.',
  saveFailed: 'Couldn’t save changes. Try again.', retry: 'Retry', dismiss: 'Dismiss',
  adding: 'Indexing is still in progress. Results may be incomplete.',
  preparing: 'Scanning folders', committing: 'Saving index', paused: 'Indexing paused',
  pause: 'Pause indexing', resume: 'Resume indexing', rescan: 'Rescan', rescanFailed: 'Couldn’t rescan this folder',
  controlFailed: 'Couldn’t complete the action. Try again later.', retrying: 'Retrying…', allDone: 'No unindexed files',
  list: 'Indexed files', listError: 'Couldn’t load the file list', listEmpty: 'No files indexed yet',
  partialFile: 'Partial text', next: 'Next page', prev: 'Previous page',
  deep: 'Run OCR', later: 'Later', retryAll: 'Retry all', rebuild: 'Clear cache and rebuild index',
  retryHint: 'Retry online files across all pages. Offline files will be skipped.',
  rebuildHint: 'Reindex all online folders in this project, including shared folders. Original files stay intact. You’ll be asked again before OCR runs on images and scans.',
  deepHint: 'Your OCR and sharing settings apply. Cloud providers may charge fees.',
  deepCount: (images: number, scans: number) => [images ? count(images, 'image') : '', scans ? count(scans, 'PDF') + ' with scanned pages' : ''].filter(Boolean).join(', '),
  deepQuestion: 'Initial indexing complete. Run OCR?', pendingTitle: 'Some files are waiting for OCR',
  pendingHint: 'Click “Not indexed” below to retry text recognition.',
  removable: 'External drive', network: 'Network drive',
  externalHint: 'Checked automatically on reconnect and every 30 minutes after that. You can also rescan now.',
  indexing: 'Indexing', queryHint: 'Enter keywords now. The search will run when indexing finishes.',
  start: 'Create your first project', formats: 'Add multiple folders to a project. The index stays on this computer.',
  failed: 'Can’t search file contents yet', empty: 'No supported files in these folders',
  failedHint: 'You can still search by file name. Click “Not indexed” below to see what went wrong.',
  emptyHint: 'Add documents, text files, or code to these folders, or add another folder.',
  add: 'Add folders', cancel: 'Cancel', title: 'Folders to index', edit: 'Manage folder', done: 'Done',
  confirmHint: 'Remove this folder from the current project only. Your files and indexes used by other projects will be kept.',
  rules: 'Exclusions, one per line', rulesExample: 'Drafts/**\n*.tmp.pdf',
  rulesHint: 'Enter file names or relative paths. Use * within one level and ** across levels.',
  remove: 'Remove folder', confirm: 'Remove', save: 'Save', unindexed: 'Files not indexed', parseFailed: 'Processing failed', close: 'Close',
  offline: (n: number) => 'Can’t access ' + count(n, 'folder') + '. You can still search the last saved index.',
  indexed: (n: number) => 'Indexed ' + n, failedCount: (n: number) => 'Not indexed ' + n,
  partial: (n: number) => 'Partial ' + n, number: (id: number) => 'ID ' + id,
}

export const previewText = {
  text: 'Text', pdf: 'Page', picture: 'Image', pageView: 'Page preview', uncertain: 'OCR may contain errors',
  uncertainPages: (p: number[]) => 'Possible OCR errors · ' + pages(p), previousPage: 'Previous page', nextPage: 'Next page',
  zoomIn: 'Zoom in', zoomOut: 'Zoom out', fit: 'Fit to width', pageFailed: 'Couldn’t display this page',
  page: (n: number) => 'Page ' + n, paragraph: (n: string) => 'Paragraph ' + n, slide: (n: string) => 'Slide ' + n,
  notes: (n: string) => 'Slide ' + n + ' · Speaker notes', body: 'Body text',
  cell: (s: string, r: string, c: string) => 'Sheet ' + s + ' · Row ' + r + ', column ' + c,
  title: 'Content preview', toggle: 'Preview', resize: 'Resize preview',
  open: 'Open original', reveal: 'Show in folder', copy: 'Copy path', copied: 'Path copied',
  copyFailed: 'Couldn’t copy the path', revealFailed: 'Couldn’t show this file in its folder',
  previous: 'Previous match', next: 'Next match', before: 'Load earlier text', after: 'Load more text',
  loading: 'Loading preview…', readFailed: 'Couldn’t load preview', retry: 'Retry',
  noText: 'No text to preview', nameOnly: 'File name match only', partial: 'Partial text',
  offline: 'Offline preview', line: (n: string) => 'Line ' + n, match: 'Match in contents',
}

export const mcpText = {
  enable: 'Enable MCP', project: 'Projects clients can read', selected: (n: number) => n + ' selected',
  pick: 'Select at least one project or turn off MCP.',
  hint: 'Let AI clients on this computer search indexed files and read the original text and source locations.',
  empty: 'Create a project before enabling MCP.', missing: 'MCP executable missing. Install the full version of RabSou.',
  failed: 'Couldn’t load MCP settings. Reopen Settings.',
  privacy: 'Clients can read all indexed text in the selected projects, including files added later. Saving revokes access immediately. Reconnect to use newly granted access. If you use a cloud model, the client may send this material to the model provider.',
  connect: 'Connect a client', codex: 'Codex command', json: 'JSON configuration',
  terminal: 'After saving, run this command in Terminal, then reconnect Codex.',
  powershell: 'After saving, run this command in PowerShell, then reconnect Codex.',
  config: 'After saving, merge this JSON into your client’s MCP configuration, then reconnect.',
  copy: 'Copy', copied: 'Copied', copyFailed: 'Select the text above and copy it manually.',
}

export const aboutText = {
  author: 'Author', project: 'Open source', source: 'Source on GitHub', illustration: 'A rabbit and a cat reading together',
  check: 'Check for updates', checking: 'Checking…', current: 'RabSou is up to date.',
  available: (tag: string) => 'Version ' + tag + ' is available',
  unpublished: 'No stable release found yet.', releases: 'View releases',
  failed: 'Couldn’t check for updates. Try again later.', openFailed: 'Couldn’t open the page. Check your default browser.',
  disabled: 'Update checks are disabled.', saveFirst: 'Save your settings to check for updates.',
}

export const settingsText = {
  searchSettings: 'Search', history: 'Keep search history', clearHistory: 'Clear search history', clearConfirm: 'Clear search history? Saved searches will be kept.', distance: 'Default NEAR distance', facets: 'Show result breakdown',
  language: 'Language', system: 'Use system language', allowUpdates: 'Allow manual update checks',
  backup: 'Settings backup', import: 'Import settings', export: 'Export settings',
  title: 'Settings', background: 'Keep running when the window closes', shortcut: 'Global search shortcut',
  tray: 'Indexing continues in the background. Open or quit RabSou from the system tray.',
  menu: 'RabSou appears in the menu bar when running in the background or when the Dock icon is hidden.',
  hideDock: 'Hide Dock icon', menuIcon: 'Menu bar icon', trayIcon: 'System tray icon',
  color: 'Color', monochrome: 'Monochrome',
  proxy: 'Use system proxy', proxyHint: 'After saving, API requests, model downloads, and update checks use the system proxy. Local connections always bypass it.',
  prompt: 'Click and press a key combination', clear: 'Clear', invalid: 'Combine Ctrl, Alt, or the system key with a letter, number, or Space.',
  hint: 'Use this shortcut to focus the search box while RabSou is running.',
  readFailed: 'Couldn’t load settings', saveFailed: 'Couldn’t save settings', saved: 'Settings saved',
}

export const privacyText = {
  title: 'Data sharing', logs: 'Sharing history', close: 'Close', settings: 'Back to settings',
  image: 'Image OCR', pdf: 'PDF processing', vision: 'Base URL or full vision endpoint URL',
  images: { local: 'On-device OCR', baidu: 'Baidu General OCR', http: 'Custom HTTP', vision: 'Vision model' },
  pdfs: { local: 'Process locally', pages: 'Use image OCR for scanned pages', mineru: 'MinerU', uniparser: 'UniParser' },
  baidu: 'Only images are sent. Baidu Standard locates matches at page level.', page: 'Text is extracted locally first. Only pages that need OCR are sent.',
  entire: 'The entire PDF will be uploaded, including pages with text. The provider may charge per page.', whole: (n: number) => 'Entire PDF · ' + count(n, 'page'),
  mineru: 'MinerU receives the file through a temporary Alibaba Cloud URL. RabSou downloads the processed archive from the results URL.',
  uni: 'UniParser may charge for successfully processed files.',
  apply: 'If you decline or OCR fails, processing continues locally.',
  tabs: { ocr: 'Images & PDFs', chat: 'Chat model', embedding: 'Embedding model' },
  modelApi: 'Model API', apiAddress: 'Endpoint URL', apiModel: 'Model name',
  protocol: 'Protocol', protocols: { chat: 'Chat Completions', responses: 'Responses' },
  chatHint: 'Used for smart search and Q&A. Enter a base URL or paste the full endpoint to select the protocol automatically.',
  embeddingHint: 'Enter a base URL or the full /embeddings URL. Saving this URL won’t upload folders or automatically enable embeddings.',
  pair: 'Enter both the endpoint and model name, or leave both blank to disable this service.',
  probe: 'Save and test', probing: 'Testing…', probeTitle: 'Connection test',
  probeNote: 'Saves this page and sends a short test message without documents. The provider may charge a fee.',
  visionProbe: 'Saves this page and sends a short test message and a generated white image. The provider may charge a fee.',
  connected: (ms: number, dim: number | null) => 'Connected · ' + ms + ' ms' + (dim ? ' · ' + count(dim, 'dimension') : ''),
  keep: 'Leave blank to keep the key in the system credential store.', remove: 'Delete this service’s key',
  fetch: 'List models', fetching: 'Loading…', enterModel: 'Enter manually', fetchFailed: 'Couldn’t load models. Enter the name manually.',
  pickModel: (n: number) => 'Choose a model (' + n + ')', customModel: 'Enter manually',
  keySaved: '••••••••  Saved', keyAbsent: 'Not set (optional)', keyMissing: 'Not set',
  keyLoading: 'Checking…', keyUnavailable: 'Unknown status', keyRemoving: 'Will be deleted on save',
  api: 'API key', token: 'API token', secret: 'Secret key', incomplete: 'Enter all required keys.',
  endpoint: 'External OCR endpoint', placeholder: 'https://ocr.example.org/recognize',
  modes: { off: 'Off', manual: 'Ask every time', auto: 'Send automatically' },
  info: { off: 'Only local and trusted addresses are allowed.', manual: 'Review the content and destination before sending questions or files.', auto: 'Questions, documents, and images are sent without asking first.' },
  summary: { off: 'Sharing off', manual: 'Ask before sending', auto: 'Auto-share' },
  unknown: 'Sharing settings', local: 'Local only', bypass: 'Local or trusted', global: 'Global rule',
  empty: 'Files stay on this computer when no endpoint is configured. Keep keys out of URLs.',
  folders: 'Folders in this project', strict: 'The stricter rule applies. Shared folder rules affect every project that uses the folder.',
  inherit: 'Use global rule', trusted: 'Trusted addresses', trustHint: 'One address per line. Include only the scheme, host, and port. Local and trusted addresses can always receive data, even when sharing is off.',
  noRecords: 'No sharing history yet', more: 'Load earlier entries', error: 'Couldn’t load sharing settings. Reopen them and try again.', failed: 'Couldn’t complete the action. Try again.',
  success: 'Succeeded', failure: 'Failed', confirm: 'Review before sending', deny: 'Don’t send', allow: 'Allow once',
  purpose: { query: 'Semantic search query', pdf: 'Full PDF processing', ocr: 'Text recognition', chat: 'Chat model', embedding: 'Full-text embeddings' },
  embedding: 'The embedding service will receive the full text of files in this folder. Check the destination.',
  counts: (pages: number, chars: number) => pages ? count(pages, 'page') : count(chars, 'character'), pages,
  once: 'Closing or skipping this request cancels the transfer.',
  insecure: 'HTTP is unencrypted. Check the destination and your network.',
}

export const vectorText = {
  title: 'Folder embeddings', enable: 'Enable embeddings', pause: 'Pause', resume: 'Resume', disable: 'Disable',
  explain: 'Enable each folder separately. Changes take effect immediately. Progress counts unique documents by content.',
  save: 'Save the endpoint and sharing rules before enabling embeddings.',
  confirm: 'Send all text in this folder?', yes: 'Enable embeddings',
  warning: 'All searchable text in this folder, including future additions and edits, will be sent in batches to the model below. The provider may charge fees. Verify the folder and destination.',
  paused: 'Paused', changed: 'Model changed. Confirm again to continue.', waiting: 'Waiting', off: 'Off',
  progress: (done: number, total: number, parts: number) => done + ' / ' + count(total, 'document') + ' · ' + count(parts, 'passage'),
}

export const modelText = {
  building: (done: number, total: number) => 'Embedding ' + done + '/' + total,
  title: 'Local OCR', pending: 'Images or scanned pages are waiting for OCR. Check the local model.', manage: 'Manage models',
  high: 'High accuracy', light: 'Lightweight', installed: 'Verified', missing: 'Missing or incomplete',
  get: 'Download model', cancel: 'Stop', retry: 'Download again',
  import: 'Import from folder', loading: 'Verifying local models…', done: 'Model ready', stop: 'Stopping…',
  manual: 'Manual download', page: 'Open download page', files: 'View required files',
  pick: 'Download all three files to the same folder, then choose “Import from folder”.', one: 'Select just one model folder.',
  error: 'Couldn’t complete the model operation. Try again.',
  verifying: 'Verifying…', size: (n: number) => (n / 1e6).toFixed(1) + ' MB',
}

export const backupText = {
  library: 'Include saved searches and synonyms',
  password: 'Backup password', repeat: 'Confirm password', length: 'At least 8 characters', different: 'Passwords don’t match.',
  hint: 'Export desktop, OCR, model, and sharing settings. Keep the password safe. It can’t be recovered.',
  keys: 'Include keys for current endpoints', withoutKeys: 'Export skips system credentials. Import keeps local keys.',
  keychain: 'Only saved keys for current endpoints are exported. The system keychain is read at most once.',
  unlock: 'Enter the password you set when exporting. Review the backup before importing.',
  paths: 'Include projects and folder paths', pathHint: 'Includes exclusions. Original files, indexes, model files, and folder permissions stay on this computer.',
  restore: 'Import projects and folder paths', merge: 'Projects with matching names will be merged. RabSou locates and indexes matching folders automatically. You can fix missing paths in Projects.',
  preview: 'Review backup', working: 'Working…', apply: 'Import', failed: 'Couldn’t transfer settings. Try again.',
  overwrite: 'This replaces saved settings and keys for matching endpoints. Keys missing from the backup are kept. Only import backups you trust.',
  platform: { windows: 'Windows', macos: 'macOS' }, cross: 'This backup is from another platform. Your local shortcut and Dock preferences will be kept.',
  network: 'OCR services, endpoints, and trusted addresses', trusted: 'Trusted addresses', folders: 'View project paths',
  summary: (keys: number) => count(keys, 'key') + ' included',
  exported: (keys: number) => 'Exported an encrypted backup with ' + count(keys, 'key') + '.',
  imported: 'Settings imported.', restart: 'Restart RabSou to apply changes.',
  missing: (n: number) => 'Check Projects to fix ' + count(n, 'missing path') + '.',
}

export const duplicatesText = {
  title: 'Duplicate files',
  scope: 'Look in',
  project: 'Current project',
  results: 'Current results',
  hint: 'Files are grouped by content and parser. Skipped files, failed imports and files awaiting OCR are excluded.',
  space: 'Potential savings',
  empty: 'No duplicate files found.',
  loading: 'Looking for duplicates…',
  more: 'Show more',
  close: 'Close',
}
