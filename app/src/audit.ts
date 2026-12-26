// SPDX-License-Identifier: AGPL-3.0-only
import type { Log } from './backend'
import { answerText as answer, privacyText as privacy, tableText } from './messages'
import { feedback } from './locales/feedback'

export function auditLabel(log: Pick<Log, 'purpose' | 'task' | 'files'>) {
  switch (log.task) {
    case 'answer': return answer.followAnswer
    case 'results': return answer.resultSummary
    case 'expansion': return feedback('智能找文件 · 核对缩写')
    case 'compare': return answer.compare
    case 'summary': return answer.summarize
    case 'map': return answer.map
    case 'merge': return answer.merge
    case 'extract': return tableText.task
    case 'verify': return answer.review
    case 'rewrite': return answer.rewrite
    default: {
      const label = log.files[0]?.path
      if (log.purpose === 'chat' && label === '问题') return answer.response
      if (label === '连通测试' || label === '自然语言找文件' || label === '智能找文件 · 核对缩写') return feedback(label)
      return privacy.purpose[log.purpose]
    }
  }
}
