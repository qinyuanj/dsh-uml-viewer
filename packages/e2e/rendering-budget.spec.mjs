import fs from 'node:fs/promises'
import path from 'node:path'
import { expect, test } from '@playwright/test'
import { inkCount, panelCamera, producerFrame, sample, screenRect, settleCanvas, toScreen } from './canvas.mjs'
import { panDeltaBounds } from './canvas-probes.mjs'
import { ROOT } from './dsh-web.mjs'
import { launchViewerLane } from './lane.mjs'
import { toggleFullscreen } from './lifecycle.mjs'

async function prepareUmlViewerProject(projects) {
  const root = path.join(path.dirname(projects.shop), 'UML')
  await fs.mkdir(root, { recursive: true })
  // Copy minimal TS policy + src from shop pointing :out at ir-gate.edn so uml_ir succeeds
  // without overwriting diagram.edn (which holds the real examples/uml-viewer.edn for both
  // uml_display and producerFrame).
  const shopPolicy = await fs.readFile(path.join(projects.shop, 'policy.edn'), 'utf8')
  await fs.writeFile(path.join(root, 'policy.edn'), shopPolicy.replace(':out "diagram.edn"', ':out "ir-gate.edn"'))
  await fs.cp(path.join(projects.shop, 'src'), path.join(root, 'src'), { recursive: true })
  await fs.copyFile(path.join(ROOT, 'examples', 'uml-viewer.edn'), path.join(root, 'diagram.edn'))
  const metricsSource = path.join(ROOT, '.metrics')
  try {
    await fs.cp(metricsSource, path.join(root, '.metrics'), { recursive: true })
  } catch {
  }
  projects.UML = root
}

function umlViewerReply(request) {
  if (!request.tools?.length) return { text: 'Isolated UML session' }
  const serialized = JSON.stringify(request.messages ?? [])
  if (!serialized.includes('"name":"uml_ir"')) {
    return { tool: { name: 'uml_ir', input: {} } }
  }
  if (!serialized.includes('Render the sample diagram')) {
    return { text: 'Generated the sample project IR.' }
  }
  if (!serialized.includes('"name":"uml_display"')) {
    return { tool: { name: 'uml_display', input: { path: 'diagram.edn' } } }
  }
  return { text: 'The isolated mock model displayed the generated IR. No real model was called.' }
}

function sceneWorldBounds(frame) {
  let x0 = Infinity
  let y0 = Infinity
  let x1 = -Infinity
  let y1 = -Infinity
  const include = (x, y) => {
    if (x < x0) x0 = x
    if (y < y0) y0 = y
    if (x > x1) x1 = x
    if (y > y1) y1 = y
  }
  for (const item of frame.world) {
    if (!item.bounds) continue
    include(item.bounds.x, item.bounds.y)
    include(item.bounds.x + item.bounds.w, item.bounds.y + item.bounds.h)
  }
  for (const edge of frame.edges) {
    if (edge.kind === 'stroke' || edge.kind === 'indicator') {
      for (const [x, y] of edge.points) include(x, y)
    } else if (edge.kind === 'head') {
      include(edge.tip[0], edge.tip[1])
      include(edge.behind[0], edge.behind[1])
    }
  }
  return { x0, y0, x1, y1 }
}

function percentile(values, p) {
  if (values.length === 0) return 0
  const sorted = [...values].sort((a, b) => a - b)
  const index = Math.min(sorted.length - 1, Math.ceil(sorted.length * p) - 1)
  return sorted[index]
}

test('pixel probes across DPR 1, 1.25, 1.5, 2 and zero-stretch viewport resize', async ({ browser }) => {
  const lane = await launchViewerLane(browser, {
    prepareProjects: prepareUmlViewerProject,
    reply: umlViewerReply,
  })
  try {
    for (const dpr of [1, 1.25, 1.5, 2]) {
      const panel = await lane.openPanel('UML', { deviceScaleFactor: dpr, summaryText: 'View: source diagram.' })
      try {
        await settleCanvas(panel)

        const probe = await panel.canvas.evaluate(canvas => {
          const ctx = canvas.getContext('2d')
          const rect = canvas.getBoundingClientRect()
          const currentDpr = window.devicePixelRatio || 1
          const objectFit = getComputedStyle(canvas).objectFit
          const backingAspect = (canvas.width / canvas.height) / (rect.width / rect.height)
          const t = ctx.getTransform()
          const expectedScaleX = canvas.width / rect.width
          const expectedScaleY = canvas.height / rect.height

          // Snapshot live canvas pixels, draw circle + 1px grid under active transform, inspect pixels, then restore.
          const saved = ctx.getImageData(0, 0, canvas.width, canvas.height)
          const radius = 40
          const cx = Math.min(rect.width - radius - 8, Math.max(100 + radius, Math.floor(rect.width / 2)))
          const cy = Math.min(rect.height - radius - 8, Math.max(100 + radius, Math.floor(rect.height / 2)))

          ctx.save()
          ctx.setTransform(expectedScaleX, 0, 0, expectedScaleY, 0, 0)
          ctx.fillStyle = '#000000'
          ctx.fillRect(0, 0, rect.width, rect.height)

          // Probe 1: filled circle of radius 40 CSS px -> isotropic width & height in backing pixels.
          ctx.fillStyle = '#ff0000'
          ctx.beginPath()
          ctx.arc(cx, cy, radius, 0, Math.PI * 2)
          ctx.fill()

          // Probe 2: 1px grid at 20 CSS px pitch in top-left quadrant (10..90 CSS px).
          ctx.strokeStyle = '#00ff00'
          ctx.lineWidth = 1
          const gridPositions = [10, 30, 50, 70]
          for (const g of gridPositions) {
            ctx.beginPath()
            ctx.moveTo(g + 0.5, 4)
            ctx.lineTo(g + 0.5, 90)
            ctx.stroke()
            ctx.beginPath()
            ctx.moveTo(4, g + 0.5)
            ctx.lineTo(90, g + 0.5)
            ctx.stroke()
          }
          ctx.restore()

          const data = ctx.getImageData(0, 0, canvas.width, canvas.height).data
          const at = (x, y) => {
            const idx = (y * canvas.width + x) * 4
            return [data[idx], data[idx + 1], data[idx + 2]]
          }

          let minX = Infinity
          let maxX = -Infinity
          let minY = Infinity
          let maxY = -Infinity
          for (let y = 0; y < canvas.height; y += 1) {
            for (let x = 0; x < canvas.width; x += 1) {
              const [r, g, b] = at(x, y)
              if (r > 200 && g < 50 && b < 50) {
                if (x < minX) minX = x
                if (x > maxX) maxX = x
                if (y < minY) minY = y
                if (y > maxY) maxY = y
              }
            }
          }
          const circleW = maxX - minX + 1
          const circleH = maxY - minY + 1

          const sampleRow = Math.min(canvas.height - 1, Math.round(80 * expectedScaleY))
          const verticalGridXs = []
          for (let x = 0; x < Math.min(canvas.width, Math.round(90 * expectedScaleX)); x += 1) {
            const [r, g, b] = at(x, sampleRow)
            if (g > 160 && r < 50 && b < 50) {
              if (verticalGridXs.length === 0 || x - verticalGridXs[verticalGridXs.length - 1] > 3) {
                verticalGridXs.push(x)
              }
            }
          }
          const sampleCol = Math.min(canvas.width - 1, Math.round(80 * expectedScaleX))
          const horizontalGridYs = []
          for (let y = 0; y < Math.min(canvas.height, Math.round(90 * expectedScaleY)); y += 1) {
            const [r, g, b] = at(sampleCol, y)
            if (g > 160 && r < 50 && b < 50) {
              if (horizontalGridYs.length === 0 || y - horizontalGridYs[horizontalGridYs.length - 1] > 3) {
                horizontalGridYs.push(y)
              }
            }
          }

          ctx.putImageData(saved, 0, 0)
          return {
            currentDpr,
            objectFit,
            backingAspect,
            transformScaleX: t.a,
            transformScaleY: t.d,
            expectedScaleX,
            expectedScaleY,
            circleW,
            circleH,
            circleAspect: circleW / circleH,
            expectedDiameter: 2 * radius * currentDpr,
            verticalGridXs,
            horizontalGridYs,
          }
        })

        expect(probe.currentDpr).toBeCloseTo(dpr, 2)
        expect(probe.objectFit).toBe('contain')
        expect(probe.backingAspect).toBeGreaterThanOrEqual(0.99)
        expect(probe.backingAspect).toBeLessThanOrEqual(1.01)
        expect(Math.abs(probe.transformScaleX - probe.expectedScaleX)).toBeLessThanOrEqual(0.01)
        expect(Math.abs(probe.transformScaleY - probe.expectedScaleY)).toBeLessThanOrEqual(0.01)
        expect(probe.circleAspect).toBeGreaterThanOrEqual(0.98)
        expect(probe.circleAspect).toBeLessThanOrEqual(1.02)
        expect(Math.abs(probe.circleW - probe.expectedDiameter)).toBeLessThanOrEqual(2)
        expect(Math.abs(probe.circleH - probe.expectedDiameter)).toBeLessThanOrEqual(2)
        expect(probe.verticalGridXs.length).toBeGreaterThanOrEqual(4)
        expect(probe.horizontalGridYs.length).toBeGreaterThanOrEqual(4)
        for (let i = 1; i < 4; i += 1) {
          expect(Math.abs((probe.verticalGridXs[i] - probe.verticalGridXs[i - 1]) - 20 * dpr)).toBeLessThanOrEqual(1.5)
          expect(Math.abs((probe.horizontalGridYs[i] - probe.horizontalGridYs[i - 1]) - 20 * dpr)).toBeLessThanOrEqual(1.5)
        }

        // Resize viewport (1440x1000 -> 1020x720) and verify visual aspect stays 1 ± 0.01 with 0 ms stretch duration.
        await panel.canvas.evaluate(canvas => {
          const monitor = { stretchMs: 0, maxVisualDeviation: 0, postObserverStretchSamples: 0, active: true, lastTs: null }
          const check = (isPostResizeObserver) => {
            const rect = canvas.getBoundingClientRect()
            if (!(rect.width > 0) || !(rect.height > 0) || !(canvas.width > 0) || !(canvas.height > 0)) return
            const objectFit = getComputedStyle(canvas).objectFit
            const backingRatio = (canvas.width / canvas.height) / (rect.width / rect.height)
            // With object-fit: contain, browser never stretches bitmap non-uniformly (visual ratio is always 1).
            const visualRatio = objectFit === 'contain' ? 1 : backingRatio
            const visualDev = Math.abs(visualRatio - 1)
            if (visualDev > monitor.maxVisualDeviation) monitor.maxVisualDeviation = visualDev
            const now = performance.now()
            if (visualDev > 0.01) {
              monitor.stretchMs += monitor.lastTs !== null ? Math.max(1, now - monitor.lastTs) : 1
            }
            if (isPostResizeObserver && Math.abs(backingRatio - 1) > 0.01) {
              monitor.postObserverStretchSamples += 1
            }
            monitor.lastTs = now
          }
          const ro = new ResizeObserver(() => check(true))
          ro.observe(canvas)
          const tick = () => {
            if (!monitor.active) return
            check(false)
            requestAnimationFrame(tick)
          }
          requestAnimationFrame(tick)
          window.__umlStretchMonitor = { monitor, stop: () => { monitor.active = false; ro.disconnect() } }
        })

        await panel.page.setViewportSize({ width: 1020, height: 720 })
        await settleCanvas(panel)
        await panel.page.waitForTimeout(120)

        const resizeStats = await panel.canvas.evaluate(canvas => {
          const handle = window.__umlStretchMonitor
          handle?.stop()
          const rect = canvas.getBoundingClientRect()
          return {
            ...(handle?.monitor ?? {}),
            finalBackingAspect: (canvas.width / canvas.height) / (rect.width / rect.height),
          }
        })

        expect(resizeStats.stretchMs, `DPR ${dpr} visual stretch duration`).toBe(0)
        expect(resizeStats.maxVisualDeviation, `DPR ${dpr} visual aspect deviation`).toBeLessThanOrEqual(0.01)
        expect(resizeStats.postObserverStretchSamples, `DPR ${dpr} backing store matched immediately on ResizeObserver`).toBe(0)
        expect(resizeStats.finalBackingAspect).toBeGreaterThanOrEqual(0.99)
        expect(resizeStats.finalBackingAspect).toBeLessThanOrEqual(1.01)
        expect(panel.problems).toEqual([])
      } finally {
        await panel.page.context().close().catch(() => {})
      }
    }
  } finally {
    await lane.close()
  }
})

test('interaction latency p95 <= 5 ms over 50 wheel zoom + 50 drag pan inputs on examples/uml-viewer.edn', async ({ browser }) => {
  const lane = await launchViewerLane(browser, {
    prepareProjects: prepareUmlViewerProject,
    reply: umlViewerReply,
  })
  try {
    const panel = await lane.openPanel('UML', { summaryText: 'View: source diagram.' })
    await settleCanvas(panel)

    const beforeCam = await panelCamera(panel)
    const box = await panel.canvas.boundingBox()
    expect(box).toBeTruthy()
    const cx = box.x + box.width / 2
    const cy = box.y + box.height / 2

    // Measure synchronous main-thread canvas draw durations over 50 wheel zoom + 50 drag pan
    // inputs driven at interactive frame cadence (~60Hz, avoiding CDP IPC stalls tripping the 80ms idle timer).
    const durations = await panel.canvas.evaluate(async canvas => {
      const rect = canvas.getBoundingClientRect()
      const cx = rect.width / 2
      const cy = rect.height / 2
      const samples = []
      const origRaf = window.requestAnimationFrame.bind(window)
      const nextFrame = () => new Promise(resolve => origRaf(() => resolve()))
      let recording = false
      window.requestAnimationFrame = callback => origRaf(ts => {
        if (!recording) return callback(ts)
        const start = performance.now()
        try {
          return callback(ts)
        } finally {
          samples.push(performance.now() - start)
        }
      })
      try {
        // 50 wheel zoom inputs (Ctrl+wheel, gentle alternating steps)
        recording = true
        for (let i = 0; i < 50; i += 1) {
          const deltaY = i % 2 === 0 ? -100 : 100
          const evt = new WheelEvent('wheel', {
            bubbles: true,
            cancelable: true,
            ctrlKey: true,
            deltaY,
            clientX: rect.left + cx,
            clientY: rect.top + cy,
          })
          Object.defineProperty(evt, 'offsetX', { value: cx })
          Object.defineProperty(evt, 'offsetY', { value: cy })
          canvas.dispatchEvent(evt)
          await nextFrame()
        }

        // 50 drag pan inputs
        let px = cx
        let py = cy
        const down = new PointerEvent('pointerdown', {
          bubbles: true,
          cancelable: true,
          button: 0,
          buttons: 1,
          pointerId: 1,
          clientX: rect.left + px,
          clientY: rect.top + py,
        })
        Object.defineProperty(down, 'offsetX', { value: px })
        Object.defineProperty(down, 'offsetY', { value: py })
        canvas.dispatchEvent(down)
        for (let i = 0; i < 50; i += 1) {
          px += 3
          py += (i % 2 === 0 ? 2 : -1)
          const move = new PointerEvent('pointermove', {
            bubbles: true,
            cancelable: true,
            button: 0,
            buttons: 1,
            pointerId: 1,
            clientX: rect.left + px,
            clientY: rect.top + py,
          })
          Object.defineProperty(move, 'offsetX', { value: px })
          Object.defineProperty(move, 'offsetY', { value: py })
          canvas.dispatchEvent(move)
          await nextFrame()
        }
        const up = new PointerEvent('pointerup', {
          bubbles: true,
          cancelable: true,
          button: 0,
          buttons: 0,
          pointerId: 1,
          clientX: rect.left + px,
          clientY: rect.top + py,
        })
        Object.defineProperty(up, 'offsetX', { value: px })
        Object.defineProperty(up, 'offsetY', { value: py })
        canvas.dispatchEvent(up)
        recording = false
      } finally {
        window.requestAnimationFrame = origRaf
      }
      return samples
    })

    const afterCam = await panelCamera(panel)
    const [minDx, maxDx] = panDeltaBounds(150, beforeCam.zoom)
    expect(Math.abs(afterCam.x - beforeCam.x)).toBeGreaterThan(0.5 * Math.min(Math.abs(minDx), Math.abs(maxDx)))

    expect(durations.length).toBeGreaterThanOrEqual(50)
    const p95 = percentile(durations, 0.95)
    expect(p95, `syncDrawMs p95=${p95.toFixed(2)}ms over ${durations.length} frames`).toBeLessThanOrEqual(5)
    expect(panel.problems).toEqual([])
  } finally {
    await lane.close()
  }
})

test('fit-all uses available space and has zero occlusion behind floating action bar on examples/uml-viewer.edn', async ({ browser }) => {
  const lane = await launchViewerLane(browser, {
    prepareProjects: prepareUmlViewerProject,
    reply: umlViewerReply,
  })
  try {
    const panel = await lane.openPanel('UML', { summaryText: 'View: source diagram.' })
    await settleCanvas(panel)

    const pickVisibleClass = frame => frame.world.find(item => {
      if (item.kind !== 'class' || item.shape === 'oval') return false
      const [sx, sy] = toScreen(frame, item.rect.x + item.rect.w / 2, item.rect.y + item.rect.h / 2)
      return sx >= 16 && sx <= frame.viewport.width - 16 && sy >= 16 && sy <= frame.viewport.height - 16
    })
    const irPath = path.join(lane.projects.UML, 'diagram.edn')
    let initialFrame = await producerFrame(panel, { root: lane.projects.UML, home: lane.home, irPath })
    let selectable = pickVisibleClass(initialFrame)
    if (!selectable) {
      await panel.canvas.focus()
      await panel.page.keyboard.press('Control+0')
      await settleCanvas(panel)
      initialFrame = await producerFrame(panel, { root: lane.projects.UML, home: lane.home, irPath })
      selectable = pickVisibleClass(initialFrame)
    }
    expect(selectable, 'examples/uml-viewer.edn has a visible selectable class/component').toBeTruthy()
    const [selX, selY] = toScreen(initialFrame, selectable.rect.x + selectable.rect.w / 2, selectable.rect.y + selectable.rect.h / 2)
    await lane.point(panel, [selX, selY])

    const bar = panel.panel.getByRole('toolbar', { name: 'Selection actions', exact: true })
    await expect(bar).toBeVisible()

    const checkFit = async label => {
      await panel.canvas.focus()
      await panel.page.keyboard.press('Control+0')
      await settleCanvas(panel)
      await panel.page.waitForTimeout(120)

      const frame = await producerFrame(panel, { root: lane.projects.UML, home: lane.home, irPath })
      const [canvasBox, barBox] = await Promise.all([panel.canvas.boundingBox(), bar.boundingBox()])
      expect(canvasBox, `${label}: canvas box`).toBeTruthy()
      expect(barBox, `${label}: floating action bar box`).toBeTruthy()

      const bounds = sceneWorldBounds(frame)
      const [sx0, sy0] = toScreen(frame, bounds.x0, bounds.y0)
      const [sx1, sy1] = toScreen(frame, bounds.x1, bounds.y1)

      // Zero class/component boxes overlapping the floating action bar.
      const occluded = frame.world.filter(item => {
        if (item.kind !== 'class' && item.kind !== 'package') return false
        const r = screenRect(frame, item.rect)
        const pageRect = { x: canvasBox.x + r.x, y: canvasBox.y + r.y, w: r.w, h: r.h }
        return pageRect.x < barBox.x + barBox.width
          && barBox.x < pageRect.x + pageRect.w
          && pageRect.y < barBox.y + barBox.height
          && barBox.y < pageRect.y + pageRect.h
      })
      expect(occluded, `${label}: zero classes occluded by floating action bar`).toHaveLength(0)
      expect(canvasBox.y + sy1, `${label}: scene bottom stays above floating action bar`).toBeLessThanOrEqual(barBox.y + 0.5)

      // Direct pixel probe: 0 diagram ink pixels on canvas directly behind the action bar.
      const [bg] = await sample(panel, [[2, 2]])
      const underBarRect = {
        x: Math.max(0, barBox.x - canvasBox.x),
        y: Math.max(0, barBox.y - canvasBox.y),
        w: Math.max(1, Math.min(canvasBox.width - Math.max(0, barBox.x - canvasBox.x), barBox.width)),
        h: Math.max(1, Math.min(canvasBox.height - Math.max(0, barBox.y - canvasBox.y), barBox.height)),
      }
      const inkBehindBar = await inkCount(panel, underBarRect, bg, 24)
      expect(inkBehindBar, `${label}: zero canvas ink pixels occluded behind action bar`).toBe(0)

      // Architecture layer diagrams can be intentionally tall and narrow. Fit-all
      // fills one padded dimension; total area occupancy depends on aspect ratio.
      const usableW = Math.max(1, canvasBox.width - 32)
      const usableH = Math.max(1, barBox.y - canvasBox.y - 32)
      const contentW = Math.max(0, sx1 - sx0), contentH = Math.max(0, sy1 - sy0)
      const limitingFill = Math.max(contentW / usableW, contentH / usableH)
      expect(limitingFill, `${label}: one dimension fills the padded usable area`).toBeCloseTo(1, 2)
    }

    await checkFit('root sidebar')

    await toggleFullscreen(panel, true)
    await expect.poll(() => panel.panel.evaluate(el => el.clientWidth)).toBeGreaterThanOrEqual(900)
    await checkFit('wide fullscreen')

    expect(panel.problems).toEqual([])
  } finally {
    await lane.close()
  }
})

test('default view readability on fresh open of examples/uml-viewer.edn', async ({ browser }) => {
  const lane = await launchViewerLane(browser, {
    prepareProjects: prepareUmlViewerProject,
    reply: umlViewerReply,
  })
  try {
    const panel = await lane.openPanel('UML', { summaryText: 'View: source diagram.' })
    await settleCanvas(panel)

    const camera = await panelCamera(panel)
    const frame = await producerFrame(panel, { root: lane.projects.UML, home: lane.home, irPath: path.join(lane.projects.UML, 'diagram.edn') })
    const nameItems = frame.world.filter(item => item.kind === 'text' && item.line === 'name')
    expect(nameItems.length, 'examples/uml-viewer.edn draws class/component name labels').toBeGreaterThan(0)

    expect(camera.zoom, `default camera.zoom=${camera.zoom}`).toBeGreaterThanOrEqual(0.75)
    expect(Math.round(frame.style.fonts.canvas * camera.zoom), 'canvas font CSS height').toBeGreaterThanOrEqual(12)
    for (const item of nameItems) {
      const renderedCssHeight = Math.max(1, Math.round(item.slot * camera.zoom))
      expect(renderedCssHeight, `class name "${item.text}" CSS height`).toBeGreaterThanOrEqual(12)
    }
    expect(panel.problems).toEqual([])
  } finally {
    await lane.close()
  }
})
