export function recordActions(page) {
  const sent = []
  const note = text => {
    for (const match of String(text ?? '').matchAll(/"action"\s*:\s*"([a-z-]+)"/g)) sent.push(match[1])
  }
  page.on('websocket', socket => socket.on('framesent', frame => note(frame.payload)))
  page.on('request', request => note(request.postData()))
  return sent
}

export async function closeTab(panel) {
  const tab = panel.page.locator('[data-dockkit-tab]:visible', { hasText: 'UML' }).first()
  await tab.hover()
  await tab.locator('[data-dockkit-tab-close]').click()
}

export async function toggleFullscreen(panel, on) {
  await panel.page.getByRole('button', { name: on ? 'Fullscreen' : 'Exit fullscreen', exact: true }).first().click()
}
