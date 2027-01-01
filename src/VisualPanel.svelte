<script lang="ts">
  import { onMount, tick, untrack } from 'svelte'
  import {
    ArrowLeft, ArrowRight, Camera, Check, CircleAlert, EllipsisVertical, Eraser, ExternalLink,
    Globe, History, Link2, Maximize2, Minus, MousePointerClick, MoveUpRight, Pencil, Plus,
    RefreshCw, RotateCw, Type, Undo2, Unlink2, X,
  } from 'lucide-svelte'
  import { call, on } from './bridge'

  type Props = {
    cwd: string
    threadId: string
    busy: boolean
    compose: (text: string) => void
    notify: (text: string) => void
    attach: (path: string) => Promise<void> | void
    html?: { source: string; title?: string }
  }
  type Item = { selector: string; x: number; y: number; width: number; height: number; color: string; font: string }
  type PreviewEvent = { id: string; kind: string; message?: string; item?: Item; width?: number; height?: number }
  let { compose, notify, attach, html }: Props = $props()
  let panel: HTMLDivElement
  let address = $state<HTMLInputElement>()!
  let menu = $state<HTMLDetailsElement>()!
  let disposed = false
  let listening = $state(false)
  let id = $state('')
  let loading = $state(false)
  let opened = $state(false)
  let error = $state('')
  let picking = $state(false)
  let selected = $state<Item>()
  let note = $state('')
  let url = $state('')
  let draft = $state('')
  let focused = $state(false)
  let visits = $state<string[]>([])
  let position = $state(-1)
  let recent = $state<string[]>([])
  let pending: { url: string; position?: number } | undefined
  let closing = $state(false)
  let devices = $state(false)
  let preset = $state('responsive')
  let width = $state(1280)
  let height = $state(800)
  let ratio = $state<number | null>(null)
  const presets = [
    { id: 'iphone-se', label: 'iPhone SE', width: 375, height: 667 },
    { id: 'iphone-xr', label: 'iPhone XR', width: 414, height: 896 },
    { id: 'iphone-12-pro', label: 'iPhone 12 Pro', width: 390, height: 844 },
    { id: 'iphone-14-pro-max', label: 'iPhone 14 Pro Max', width: 430, height: 932 },
    { id: 'pixel-7', label: 'Pixel 7', width: 412, height: 915 },
    { id: 'samsung-galaxy-s8-plus', label: 'Samsung Galaxy S8+', width: 360, height: 740 },
    { id: 'samsung-galaxy-s20-ultra', label: 'Samsung Galaxy S20 Ultra', width: 412, height: 915 },
    { id: 'ipad-mini', label: 'iPad Mini', width: 768, height: 1024 },
    { id: 'ipad-air', label: 'iPad Air', width: 820, height: 1180 },
    { id: 'ipad-pro', label: 'iPad Pro', width: 1024, height: 1366 },
    { id: 'surface-pro-7', label: 'Surface Pro 7', width: 912, height: 1368 },
    { id: 'surface-duo', label: 'Surface Duo', width: 540, height: 720 },
    { id: 'galaxy-z-fold-5', label: 'Galaxy Z Fold 5', width: 344, height: 882 },
    { id: 'asus-zenbook-fold', label: 'Asus Zenbook Fold', width: 853, height: 1280 },
    { id: 'samsung-galaxy-a51-71', label: 'Samsung Galaxy A51/71', width: 412, height: 914 },
    { id: 'nest-hub', label: 'Nest Hub', width: 1024, height: 600 },
    { id: 'nest-hub-max', label: 'Nest Hub Max', width: 1280, height: 800 },
  ]

  function message(reason: unknown) {
    return reason instanceof Error ? reason.message : String(reason)
  }

  function resize(w: number, h: number, device = 'responsive') {
    if (!Number.isInteger(w) || !Number.isInteger(h) || w < 240 || w > 3840 || h < 200 || h > 2160) {
      notify('Choose a width of 240–3840 and height of 200–2160.')
      return
    }
    width = w
    height = h
    preset = device
    if (ratio) ratio = w / h
  }

  function setDimension(input: HTMLInputElement, horizontal: boolean) {
    const n = input.valueAsNumber
    const w = horizontal ? n : ratio ? Math.round(n * ratio) : width
    const h = !horizontal ? n : ratio ? Math.round(n / ratio) : height
    if (w !== width || h !== height) resize(w, h)
    input.value = String(horizontal ? width : height)
  }

  function selectPreset(value: string) {
    const device = presets.find(p => p.id === value)
    if (device) resize(device.width, device.height, device.id)
    else preset = 'responsive'
  }

  // Only the Rust allowlist renderer's output can reach either opaque-origin frame.
  let answer = $state(false)
  let rendered = $state('')
  let renderError = $state('')
  let expanded = $state<HTMLDialogElement>()!
  let zoom = $state(1)
  const title = $derived(html?.title || 'HTML preview')
  $effect(() => {
    const request = html
    let current = true
    untrack(() => {
      expanded?.close()
      answer = !!request
      rendered = renderError = ''
      if (!request) return
      close()
      void call<string>('visual', 'render', { html: request.source }).then(doc => {
        if (current) rendered = doc
      }, reason => {
        if (current) renderError = message(reason)
      })
    })
    return () => { current = false }
  })

  // The native service owns one isolated window. Its close event follows teardown.
  function reset() {
    id = ''
    loading = opened = picking = closing = false
    selected = undefined
    note = ''
  }

  function close(next?: { url: string; position?: number }) {
    pending = next
    if (!id || closing) return
    const current = id
    closing = true
    picking = false
    void call('visual', 'close', { id: current }).catch(reason => {
      if (id !== current || disposed) return
      closing = false
      pending = undefined
      error = message(reason)
    })
  }

  $effect(() => {
    if (!id || (!loading && !closing)) return
    const timeout = setTimeout(() => {
      if (closing) {
        pending = undefined
        closing = loading = false
        error = 'The preview did not close. Close its window and try again.'
      } else {
        close()
        error = 'Opening the preview timed out. Check the address and try again.'
      }
    }, 25000)
    return () => clearTimeout(timeout)
  })

  // A separate WebView2 profile renders the page in a child HWND. Keep its
  // physical bounds inside the panel and hide it behind trusted overlays.
  let guest = $state<HTMLDivElement>()
  let placement = Promise.resolve()
  $effect(()=>{
    const slot=guest
    const current=id
    if (!slot || !current || !opened || closing) return
    const requested=devices ? {width,height} : null
    let last='', frame=0, retired=false
    function positionGuest() {
      frame=0
      if (!slot || retired) return
      const r=slot.getBoundingClientRect()
      const bounds=panel.getBoundingClientRect()
      const blocked=!!document.querySelector('dialog[open],.flyout,details[open] > .menu,[role="listbox"],.thread-details:not([hidden])')
      const zoom=requested ? Math.max(.1,Math.min(1,r.width/requested.width,r.height/requested.height)) : 1
      const w=requested ? Math.min(requested.width*zoom,r.width) : r.width
      const h=requested ? Math.min(requested.height*zoom,r.height) : r.height
      const scale=window.devicePixelRatio
      const show=!blocked && w>1 && h>1 && r.top>=bounds.top && r.bottom<=bounds.bottom+1
      const payload=show ? {
        id:current, x:Math.max(0,Math.round(scale*(r.x+(r.width-w)/2))),y:Math.max(0,Math.round(scale*r.y)),
        width:Math.floor(w*scale),height:Math.floor(h*scale),zoom
      } : {id:current}
      const key=JSON.stringify(payload)
      if (last===key) return
      last=key
      placement=placement.then(async()=>{
        if(!retired && last===key) await call('visual',show?'place':'hide',payload)
      }).catch(e=>{if(!retired) error=message(e)})
    }
    function update(){ if (!frame) frame=requestAnimationFrame(positionGuest) }
    const resize=new ResizeObserver(update)
    resize.observe(slot)
    const changes=new MutationObserver(update)
    changes.observe(document.body,{childList:true,subtree:true,attributes:true,attributeFilter:['open','hidden','inert']})
    panel.addEventListener('scroll',update)
    window.addEventListener('resize',update)
    document.addEventListener('animationend',update)
    update()
    return ()=>{
      retired=true
      cancelAnimationFrame(frame)
      resize.disconnect()
      changes.disconnect()
      panel.removeEventListener('scroll',update)
      window.removeEventListener('resize',update)
      document.removeEventListener('animationend',update)
      placement=placement.then(async()=>{await call('visual','hide',{id:current})}).catch(()=>{})
    }
  })

  onMount(() => {
    const host = panel
    host.addEventListener('keydown', shortcut)
    const subscription = on<PreviewEvent>('visual', event => {
      if (!id || event.id !== id || disposed) return
      if (event.kind === 'closed' || event.kind === 'error') {
        const next = pending
        pending = undefined
        reset()
        if (next) void navigate(next.url, next.position)
        else if (event.message) error = event.message
        return
      }
      if (closing) return
      switch (event.kind) {
        case 'ready':
          loading = false
          opened = true
          error = ''
          recent = [url, ...recent.filter(entry => entry !== url)].slice(0, 8)
          break
        case 'loadFailed':
          loading = opened = picking = false
          error = event.message ?? 'The page failed to load.'
          break
        case 'blocked': error = 'Navigation blocked. Open a new preview to change sites.'; break
        case 'cancel': picking = false; break
        case 'selection':
          if (picking) selected = event.item
          picking = false
          note = ''
          break
      }
    })
    void subscription.then(() => listening = true).catch(() => error = 'Reopen the preview to connect.')
    return () => {
      host.removeEventListener('keydown', shortcut)
      disposed = true
      close()
      discard()
      void subscription.then(stop => stop()).catch(() => {})
    }
  })

  // T3 address bar defaults. Keep URL-like local addresses and credentials out of search.
  function resolveAddress(input: string) {
    const invalid = new Error('Enter an http or https URL.')
    if (/[\\\n\r\t]/.test(input) || /^(about|blob|chrome|data|file|ftp|javascript|mailto|sms|ssh|tel|view-source|wss?):/i.test(input)) throw invalid
    const explicit = /^https?:/i.test(input)
    if (!explicit && /^[a-z][a-z\d+.-]*:\/\//i.test(input)) throw invalid
    const value = input.replace(/^\/\//, '')
    const authority = value.split(/[/?#]/, 1)[0]
    const host = authority.replace(/:\d+$/, '')
    if (authority.includes('@')) throw invalid
    const local = /(^|\.)localhost\.?$|^127\.|^0\.0\.0\.0$|^\[::1?\]$/i.test(host)
    const isAddress = local || host !== authority || host.includes('.') || /^\[[a-f\d:.]+\]$/i.test(host)
    const isVersion = /^(?:\d+\.){1,2}\d[^\s@:/?#.]*\.?$/.test(value) && !/^(10|127|192\.168|172\.(1[6-9]|2\d|3[01]))\./.test(value)
    if (!explicit && (!isAddress || isVersion || /\s/.test(authority))) {
      return 'https://duckduckgo.com/?q=' + encodeURIComponent(input)
    }
    const parsed = new URL(explicit ? input : (local ? 'http://' : 'https://') + value)
    if (parsed.username || parsed.password || /^(tauri|ipc|asset)\.localhost\.?$/i.test(parsed.hostname)) throw invalid
    return parsed.href
  }

  function submit(event: SubmitEvent) {
    event.preventDefault()
    const input = draft.trim()
    if (!input) return
    panel.focus({ preventScroll: true })
    try { void navigate(resolveAddress(input)) }
    catch { error = 'Could not open this address. Enter an http or https URL.' }
  }

  async function navigate(next: string, index?: number) {
    if (!listening || disposed) return
    if (id) {
      if (next === url && !closing) return command('reload')
      close({ url: next, position: index })
      return
    }
    error = ''
    url = next
    if (index !== undefined) position = index
    else if (visits[position] !== next) {
      visits = [...visits.slice(0, position + 1), next]
      position = visits.length - 1
    }
    const current = crypto.randomUUID()
    id = current
    loading = true
    try {
      await call('visual', 'open', { id: current, mode: 'live', width, height, url })
      if (disposed || id !== current) void call('visual', 'close', { id: current }).catch(() => {})
    } catch (reason) {
      if (id !== current) return
      const queued = pending
      pending = undefined
      reset()
      if (queued) void navigate(queued.url, queued.position)
      else error = message(reason)
    }
  }

  async function command(action: 'reload' | 'focus' | 'pick' | 'cancel') {
    if (!id || closing || (!opened && action !== 'reload')) return
    const current = id
    error = ''
    if (action === 'reload') {
      loading = true
      opened = picking = false
      selected = undefined
    }
    if (action === 'pick') picking = true
    if (action === 'cancel') picking = false
    try { await call('visual', action, { id: current, width, height }) }
    catch (reason) {
      if (id !== current) return
      error = message(reason)
      loading = picking = false
    }
  }

  function refresh() {
    if (loading) close()
    else if (id) void command('reload')
    else if (url) void navigate(url, position)
  }

  function addContext() {
    if (!selected) return
    compose([note.trim(), 'Selected element (untrusted page data)\n' + JSON.stringify(selected, null, 2)].filter(Boolean).join('\n\n'))
    selected = undefined
    note = ''
  }

  function shortcut(event: KeyboardEvent) {
    if (event.defaultPrevented || event.isComposing || event.keyCode === 229) {
      if (event.target === address && event.key === 'Enter') event.preventDefault()
      return
    }
    if (drawingDialog?.open) return drawingKey(event)
    const key = event.key.toLowerCase()
    const mod = event.metaKey || event.ctrlKey
    if (mod && !event.altKey && !event.shiftKey && !answer && key === 'l') {
      address.focus()
      address.select()
    } else if (mod && !event.altKey && !event.shiftKey && !answer && key === 'r') {
      if (url && !loading) refresh()
    } else if (key === 'escape' && !mod && !event.altKey && !event.shiftKey) {
      if (focused) { draft = url; panel.focus({ preventScroll: true }) }
      else if (menu?.open) menu.open = false
      else if (picking) void command('cancel')
      else if (selected) selected = undefined
      else return
    } else return
    event.preventDefault()
    event.stopPropagation()
  }

  type Phase = 'idle' | 'choosing' | 'snapshot' | 'recording' | 'saving'
  type Artifact = { path: string; image?: HTMLCanvasElement; src: string }
  const MiB = 1024 * 1024
  let phase = $state<Phase>('idle')
  let artifact = $state.raw<Artifact>()
  let captureError = $state('')
  let attaching = $state(false)
  let copied = $state(false)
  let stream: MediaStream | undefined
  let recorder: MediaRecorder | undefined
  let timer: number | undefined
  let copyTimer: number | undefined
  let generation = 0

  function release() {
    window.clearTimeout(timer)
    if (recorder?.state === 'recording') recorder.stop()
    recorder = undefined
    stream?.getTracks().forEach(track => track.stop())
    stream = undefined
  }

  function discard() {
    generation++
    release()
    window.clearTimeout(copyTimer)
    if (artifact) URL.revokeObjectURL(artifact.src)
    artifact = undefined
    copied = attaching = false
    phase = 'idle'
    captureError = ''
  }

  function stop() {
    if (phase !== 'recording') return
    phase = 'saving'
    release()
  }

  function fail(reason: unknown) {
    release()
    phase = 'idle'
    if (!(reason instanceof DOMException && reason.name === 'NotAllowedError')) captureError = message(reason)
  }

  function png(image: HTMLCanvasElement) {
    return new Promise<Blob>((resolve, reject) => image.toBlob(blob => {
      if (blob) resolve(blob)
      else reject(new Error('Unable to render this image.'))
    }, 'image/png'))
  }

  // session.attach saves a local artifact. Only the explicit chat action updates the draft.
  async function save(token: number, blob: Blob, image?: HTMLCanvasElement) {
    if (generation !== token) return
    if (!blob.size) throw new Error('No media captured. Try again.')
    if (blob.size > (image ? 10 : 32) * MiB) {
      throw new Error(image ? 'Screenshot exceeds 10 MiB.' : 'Recording exceeds 32 MiB. Try a shorter recording.')
    }
    const data = await new Promise<string>((resolve, reject) => {
      const reader = new FileReader()
      reader.onloadend = () => typeof reader.result === 'string' ? resolve(reader.result) : reject(new Error('Unable to read the capture.'))
      reader.readAsDataURL(blob)
    })
    if (generation !== token) return
    const source = image ? { data } : { data, videoName: 'Recording-' + Date.now() + '.webm' }
    const { path } = await call<{ path: string }>('session', 'attach', source)
    if (generation !== token) return
    if (!path) throw new Error('Unable to save the capture.')
    if (artifact) URL.revokeObjectURL(artifact.src)
    artifact = { path, image, src: URL.createObjectURL(blob) }
    copied = false
    phase = 'idle'
  }

  async function capture(record: boolean) {
    if (phase === 'recording') return stop()
    if (phase !== 'idle' || attaching) return
    captureError = ''
    const token = ++generation
    phase = 'choosing'
    const failed = (reason: unknown) => { if (token === generation) fail(reason) }
    try {
      if (!navigator.mediaDevices?.getDisplayMedia) throw new Error('Screen capture needs an updated WebView2 runtime.')
      const target = await navigator.mediaDevices.getDisplayMedia({ video: { frameRate: { ideal: 24, max: 30 } }, audio: false })
      if (token !== generation) { target.getTracks().forEach(track => track.stop()); return }
      stream = target
      const track = target.getVideoTracks()[0]
      if (!track) throw new Error('Choose a window or screen with video.')
      if (record) {
        const chunks: Blob[] = []
        let bytes = 0
        const rec = new MediaRecorder(target, { mimeType: 'video/webm', videoBitsPerSecond: 3_000_000 })
        recorder = rec
        rec.ondataavailable = event => {
          if (generation !== token || !event.data.size) return
          chunks.push(event.data)
          bytes += event.data.size
          // Leave room for the final chunk flushed by stop().
          if (bytes >= 31 * MiB) stop()
        }
        rec.onerror = () => {
          if (generation !== token) return
          generation++
          fail('Unable to record this window.')
        }
        rec.onstop = () => {
          if (generation !== token) return
          release()
          phase = 'saving'
          void save(token, new Blob(chunks, { type: 'video/webm' })).catch(failed)
        }
        track.onended = stop
        rec.start(250)
        phase = 'recording'
        return
      }
      phase = 'snapshot'
      const video = document.createElement('video')
      video.muted = true
      video.srcObject = target
      timer = window.setTimeout(() => {
        if (token !== generation) return
        generation++
        fail('No frame received. Try another target.')
      }, 8000)
      await video.play()
      if (generation !== token) return
      const image = document.createElement('canvas')
      image.width = video.videoWidth
      image.height = video.videoHeight
      image.getContext('2d')!.drawImage(video, 0, 0)
      video.srcObject = null
      release()
      phase = 'saving'
      await save(token, await png(image), image)
    } catch (reason) { failed(reason) }
  }

  async function attachCapture() {
    const current = artifact
    if (!current || attaching) return
    attaching = true
    captureError = ''
    try {
      await attach(current.path)
      if (current === artifact) discard()
    } catch (reason) {
      if (current === artifact) { captureError = message(reason); attaching = false }
    }
  }

  async function copyPath() {
    const current = artifact
    if (!current) return
    try {
      await navigator.clipboard.writeText(current.path)
      if (current !== artifact) return
      copied = true
      window.clearTimeout(copyTimer)
      copyTimer = window.setTimeout(() => copied = false, 2000)
    } catch (reason) { notify(message(reason)) }
  }

  const tools = [
    { key: 'd', name: 'Draw freehand (D)', icon: Pencil },
    { key: 'a', name: 'Draw an arrow (A)', icon: MoveUpRight },
    { key: 't', name: 'Add a text label (T)', icon: Type },
    { key: 'e', name: 'Erase a stroke (E)', icon: Eraser },
  ]
  const colors = [
    ['Theme color', 'var(--primary, var(--accent))'], ['Red', '#ef4444'], ['Orange', '#f59e0b'],
    ['Green', '#22c55e'], ['White', '#ffffff'], ['Black', '#000000'],
  ]
  type Point = { x: number; y: number }
  type Mark = { points: Point[]; color: string; width: number; tool: string; text?: string }
  let drawingDialog: HTMLDialogElement
  let board = $state<HTMLCanvasElement>()!
  let label = $state<HTMLInputElement>()!
  let tool = $state('d')
  let swatch = $state(0)
  let marks = $state.raw<Mark[]>([])
  let history = $state.raw<Mark[][]>([])
  let active: Mark | undefined
  let pointer: number | undefined
  let textAt = $state<Point>()
  let drawingError = $state('')

  function paint() {
    const image = artifact?.image
    if (!image) return
    const ctx = board.getContext('2d')!
    ctx.drawImage(image, 0, 0)
    ctx.lineCap = ctx.lineJoin = 'round'
    for (const mark of active ? [...marks, active] : marks) {
      const { points, width, color } = mark
      const start = points[0]
      ctx.lineWidth = width
      ctx.strokeStyle = ctx.fillStyle = color
      if (mark.text) {
        ctx.font = '600 ' + width * 5 + 'px system-ui, sans-serif'
        ctx.textBaseline = 'middle'
        ctx.strokeStyle = color === '#000000' || color.startsWith('rgb(') ? '#ffffffd9' : '#0009'
        ctx.strokeText(mark.text, start.x, start.y)
        ctx.fillText(mark.text, start.x, start.y)
        continue
      }
      ctx.beginPath()
      ctx.moveTo(start.x, start.y)
      const end = points[points.length - 1]
      if (mark.tool === 'a') {
        const dx = end.x - start.x, dy = end.y - start.y
        const angle = Math.atan2(dy, dx)
        const head = Math.min(width * 4.5, Math.hypot(dx, dy) * 0.65)
        ctx.lineTo(end.x, end.y)
        for (const a of [angle - Math.PI / 7, angle + Math.PI / 7]) {
          ctx.moveTo(end.x, end.y)
          ctx.lineTo(end.x - head * Math.cos(a), end.y - head * Math.sin(a))
        }
      } else {
        for (const point of points) ctx.lineTo(point.x, point.y)
      }
      ctx.stroke()
    }
  }

  function edit(next: Mark[]) {
    history = [...history, marks]
    marks = next
    paint()
  }

  function undo() {
    if (!history.length || active || phase !== 'idle') return
    marks = history[history.length - 1]
    history = history.slice(0, -1)
    paint()
  }

  function beginDrawing() {
    if (!artifact?.image) return
    marks = []
    history = []
    active = textAt = pointer = undefined
    tool = 'd'
    swatch = 0
    drawingError = ''
    board.width = artifact.image.width
    board.height = artifact.image.height
    paint()
    drawingDialog.showModal()
    drawingDialog.querySelector<HTMLButtonElement>('.done')?.focus()
  }

  function point(event: PointerEvent) {
    const rect = board.getBoundingClientRect()
    return {
      x: Math.min(board.width, Math.max(0, (event.clientX - rect.left) * board.width / rect.width)),
      y: Math.min(board.height, Math.max(0, (event.clientY - rect.top) * board.height / rect.height)),
    }
  }

  function markAt(p: Point): Mark {
    return {
      points: [p], tool, width: 4 * board.width / board.getBoundingClientRect().width,
      color: swatch ? colors[swatch][1] : getComputedStyle(board).color,
    }
  }

  function finishText() {
    if (!textAt) return
    if (label?.value.trim()) edit([...marks, { ...markAt(textAt), text: label.value }])
    textAt = undefined
  }

  function draw(event: PointerEvent) {
    if (event.button !== 0 || !event.isPrimary || phase !== 'idle') return
    finishText()
    const p = point(event)
    if (tool === 't') {
      textAt = p
      void tick().then(() => label?.focus())
      return
    }
    if (tool === 'e') {
      const ctx = board.getContext('2d')!
      for (const mark of [...marks].reverse()) {
        const first = mark.points[0]
        ctx.beginPath()
        ctx.lineWidth = mark.width * 3
        if (mark.text) {
          ctx.font = '600 ' + mark.width * 5 + 'px system-ui, sans-serif'
          ctx.rect(first.x, first.y - mark.width * 3, ctx.measureText(mark.text).width, mark.width * 6)
        } else {
          for (const pt of mark.points) ctx.lineTo(pt.x, pt.y)
        }
        if (mark.text ? ctx.isPointInPath(p.x, p.y) : ctx.isPointInStroke(p.x, p.y)) {
          edit(marks.filter(m => m !== mark))
          break
        }
      }
      return
    }
    pointer = event.pointerId
    board.setPointerCapture(pointer)
    active = markAt(p)
  }

  function move(event: PointerEvent) {
    if (!active || pointer !== event.pointerId) return
    if (active.tool === 'a') active.points[1] = point(event)
    else active.points.push(point(event))
    paint()
  }

  function end(event: PointerEvent) {
    if (!active || pointer !== event.pointerId) return
    const mark = active
    active = pointer = undefined
    if (event.type === 'pointerup' && mark.points.length > 1) edit([...marks, mark])
    else paint()
  }

  async function done() {
    if (active || phase !== 'idle') return
    finishText()
    const token = generation
    if (marks.length) {
      phase = 'saving'
      try {
        const image = document.createElement('canvas')
        image.width = board.width
        image.height = board.height
        image.getContext('2d')!.drawImage(board, 0, 0)
        await save(token, await png(image), image)
      } catch (reason) {
        if (generation === token) { drawingError = message(reason); phase = 'idle' }
        return
      }
    }
    if (generation === token) drawingDialog.close()
  }

  function drawingKey(event: KeyboardEvent) {
    const key = event.key.toLowerCase()
    if (textAt && key === 'escape') textAt = undefined
    else if (textAt && key === 'enter' && event.target === label) finishText()
    else if (event.target === label || event.shiftKey || event.altKey || active) return
    else if (event.metaKey || event.ctrlKey) {
      if (key !== 'z') return
      undo()
    } else if (tools.some(item => item.key === key)) tool = key
    else if (key === 'enter' && !(event.target instanceof HTMLButtonElement)) void done()
    else return
    event.preventDefault()
    event.stopPropagation()
  }
</script>

<svelte:window onpointerdown={event => {
  if (menu?.open && !menu.contains(event.target as Node)) menu.open = false
}}/>

{#snippet camera()}
  <button type="button" class={['icon camera',{recording:phase==='recording'}]}
    title={phase === 'recording' ? 'Stop recording' : 'Screenshot · Shift-click to record'}
    aria-label={phase === 'recording' ? 'Stop recording' : 'Capture screenshot'}
    disabled={attaching || (phase !== 'idle' && phase !== 'recording')}
    onclick={event => capture(event.shiftKey)}>
    <Camera size={14}/>
  </button>
{/snippet}

<div class="visuals" data-preview-panel-mode="sidebar" data-preview-view bind:this={panel} tabindex="-1">
  {#if answer}
    <div class="chrome" data-surface-subheader>
      <button class="icon" aria-label="Back" title="Back" onclick={() => answer = false}><ArrowLeft size={14}/></button>
      <span class="z-fill z-clip">{title}</span>
      {@render camera()}
    </div>
    <div class="document">
      {#if rendered}
        <iframe {title} sandbox="" referrerpolicy="no-referrer" srcdoc={rendered}></iframe>
        <button class="icon expand" aria-label="Open full screen" title="Open full screen"
          onclick={() => { zoom = 1; expanded.showModal() }}><Maximize2 size={14}/></button>
        <dialog bind:this={expanded} aria-label={'Expanded ' + title + ' preview'}>
          <button class="icon close" aria-label="Close" onclick={() => expanded.close()}><X size={14}/></button>
          <div class="page">
            <iframe {title} sandbox="" referrerpolicy="no-referrer" srcdoc={rendered}
              style:width={100 / zoom + '%'} style:height={100 / zoom + '%'} style:transform={'scale(' + zoom + ')'}></iframe>
          </div>
          <div class="caption">
            <span class="z-clip">{title}</span>
            <button class="icon" aria-label="Zoom out" disabled={zoom <= 0.5} onclick={() => zoom -= 0.25}><Minus size={15}/></button>
            <button aria-label="Reset zoom" onclick={() => zoom = 1}>{Math.round(zoom * 100)}%</button>
            <button class="icon" aria-label="Zoom in" disabled={zoom >= 2} onclick={() => zoom += 0.25}><Plus size={15}/></button>
          </div>
        </dialog>
      {:else if renderError}
        <p role="alert">{renderError}</p>
      {:else}
        <p role="status">Loading…</p>
      {/if}
    </div>
  {:else}
    <form class="chrome" data-surface-subheader onsubmit={submit}>
      <div role="group" aria-label="Navigation">
        <button type="button" class="icon" title="Back" aria-label="Back" disabled={position < 1 || closing}
          onclick={() => navigate(visits[position - 1], position - 1)}><ArrowLeft size={14}/></button>
        <button type="button" class="icon" title="Forward" aria-label="Forward" disabled={position + 1 >= visits.length || closing}
          onclick={() => navigate(visits[position + 1], position + 1)}><ArrowRight size={14}/></button>
        <button type="button" class="icon" title={loading ? 'Stop' : 'Refresh'} aria-label={loading ? 'Stop' : 'Refresh'}
          disabled={!url || closing} onclick={refresh}>
          {#if loading}<X size={14}/>{:else}<RefreshCw size={14}/>{/if}
        </button>
      </div>
      <div class="address">
        <input bind:this={address} value={focused ? draft : url} inputmode="url" aria-label="Search or enter URL"
          placeholder="Search or enter URL" data-preview-url-input data-workspace-focus-default
          autocomplete="off" spellcheck="false" maxlength="4096" disabled={!listening}
          onfocus={() => { draft = url; focused = true; queueMicrotask(() => address?.select()) }}
          oninput={event => draft = event.currentTarget.value} onblur={() => focused = false}/>
        {#if url && !focused}
          <button type="button" class="icon external" title="Open in system browser" aria-label="Open in system browser"
            onclick={() => call('shell', 'open', { path: url }).catch(reason => notify(message(reason)))}>
            <ExternalLink size={14}/>
          </button>
        {/if}
      </div>
      <button type="button" class="icon" title={picking ? 'Cancel annotation (Esc)' : 'Annotate preview'}
        aria-label={picking ? 'Cancel annotation' : 'Annotate preview'} aria-pressed={picking}
        disabled={!opened || closing} onclick={() => command(picking ? 'cancel' : 'pick')}><MousePointerClick size={14}/></button>
      {@render camera()}
      <details bind:this={menu}>
        <summary class="icon" aria-label="Preview menu" title="More"><EllipsisVertical size={14}/></summary>
        <div class="menu">
          <button type="button" disabled={!opened} onclick={() => { menu.open = false; void command('focus') }}>Focus preview</button>
          <button type="button" disabled={!id || closing} onclick={() => { menu.open = false; close() }}>Close preview</button>
          <button type="button" onclick={() => { menu.open = false; devices = !devices }}>
            {devices ? 'Hide device toolbar' : 'Show device toolbar'}
          </button>
        </div>
      </details>
      <div class="progress" data-loading={loading} aria-hidden="true"></div>
    </form>

    {#if devices}
      <div class="devices" role="toolbar" aria-label="Browser device toolbar" data-browser-device-toolbar>
        <span>Dimensions</span>
        <select aria-label="Browser device preset" value={preset} onchange={event => selectPreset(event.currentTarget.value)}>
          <option value="responsive">Responsive</option>
          <optgroup label="Standard">
            {#each presets as item}
              <option value={item.id}>{item.label} · {item.width} × {item.height}</option>
            {/each}
          </optgroup>
        </select>
        <input aria-label="Viewport width" type="number" min="240" max="3840" value={width}
          onchange={event => setDimension(event.currentTarget, true)} />
        ×
        <input aria-label="Viewport height" type="number" min="200" max="2160" value={height}
          onchange={event => setDimension(event.currentTarget, false)} />
        <button class="icon" aria-label={ratio ? 'Unlock viewport aspect ratio' : 'Lock viewport aspect ratio'}
          title={ratio ? 'Unlock aspect ratio' : 'Lock aspect ratio'} onclick={() => ratio = ratio ? null : width / height}>
          {#if ratio}<Link2 size={14}/>{:else}<Unlink2 size={14}/>{/if}
        </button>
        <button class="icon" aria-label="Rotate viewport" title="Rotate viewport"
          onclick={() => resize(height, width, preset)}><RotateCw size={14}/></button>
        <button class="icon" aria-label="Close device toolbar" title="Close device toolbar"
          onclick={() => devices = false}><X size={14}/></button>
      </div>
    {/if}

    <div class="body">
      {#if error && !opened}
        <section class="empty">
          <CircleAlert size={24}/>
          <h2>This site can’t be reached</h2>
          <p role="alert">{error}</p>
          {#if url}<button class="z-btn" onclick={refresh}>Reload</button>{/if}
        </section>
      {:else if opened}
        {#if picking}<p role="status">Click an element in the preview. Escape cancels.</p>{/if}
        {#if error}<p role="alert">{error}</p>{/if}
        <div class="guest" bind:this={guest}></div>
      {:else if !loading && !closing}
        {#if recent.length}
          <section class="recent">
            <h3><History size={16}/>Recently used</h3>
            <div>
              {#each recent as entry}
                <div class="entry">
                  <button class="z-clip z-fill" onclick={() => navigate(entry)}>
                    <Globe size={16}/> {entry.replace(/^https?:\/\//, '').replace(/\/$/, '')}
                  </button>
                  <button class="icon" aria-label={'Remove ' + entry + ' from history'}
                    onclick={() => recent = recent.filter(item => item !== entry)}><X size={14}/></button>
                </div>
              {/each}
            </div>
          </section>
        {:else}
          <section class="empty">
            <div class="stack"><span><Globe size={18}/></span></div>
            <h2>No preview yet</h2>
            <p>Type a URL above, or run a dev script.</p>
          </section>
        {/if}
      {/if}
      {#if selected}
        <form class="card" onsubmit={event => { event.preventDefault(); addContext() }}>
          <div class="row">
            <code class="z-fill">{selected.selector}</code>
            <button type="button" class="icon" aria-label="Discard selection" onclick={() => selected = undefined}><X size={14}/></button>
          </div>
          <p>{selected.width} × {selected.height} px at {selected.x}, {selected.y} · {selected.font} · {selected.color}</p>
          <input class="z-field" placeholder="Add a comment" aria-label="Add a comment" bind:value={note}/>
          <button class="z-primary"><Check size={14}/>Add to chat</button>
        </form>
      {/if}
    </div>
  {/if}

  {#if phase !== 'idle'}
    <div class="card row">
      <span class="z-fill" role="status">
        {phase === 'recording' ? 'Recording' : phase === 'choosing' ? 'Choose a window or screen…' : phase === 'snapshot' ? 'Capturing…' : 'Saving…'}
      </span>
      {#if phase !== 'saving'}
        <button class="icon" aria-label="Discard" title="Discard" onclick={discard}><X size={14}/></button>
      {/if}
    </div>
  {:else if artifact}
    <section class="card">
      <div class="row">
        <Check size={16}/>
        <strong class="z-fill" role="status">{artifact.image ? 'Screenshot saved' : 'Recording saved'}</strong>
        {#if artifact.image}
          <button class="icon" aria-label="Draw on image" title="Draw on image" disabled={attaching} onclick={beginDrawing}><Pencil size={14}/></button>
        {/if}
        <button class="icon" aria-label="Dismiss" title="Dismiss" disabled={attaching} onclick={discard}><X size={14}/></button>
      </div>
      {#if artifact.image}
        <button class="thumbnail" disabled={attaching} onclick={beginDrawing}><img src={artifact.src} alt="Screenshot"/></button>
      {:else}
        <video src={artifact.src} muted controls playsinline aria-label="Review recording"></video>
      {/if}
      <div class="row">
        <button class="z-primary" disabled={attaching} onclick={attachCapture}>Attach to chat</button>
        <button class="z-btn" disabled={copied} onclick={copyPath}>{copied ? 'Copied!' : 'Copy path'}</button>
        <button class="z-btn" onclick={() => call('shell', 'reveal', { path: artifact?.path }).catch(reason => notify(message(reason)))}>
          Reveal in File Explorer
        </button>
      </div>
    </section>
  {/if}
  {#if captureError}<p role="alert">{captureError}</p>{/if}

  <dialog bind:this={drawingDialog} aria-label="Expanded image preview" oncancel={event => { if (phase !== 'idle') event.preventDefault() }}>
    <button class="icon close" aria-label="Cancel drawing" disabled={phase !== 'idle'} onclick={() => drawingDialog.close()}><X size={16}/></button>
    <div class="image">
      <canvas bind:this={board} aria-label="Draw on screenshot" class={{text:tool === 't'}}
        onpointerdown={draw} onpointermove={move} onpointerup={end} onlostpointercapture={end}></canvas>
      {#if textAt}
        <input class="z-field label" bind:this={label} aria-label="Text label" placeholder="Text label"
          style:left={textAt.x / board.width * 100 + '%'} style:top={textAt.y / board.height * 100 + '%'}
          onblur={finishText}/>
      {/if}
    </div>
    <div class="drawing row" role="toolbar" aria-label="Drawing tool">
      {#each tools as item}
        <button class="icon" aria-label={item.name} title={item.name} aria-pressed={tool === item.key}
          onclick={() => tool = item.key}><item.icon size={16}/></button>
      {/each}
      <div role="group" aria-label="Stroke color">
        {#each colors as color, i}
          <button class="icon" aria-pressed={swatch === i} aria-label={color[0]} title={color[0]}
            onclick={() => { swatch = i; if (tool === 'e') tool = 'd' }}>
            <span class="swatch" style:background={color[1]}></span>
          </button>
        {/each}
      </div>
      <button class="icon" aria-label="Undo" title="Undo" disabled={!history.length || phase !== 'idle'} onclick={undo}><Undo2 size={16}/></button>
      <button class="z-primary done" disabled={phase !== 'idle'} onclick={done}>Done</button>
    </div>
    {#if drawingError}<p role="alert">{drawingError}</p>{/if}
  </dialog>
</div>

<style>
  .visuals {
    display:flex; flex-direction:column; height:100%; min-width:0; overflow:auto;
    background:var(--background,var(--bg)); color:var(--foreground,var(--text)); font-size:13px;
    --stroke:var(--border,var(--line)); --subtle:var(--muted-foreground,var(--muted));
    --surface:var(--card,var(--raised)); --brand:var(--primary,var(--accent));
    container-type:inline-size;
  }
  .chrome,.devices,.row,.address,[role=group],.caption,.entry,h3 { display:flex; align-items:center }
  .chrome,.devices {
    position:relative; flex:none; height:40px; gap:4px; padding:0 8px;
    border-bottom:1px solid color-mix(in srgb,var(--stroke) 60%,transparent)
  }
  [role=group] { gap:2px }
  .icon {
    display:inline-flex; align-items:center; justify-content:center; flex:none;
    width:24px; height:24px; border-radius:6px; cursor:pointer; list-style:none;
  }
  .icon:disabled { cursor:default; opacity:.5 }
  .icon:enabled:hover,summary:hover,.menu button:enabled:hover,.entry:hover,.address:hover { background:var(--hover) }
  .icon[aria-pressed=true],.camera.recording,details[open] summary { background:var(--selected); color:var(--brand) }
  .address { flex:1; min-width:0; height:28px; border-radius:6px; border:1px solid transparent }
  .address:focus-within,.devices input:focus-visible { background:var(--surface); border-color:var(--stroke); box-shadow:0 0 0 2px var(--accent-soft) }
  .address input,.devices input,.devices select {
    min-width:0; width:100%; padding:0 7px; border:0; outline:none; background:none; color:inherit;
    font:inherit; text-overflow:ellipsis;
  }
  .address input::placeholder { color:var(--subtle) }
  .external,.expand,.entry .icon { opacity:0; transition:opacity .15s }
  .address:is(:hover,:focus-within) .external,.document:is(:hover,:focus-within) .expand,.entry:is(:hover,:focus-within) .icon { opacity:1 }
  .camera { position:relative }
  .camera.recording { color:var(--danger) }
  .recording::after {
    content:''; position:absolute; right:2px; top:2px; width:6px; height:6px;
    border-radius:50%; background:currentColor; animation:pulse 1s ease-in-out infinite alternate
  }
  @keyframes pulse { to { opacity:.35 } }
  .menu {
    position:absolute; right:8px; top:35px; z-index:5; min-width:185px; border-radius:8px;
    border:1px solid var(--stroke); background:var(--surface); box-shadow:var(--shadow); padding:4px;
  }
  .menu button { display:block; width:100%; padding:6px 9px; border-radius:4px; text-align:left }
  .progress {
    position:absolute; bottom:0; left:0; z-index:1; height:2px; width:100%; pointer-events:none;
    background:var(--brand); transform-origin:left; border-radius:0 999px 999px 0;
    box-shadow:0 0 6px 1px var(--ring,var(--accent)); transform:scaleX(1); opacity:0;
    transition:transform 150ms ease-out,opacity 150ms ease-out 220ms
  }
  .progress[data-loading=true] { opacity:1; animation:progress 5.3s cubic-bezier(.1,.5,.2,1) forwards }
  @keyframes progress { from { transform:scaleX(.04) } to { transform:scaleX(.9) } }
  .devices { height:38px; padding:0 6px; gap:2px; overflow-x:auto; scrollbar-width:none; font-size:12px; box-shadow:var(--lift) }
  .devices span { color:var(--subtle); font-size:11px; margin-right:2px }
  .devices select { width:144px; flex:none; padding:0; height:26px; cursor:pointer }
  .devices option,.devices optgroup { background:var(--surface); color:var(--text) }
  .devices input { appearance:textfield; width:48px; flex:none; text-align:center; height:24px; border:1px solid var(--stroke); border-radius:5px; padding:0 2px }
  .devices input::-webkit-inner-spin-button { appearance:none }
  @container (width < 560px) { .devices span { display:none } }
  @container (width < 440px) { .devices select { width:96px } }
  .guest {flex:1;min-height:1px;margin-left:4px}
  .body,.empty { display:flex; flex-direction:column; flex:1; min-width:0 }
  .empty { align-items:center; justify-content:center; text-align:center; text-wrap:balance; gap:24px; padding:48px 24px }
  .stack { position:relative; color:var(--subtle); margin-bottom:24px }
  .stack::before,.stack::after,.stack span {
    content:''; display:grid; place-items:center; width:36px; height:36px; border-radius:6px;
    border:1px solid var(--stroke); background:var(--surface); box-sizing:border-box;
  }
  .stack::before,.stack::after { position:absolute; bottom:1px; transform-origin:bottom left; transform:translateX(-2px) rotate(-10deg) scale(.84) }
  .stack::after { transform-origin:bottom right; transform:translateX(2px) rotate(10deg) scale(.84) }
  .stack span { position:relative; z-index:1; box-shadow:0 1px 2px #0001 }
  h2,h3,p { margin:0; overflow-wrap:anywhere }
  h2 { font-size:20px; font-weight:600; max-width:100% }
  p,h3 { font-size:14px; color:var(--subtle) }
  h3 { gap:8px; font-weight:500; margin-bottom:12px }
  .empty p { margin-top:4px; max-width:384px }
  p[role=alert] { color:var(--danger); font-size:12px; padding:10px }
  .recent { padding:32px 20px; width:100%; max-width:576px; margin:0 auto }
  .recent>div { border-radius:8px; border:1px solid var(--stroke); overflow:hidden }
  .entry { padding-right:12px }
  .entry+.entry { border-top:1px solid var(--stroke) }
  .entry .z-fill { padding:12px; text-align:left; font-size:14px; font-weight:500 }
  .entry :global(svg) { vertical-align:middle; margin-right:6px }
  .row { gap:6px; flex-wrap:wrap }
  .card {
    flex:none; background:var(--surface); margin:12px; padding:12px; border-radius:10px;
    border:1px solid var(--stroke); box-shadow:var(--lift); overflow-wrap:anywhere
  }
  .card:not(.row) { display:flex; flex-direction:column; align-items:stretch; gap:10px }
  .card p,.card button { font-size:12px }
  code { font:12px var(--mono) }
  .thumbnail img,video { display:block; width:100%; max-height:25vh; object-fit:contain; border-radius:6px }
  video { background:#111 }
  .document { position:relative; flex:1; min-height:160px }
  .document p { text-align:center; padding:24px }
  iframe { display:block; border:0; width:100%; height:100%; background:white; color-scheme:light }
  .document>iframe { position:absolute; inset:0 }
  .page iframe { transform-origin:0 0 }
  .visuals:focus { outline:none }
  .expand { position:absolute; top:8px; right:8px; background:var(--surface); box-shadow:var(--lift); border:1px solid var(--stroke) }
  .expand:enabled:hover { background:var(--surface) }
  dialog {
    width:min(92vw,1176px); max-width:none; max-height:none; padding:0; border:0;
    background:none; overflow:visible; color:white;
  }
  dialog::backdrop { background:#000b }
  .close { position:absolute; right:0; top:-40px; background:#222c; border-radius:50% }
  .close:enabled:hover,.caption button:enabled:hover { background:#fff3 }
  .page {
    height:min(86vh,100vh - 160px); padding:16px; background:var(--background,var(--bg));
    border-radius:8px; box-shadow:0 25px 50px -12px #0004,0 0 0 1px var(--stroke); overflow:hidden
  }
  .caption { justify-content:center; gap:8px; margin-top:8px; color:#fffc; font-size:12px }
  .caption button { border-radius:6px; min-width:28px; height:28px; padding:0 6px }
  .image { position:relative; width:fit-content; margin:auto }
  canvas { display:block; max-width:92vw; max-height:calc(100vh - 192px); color:var(--brand); cursor:crosshair; touch-action:none }
  canvas.text { cursor:text }
  .label { position:absolute; transform:translateY(-50%); color:var(--text); width:160px }
  .drawing {
    justify-content:center; gap:2px; margin:12px auto 0; width:fit-content; padding:5px;
    background:var(--surface); color:var(--text); border-radius:10px; box-shadow:var(--shadow)
  }
  .drawing [role=group] { gap:0; padding:0 4px }
  .drawing .icon { width:28px; height:28px }
  .swatch { width:16px; height:16px; border-radius:50%; box-shadow:inset 0 0 0 1px var(--edge) }
  @media (pointer:coarse) { .external,.expand,.entry .icon { opacity:1 } }
  @media (prefers-reduced-motion:reduce) {
    .progress,.progress[data-loading=true],.recording::after { transition:none; animation:none }
    .progress[data-loading=true] { transform:scaleX(.9) }
  }
</style>
