;(() => {
  window.__zeroStopPicking?.()
  const controller = new AbortController()
  const options = { capture: true, signal: controller.signal }
  const box = document.createElement('div')
  box.style.cssText =
    'position:fixed;inset:auto;z-index:2147483647;pointer-events:none;background:#0d948824;outline:2px solid #0d9488;display:none'
  document.documentElement.append(box)
  window.__zeroPick = null
  window.__zeroStopPicking = () => {
    controller.abort()
    box.remove()
    window.__zeroStopPicking = undefined
    if (!window.__zeroPick) window.__zeroPick = false
  }
  addEventListener(
    'pointermove',
    (e) => {
      if (!(e.target instanceof Element)) return
      const { x, y, width, height } = e.target.getBoundingClientRect()
      Object.assign(box.style, {
        display: 'block',
        top: y + 'px',
        left: x + 'px',
        width: width + 'px',
        height: height + 'px',
      })
    },
    options,
  )
  addEventListener(
    'keydown',
    (e) => {
      if (e.key === 'Escape') window.__zeroStopPicking()
    },
    options,
  )
  addEventListener(
    'click',
    (e) => {
      if (!(e.target instanceof Element)) return
      e.stopImmediatePropagation()
      e.preventDefault()
      const element = e.target
      const style = getComputedStyle(element)
      const round = Math.round
      const { x, y, width, height } = element.getBoundingClientRect()
      const parts = []
      for (let n = element; n && parts.length < 6; n = n.parentElement) {
        if (n.id) {
          parts.unshift('#' + CSS.escape(n.id))
          break
        }
        let index = 1
        for (let prev = n.previousElementSibling; prev; prev = prev.previousElementSibling) {
          if (prev.localName === n.localName) index++
        }
        parts.unshift(CSS.escape(n.localName) + ':nth-of-type(' + index + ')')
      }
      window.__zeroPick = {
        selector: parts.join(' > '),
        x: round(x),
        y: round(y),
        width: round(width),
        height: round(height),
        color: style.color,
        font: (style.fontSize + ' ' + style.fontFamily).slice(0, 96),
      }
      window.__zeroStopPicking()
    },
    options,
  )
  return true
})()
