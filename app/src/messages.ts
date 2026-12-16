// SPDX-License-Identifier: AGPL-3.0-only
import { app, productName } from '../src-tauri/tauri.conf.json'

export const appName = app.windows[0].title
export const product = productName
