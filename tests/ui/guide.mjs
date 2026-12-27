// SPDX-License-Identifier: AGPL-3.0-only
// 复用测试页的模拟主进程。持久区只写步骤，索引、路径选择和打开都使用合成应答。
export async function prepareGuide(page) {
  await page.addInitScript(() => {
    let api
    Object.defineProperty(window, '__TAURI__', {
      configurable: true, get: () => api, set: value => {
        api = value
        const original = api.core.invoke
        let notify
        const status = () => {
          const project = sessionStorage.project
          const sample = project === 'sample'
          return { ...statusFixture, roots: project ? [{ ...roots[0], sample }] : [],
            indexed: sample ? 6 : 0, failed: project === 'failed' ? [[1, 'corrupt']] : [],
            projects: project ? [{id:1, name:project, roots:[1]}] : [], projectId:project ? 1 : null }
        }
        api.core.invoke = async (key,args) => {
          if(key==='get_settings') return { ...await original(key,args), guide:JSON.parse(sessionStorage.guide ?? 'null') }
          if(key==='set_settings') { sessionStorage.guide=JSON.stringify(args.patch.guide); return args.patch }
          if(key==='index_status') {
            notify = data => args.onEvent.onmessage({event:'ready',data})
            return notify(status())
          }
          if(key==='guide_samples') { sessionStorage.project='sample'; notify(status()); return 1 }
          if(key==='choose_folders') return ['/sample/空资料夹']
          if(key==='change_project') { sessionStorage.project='empty'; notify(status()); return }
          if(key==='list_files') return []
          if(key==='open_file') {window.opened = true; return false}
          if(key==='preview') {
            const preview=mockPreview(args.fileId)
            preview.text=preview.text.replaceAll('预算','高温').replace('各部门','电解液')
            return preview
          }
          if(key==='search') {
            const send = (event,data) => args.onEvent.onmessage({event,data})
            send('started',{candidates:6})
            const sample = rows.slice(0,6).map((row,i)=>({...row,name:['03 复核报告.pdf','04 例会纪要.docx','06 材料组周报.pptx','05 样品清单.xlsx','01 试验日志.md','02 交接便签.txt'][i]}))
            send('batch',{hits:sample, verified:6})
            send('done',{total:6,order:sample.map(r=>r.fileId),scores:[6,5,4,3,2,1],elapsedMs:5})
            return
          }
          return original(key,args)
        }
      }
    })
  })
}

export async function verifyGuide(page,assert,shot=async()=>{}) {
  const key = name => page.keyboard.press(name)
  const at = async title => {
    await page.waitForFunction(t=>document.querySelector('#guide-title')?.innerText.includes(t),title)
    await page.waitForTimeout(260)
  }
  const saved = () => page.evaluate(()=>JSON.parse(sessionStorage.guide))
  await at('在文件里')
  await shot(1)
  assert(await page.locator('.guide-card').evaluate(el=>el===document.activeElement))
  for(let i=0;i<3;i++) await key('Tab')
  assert(await page.locator('.secondary').first().evaluate(el=>el===document.activeElement))
  await key('Enter')
  await at('搜一个词')
  await shot(2)
  await key('Tab')
  await key('Tab')
  await key('Enter')
  await at('查看命中')
  await shot(3)
  await key('F3')
  await at('打开原文')
  await shot(4)
  await key('Enter')
  await page.waitForSelector('.guide-card',{state:'detached'})
  assert(await page.evaluate(()=>window.opened))
  assert.deepEqual(await saved(), {step:4,finished:true})
  await page.reload()
  await page.waitForSelector('.show-settings')
  assert(!await page.locator('.guide-card').count())
  await page.click('.show-settings')
  await page.click('.restart-guide')
  await at('在文件里')
  await page.click('.start-options .secondary')
  await at('搜一个词')
  await page.reload()
  await at('搜一个词')
  await page.click('header img')
  await page.click('.guide-mini')
  await at('搜一个词')
  await key('Escape')
  assert.deepEqual(await saved(), {step:2,finished:true})
  await page.evaluate(()=>sessionStorage.clear())
  await page.reload()
  await at('在文件里')
  await page.click('.start-options .primary')
  await page.waitForSelector('.guide-card form')
  assert.equal(await page.locator('.guide-card input').inputValue(),'空资料夹')
  const form = page.locator('.guide-card form')
  assert(await form.locator('input').evaluate(input => input === document.activeElement))
  const field = await form.locator('input').boundingBox()
  const back = await form.locator('.secondary').boundingBox()
  const create = await form.locator('.primary').boundingBox()
  assert(back.y - field.y - field.height >= 16 && create.x - back.x - back.width >= 10)
  assert.equal(back.y, create.y)
  assert.equal(back.height, create.height)
  assert.equal(create.x + create.width, field.x + field.width)
  await form.locator('.secondary').click()
  assert(await page.locator('.start-options .primary').evaluate(button => button === document.activeElement))
  await key('Enter')
  await page.waitForSelector('.guide-card form input:focus')
  await key('Enter')
  await page.waitForSelector('.guide-card :text("还没有可搜索")')
  await page.evaluate(()=>sessionStorage.project='failed')
  await page.reload()
  await page.waitForSelector('.guide-card :text("索引未完成")')
  await key('Escape')
  await page.evaluate(()=> {delete sessionStorage.guide;sessionStorage.project='sample'})
  await page.reload()
  await page.waitForSelector('.show-settings')
  await page.waitForTimeout(300)
  assert(!await page.locator('.guide-card').count())
  console.log('键盘四步=通过 真实控件跳转=通过 模拟打开=通过 中断与恢复=通过 空目录=通过 失败=通过 老用户免弹=通过')
}
