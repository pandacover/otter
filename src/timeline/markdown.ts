import MarkdownIt from 'markdown-it'
import DOMPurify from 'dompurify'

export type Block = { kind: 'prose'; parts: string[] } | { kind: 'code'; language: string; text: string }

// Even ordinary links in a model reply must never navigate the privileged webview.
const md = new MarkdownIt({ html: false, linkify: false })
md.renderer.rules.image = (tokens, index) => md.utils.escapeHtml(tokens[index].content || 'Image')
md.renderer.rules.link_open = (tokens, index) =>
  '<button type="button" title="' + md.utils.escapeHtml(tokens[index].attrGet('href') ?? '') + '">'
md.renderer.rules.link_close = () => '</button>'

export function renderBlocks(source: string): Block[] {
  const tokens = md.parse(source, {})
  const result: Block[] = []
  let start = 0
  function prose(end: number) {
    if (start >= end) return
    const fragment = DOMPurify.sanitize(md.renderer.render(tokens.slice(start, end), md.options, {}), {
      ALLOWED_TAGS: ['p', 'em', 'strong', 's', 'ul', 'ol', 'li', 'table', 'thead', 'tbody', 'th', 'tr', 'td',
        'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'button', 'pre', 'code', 'hr', 'br', 'blockquote'],
      ALLOWED_ATTR: ['title', 'type', 'start'],
      ALLOW_DATA_ATTR: false,
      ALLOW_ARIA_ATTR: false,
      RETURN_DOM_FRAGMENT: true
    })
    if (!fragment) return
    for (const link of fragment.querySelectorAll<HTMLButtonElement>('button[title]')) {
      if (/^(?:\.{0,2}\/|[a-z]:\/)|^[^:/]+\.[a-z0-9]+$/i.test(link.title)) {
        link.classList.add('workspace-file')
        link.setAttribute('aria-haspopup', 'menu')
      }
    }
    // Preserve the DOM of unchanged paragraphs, lists and tables when the
    // streaming tail advances. Keep nested markup together after sanitizing.
    result.push({ kind: 'prose', parts: Array.from(fragment.children, node => node.outerHTML) })
  }
  tokens.forEach((token, index) => {
    // Keep lists/quotes intact when a code fence occurs inside them.
    if (token.level !== 0 || (token.type !== 'fence' && token.type !== 'code_block')) return
    prose(index)
    const language = token.info.trim().split(/\s+/)[0].toLowerCase()
    result.push({ kind: 'code', text: token.content, language: /^[\w+#.-]{1,32}$/.test(language) ? language : '' })
    start = index + 1
  })
  prose(tokens.length)
  return result
}
