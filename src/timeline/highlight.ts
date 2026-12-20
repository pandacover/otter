import { createHighlighterCore } from 'shiki/core'
import { createJavaScriptRegexEngine } from 'shiki/engine/javascript'
import light from 'shiki/themes/github-light.mjs'
import dark from 'shiki/themes/github-dark.mjs'

const grammars = {
  javascript: () => import('shiki/langs/javascript.mjs'),
  typescript: () => import('shiki/langs/typescript.mjs'),
  rust: () => import('shiki/langs/rust.mjs'),
  json: () => import('shiki/langs/json.mjs'),
  shellscript: () => import('shiki/langs/shellscript.mjs'),
  python: () => import('shiki/langs/python.mjs'),
  powershell: () => import('shiki/langs/powershell.mjs')
}
const aliases = new Map(Object.entries({
  js: 'javascript', ts: 'typescript', rs: 'rust', sh: 'shellscript', shell: 'shellscript',
  bash: 'shellscript', py: 'python', ps1: 'powershell', pwsh: 'powershell'
}))
const highlighter = createHighlighterCore({
  engine: createJavaScriptRegexEngine({ forgiving: true }), themes: [light, dark]
})

export async function highlight(language: string, text: string) {
  const lang = aliases.get(language) ?? language
  if (!Object.hasOwn(grammars, lang) || text.length > 12000 || /[^\r\n]{1024}/.test(text)) return
  const instance = await highlighter
  if (!instance.getLoadedLanguages().includes(lang)) {
    await instance.loadLanguage(grammars[lang as keyof typeof grammars]())
  }
  return instance.codeToTokensWithThemes(text, { lang, themes: { light: light.name, dark: dark.name } })
}
